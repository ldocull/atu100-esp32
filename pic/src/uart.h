// Software UART to the ESP32 on the old display pins: TX = RB6, RX = RB7. 9600 8N1, idle high.
// Fully interrupt driven, so it runs during tuning and relay delays:
//   TX: Timer2 at one bit period shifts bytes out of a ring buffer.
//   RX: a falling edge on RB7 (interrupt-on-change) starts Timer4, which samples mid-bit.
#ifndef UART_H
#define UART_H

#include <stdint.h>

#define UART_LINE_MAX 64

void uart_init(void);
void uart_isr(void);

void uart_putc(char c);
void uart_puts(const char *s);
void uart_putu(uint16_t v);

// A complete received line (without '\r' / '\n', NUL terminated), or 0 if none is waiting.
// Call uart_line_done() when finished with it.
char *uart_line(void);
void uart_line_done(void);
uint8_t uart_line_waiting(void);

#endif
