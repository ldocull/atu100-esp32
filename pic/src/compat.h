// compat.h - replacements for the mikroC PRO library calls used by the
// N7DDC ATU-100 firmware, implemented for MPLAB XC8.
#ifndef COMPAT_H
#define COMPAT_H

#include <xc.h>
#include <stdint.h>

#define _XTAL_FREQ 16000000UL   // pic_init() selects the 16 MHz HFINTOSC

#define CLRWDT_()  CLRWDT()

// Bit n of a byte, as 0 or 1 (mikroC "x.Bn")
#define BIT(x, n)  ((uint8_t)(((x) >> (n)) & 1u))

#define Delay_ms(x) __delay_ms(x)
#define Delay_us(x) __delay_us(x)
void VDelay_ms(int ms);

// mikroC Button(&PORTB, pin, time_ms, active_state): returns 255 when the
// PORTB pin sits at active_state before and after time_ms, else 0.
uint8_t Button(uint8_t pin, uint8_t time_ms, uint8_t active_state);

// mikroC IntToStr: 6 characters, right-aligned with spaces, plus '\0'
void IntToStr(int value, char *out);

uint8_t Bcd2Dec(uint8_t bcd);
uint8_t Dec2Bcd(uint8_t dec);

uint8_t EEPROM_Read(uint8_t addr);
void EEPROM_Write(uint8_t addr, uint8_t data);

void ADC_Init(void);
int ADC_Get_Sample(uint8_t channel);

#endif
