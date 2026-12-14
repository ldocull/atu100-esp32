// Board I/O for the ATU-100 Extended board (7 L + 7 C + C side switch), PIC16F1938 at 16 MHz.
#ifndef HW_H
#define HW_H

#include <xc.h>
#include <stdint.h>

#define _XTAL_FREQ 16000000UL

// Tx request outputs (to the radio's PTT/tune request line)
#define n_Tx  LATAbits.LATA6
#define p_Tx  LATAbits.LATA7

// Buttons, active low, with weak pull-ups
#define BTN_TUNE   0   // RB0
#define BTN_AUTO   1   // RB1
#define BTN_BYP    2   // RB2
#define PIN_TUNE   PORTBbits.RB0
#define PIN_AUTO   PORTBbits.RB1
#define PIN_BYP    PORTBbits.RB2

// Capacitor relays
#define Cap_10    LATCbits.LATC7
#define Cap_22    LATCbits.LATC3
#define Cap_47    LATCbits.LATC6
#define Cap_100   LATCbits.LATC2
#define Cap_220   LATCbits.LATC5
#define Cap_470   LATCbits.LATC1
#define Cap_1000  LATCbits.LATC4
#define Cap_sw    LATCbits.LATC0

// Inductor relays
#define Ind_005   LATBbits.LATB3
#define Ind_011   LATAbits.LATA2
#define Ind_022   LATBbits.LATB4
#define Ind_045   LATAbits.LATA3
#define Ind_1     LATBbits.LATB5
#define Ind_22    LATAbits.LATA5
#define Ind_45    LATAbits.LATA4

#define CLRWDT() asm("CLRWDT")

void pic_init(void);
void delay_ms(uint16_t ms);

// ADC on AN0 (reverse) and AN1 (forward), FVR as reference. Returns the 10-bit result.
uint16_t adc_sample(uint8_t channel);

uint8_t ee_read(uint8_t addr);
void ee_write(uint8_t addr, uint8_t value);

// mikroC's Button(): 1 if the pin is in `active` state, and still is after `ms`.
uint8_t button(uint8_t pin, uint8_t ms, uint8_t active);

uint8_t bcd2dec(uint8_t bcd);
uint8_t dec2bcd(uint8_t dec);

#endif
