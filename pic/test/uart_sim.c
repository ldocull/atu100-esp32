// Runs src/uart.c against a simulated pin and timers in 1 us steps. The "ESP32" sends lines
// back to back at a chosen baud error while the PIC sends replies, and both sides are checked.
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "xc.h"
#include "uart.h"

XC_REGS(XC_DEF)

static const char *in = "R\nS 45 12 1\nV\nT\n";
static double bit_us;
static long t;
static int t2c, t4c, last_rx;

static int rx_level(void) {          // ESP32 TX line
    long dt = t - 200;
    if (dt < 0) return 1;
    int b = (int)(dt / bit_us), ch = b / 10, k = b % 10;
    if (ch >= (int)strlen(in)) return 1;
    unsigned c = (unsigned char)in[ch];
    return k == 0 ? 0 : k == 9 ? 1 : (c >> (k - 1)) & 1;
}

static char out[256];
static int out_n, prev_tx;
static double tx_start;

static void step(void) {
    t++;
    PORTBbits.RB7 = rx_level();
    if (last_rx && !PORTBbits.RB7 && IOCBNbits.IOCBN7) IOCBFbits.IOCBF7 = 1;
    last_rx = PORTBbits.RB7;
    if (T2CONbits.TMR2ON) { if (++t2c > PR2) { t2c = 0; PIR1bits.TMR2IF = 1; } } else t2c = 0;
    if (T4CONbits.TMR4ON) { if (++t4c > PR4) { t4c = 0; PIR3bits.TMR4IF = 1; } } else t4c = 0;
    if (PIR1bits.TMR2IF || IOCBFbits.IOCBF7 || PIR3bits.TMR4IF) uart_isr();

    int tx = LATBbits.LATB6;         // ESP32 RX: sample mid-bit at exactly 9600 baud
    if (tx_start < 0 && prev_tx && !tx) tx_start = t;
    if (tx_start >= 0) {
        static unsigned v;
        double e = t - tx_start, bt = 1e6 / 9600;
        int bi = (int)(e / bt);
        double mid = bi * bt + bt / 2;
        if (e >= mid && e < mid + 1) {
            if (bi == 0) v = 0;
            else if (bi <= 8) v |= (unsigned)tx << (bi - 1);
            else { out[out_n++] = tx ? (char)v : '!'; tx_start = -1; }
        }
    }
    prev_tx = tx;
}

static void run(double baud_error) {
    char got[256] = "";
    memset(out, 0, sizeof out);
    out_n = 0; t = 0; prev_tx = 1; last_rx = 1; tx_start = -1;
    bit_us = 1e6 / 9600 * (1 + baud_error);
    uart_init();
    IOCBNbits.IOCBN7 = 1;            // separate variable in the stand-in header
    uart_puts("I ATU-100 EXT 3.2-esp 1\n");
    for (long i = 0; i < 60000; i++) {
        step();
        char *l = uart_line();
        if (l) {
            strcat(got, l);
            strcat(got, "|");
            uart_line_done();
            uart_puts("OK\n");
        }
    }
    printf("baud %+.1f %%: received [%s]\n", baud_error * 100, got);
    assert(strcmp(got, "R|S 45 12 1|V|T|") == 0);
    assert(strcmp(out, "I ATU-100 EXT 3.2-esp 1\nOK\nOK\nOK\nOK\n") == 0);
}

int main(void) {
    run(0);
    run(0.02);
    run(-0.02);
    puts("uart_sim: pass");
    return 0;
}
