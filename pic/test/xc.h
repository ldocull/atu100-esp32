// Host-only stand-in for <xc.h>: just enough for gcc to compile the firmware sources on a PC.
// Each register and its bits are separate variables here, unlike on the chip.
#pragma once
#include <stdint.h>
typedef struct {
    unsigned LATA0:1, LATA1:1, LATA2:1, LATA3:1, LATA4:1, LATA5:1, LATA6:1, LATA7:1,
        LATB0:1, LATB1:1, LATB2:1, LATB3:1, LATB4:1, LATB5:1, LATB6:1, LATB7:1,
        LATC0:1, LATC1:1, LATC2:1, LATC3:1, LATC4:1, LATC5:1, LATC6:1, LATC7:1,
        RB0:1, RB1:1, RB2:1, RB6:1, RB7:1, TRISB6:1, TRISB7:1, ANSA0:1, ANSA1:1, C1ON:1, C2ON:1,
        GO_nDONE:1, nWPUEN:1, GIE:1, PEIE:1, IOCIE:1, CFGS:1, EEPGD:1, RD:1, WREN:1, WR:1,
        FVRRDY:1, TMR2ON:1, TMR4ON:1, TMR2IF:1, TMR4IF:1, TMR2IE:1, TMR4IE:1, IOCBF7:1, IOCBN7:1;
} bits_t;
#define XC_REGS(X) X(LATA) X(LATB) X(LATC) X(PORTA) X(PORTB) X(PORTC) X(TRISA) X(TRISB) X(TRISC) \
    X(ANSELA) X(ANSELB) X(CM1CON0) X(CM2CON0) X(OSCCON) X(ADCON0) X(ADCON1) X(ADRESH) X(ADRESL)   \
    X(OPTION_REG) X(WPUB) X(INTCON) X(WDTCON) X(EEADRL) X(EEDATL) X(EECON1) X(EECON2) X(FVRCON)    \
    X(T2CON) X(T4CON) X(PR2) X(PR4) X(TMR2) X(TMR4) X(PIR1) X(PIR3) X(PIE1) X(PIE3) X(IOCBP)        \
    X(IOCBN) X(IOCBF)
#define XC_DECL(n) extern volatile uint8_t n; extern volatile bits_t n##bits;
#define XC_DEF(n) volatile uint8_t n; volatile bits_t n##bits;
XC_REGS(XC_DECL)
#define __delay_ms(x) ((void)(x))
#define __delay_us(x) ((void)(x))
#define __EEPROM_DATA(a, b, c, d, e, f, g, h) extern int xc_eeprom_dummy
#define __interrupt()
#define asm(x) ((void)0)
#define CLRWDT() ((void)0)
