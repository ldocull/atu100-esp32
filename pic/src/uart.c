// Interrupt-driven software UART, 9600 8N1. See uart.h.
//
// Timing: Fosc/4 = 4 MHz, timer prescaler 1:4 = 1 us per count. One bit = 104 counts (104 us,
// 0.16 % fast of 9600 baud). TX is handled first in the ISR to keep its edges steady.

#include "hw.h"
#include "uart.h"

#define BIT_PR      103     // timer period register for one bit (104 counts)
#define HALF_PR     51      // half a bit, to reach the middle of the start bit

#define TX_PIN      LATBbits.LATB6
#define RX_PIN      PORTBbits.RB7

// ---- TX ----
#define TX_BUF 64           // power of two
static volatile char tx_buf[TX_BUF];
static volatile uint8_t tx_head, tx_tail;   // head: next free; tail: next to send
static volatile uint8_t tx_shift, tx_count, tx_running;

// ---- RX ----
static char rx_a[UART_LINE_MAX], rx_b[UART_LINE_MAX];
static char *volatile rx_fill = rx_a;       // line being received
static char *volatile rx_ready = rx_b;      // last complete line
static volatile uint8_t rx_len, rx_line_ready;
static volatile uint8_t rx_byte, rx_count;

void uart_init(void) {
    TX_PIN = 1;
    TRISBbits.TRISB6 = 0;
    TRISBbits.TRISB7 = 1;

    T2CON = 0b00000001;     // prescaler 1:4, off
    PR2 = BIT_PR;
    T4CON = 0b00000001;     // prescaler 1:4, off
    PR4 = BIT_PR;
    PIR1bits.TMR2IF = 0;
    PIR3bits.TMR4IF = 0;
    PIE1bits.TMR2IE = 1;
    PIE3bits.TMR4IE = 1;

    IOCBP = 0;
    IOCBN = 0b10000000;     // falling edge on RB7 = start bit
    IOCBF = 0;
    INTCONbits.IOCIE = 1;
    INTCONbits.PEIE = 1;
    INTCONbits.GIE = 1;
}

static void rx_byte_done(uint8_t c) {
    if (c == '\r') return;
    if (c == '\n') {
        if (!rx_line_ready) {           // otherwise the line is dropped: the last one is unread
            char *done = rx_fill;
            done[rx_len] = 0;
            rx_fill = rx_ready;
            rx_ready = done;
            rx_line_ready = 1;
        }
        rx_len = 0;
        return;
    }
    if (rx_len < UART_LINE_MAX - 1) rx_fill[rx_len++] = (char)c;
}

void uart_isr(void) {
    // TX bit clock
    if (PIR1bits.TMR2IF) {
        PIR1bits.TMR2IF = 0;
        if (tx_count > 1) {             // data bits
            TX_PIN = tx_shift & 1;
            tx_shift >>= 1;
            tx_count--;
        } else if (tx_count == 1) {     // stop bit
            TX_PIN = 1;
            tx_count = 0;
        } else if (tx_head != tx_tail) {  // start bit of the next byte
            TX_PIN = 0;
            tx_shift = (uint8_t)tx_buf[tx_tail];
            tx_tail = (tx_tail + 1) & (TX_BUF - 1);
            tx_count = 9;
        } else {                        // nothing left: stop the clock
            T2CONbits.TMR2ON = 0;
            tx_running = 0;
        }
    }

    // RX: start bit edge
    if (IOCBFbits.IOCBF7) {
        IOCBFbits.IOCBF7 = 0;
        if (IOCBNbits.IOCBN7) {
            IOCBNbits.IOCBN7 = 0;       // ignore edges until the byte is in
            rx_count = 0;
            TMR4 = 0;
            PR4 = HALF_PR;
            PIR3bits.TMR4IF = 0;
            T4CONbits.TMR4ON = 1;
        }
    }

    // RX bit clock
    if (PIR3bits.TMR4IF) {
        PIR3bits.TMR4IF = 0;
        if (rx_count == 0) {            // middle of the start bit
            if (RX_PIN) {               // glitch, not a start bit
                T4CONbits.TMR4ON = 0;
                IOCBFbits.IOCBF7 = 0;
                IOCBNbits.IOCBN7 = 1;
                return;
            }
            PR4 = BIT_PR;
            rx_count = 1;
        } else if (rx_count <= 8) {     // data bits, LSB first
            rx_byte >>= 1;
            if (RX_PIN) rx_byte |= 0x80;
            rx_count++;
        } else {                        // middle of the stop bit
            T4CONbits.TMR4ON = 0;
            if (RX_PIN) rx_byte_done(rx_byte);   // framing error otherwise: dropped
            IOCBFbits.IOCBF7 = 0;
            IOCBNbits.IOCBN7 = 1;
        }
    }
}

void uart_putc(char c) {
    uint8_t next = (tx_head + 1) & (TX_BUF - 1);
    while (next == tx_tail) CLRWDT();   // buffer full: wait for the ISR to drain it
    tx_buf[tx_head] = c;
    INTCONbits.GIE = 0;
    tx_head = next;
    if (!tx_running) {
        tx_running = 1;
        TMR2 = 0;
        PIR1bits.TMR2IF = 0;
        T2CONbits.TMR2ON = 1;           // first tick sends the start bit
    }
    INTCONbits.GIE = 1;
}

void uart_puts(const char *s) {
    while (*s) uart_putc(*s++);
}

void uart_putu(uint16_t v) {
    char d[5];
    uint8_t n = 0;
    do {
        d[n++] = (char)('0' + v % 10);
        v /= 10;
    } while (v);
    while (n) uart_putc(d[--n]);
}

char *uart_line(void) {
    return rx_line_ready ? rx_ready : 0;
}

void uart_line_done(void) {
    rx_line_ready = 0;
}

uint8_t uart_line_waiting(void) {
    return rx_line_ready;
}
