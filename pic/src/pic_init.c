// pic_init.c - PIC16F1938 setup for the ATU-100 EXT board
// Ported from N7DDC (David Fainitski) ATU-100 firmware V3.2
#include "pic_init.h"

void pic_init(void)
{
    CLRWDT();
    WDTCONbits.WDTPS = 0b01010;  // 1 s watchdog period
    CLRWDT();

    ANSELA = 0;
    ANSELAbits.ANSA0 = 1;        // RA0 reverse, RA1 forward: analog inputs
    ANSELAbits.ANSA1 = 1;
    ANSELB = 0;                  // all digital

    CM1CON0bits.C1ON = 0;        // comparators off
    CM2CON0bits.C2ON = 0;

    OSCCON = 0b01111000;         // 16 MHz HFINTOSC

    PORTA = 0;
    PORTB = 0;
    PORTC = 0;
    LATA = 0b01000000;           // RA6 /Tx_req high
    LATB = 0;
    LATC = 0;
    TRISA = 0b00000011;
    TRISB = 0b00000111;
    TRISC = 0b00000000;

    ADC_Init();
    ADCON1bits.ADPREF = 0b11;    // ADC Vref+ = FVR

    OPTION_REGbits.nWPUEN = 0;   // enable weak pull-ups
    WPUBbits.WPUB0 = 1;
    WPUBbits.WPUB1 = 1;
    WPUBbits.WPUB2 = 1;

    INTCONbits.GIE = 0;
}
