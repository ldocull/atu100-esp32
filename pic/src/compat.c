// compat.c - mikroC library replacements for XC8 (see compat.h)
#include "compat.h"

void VDelay_ms(int ms)
{
    while (ms-- > 0) {
        __delay_ms(1);
    }
}

uint8_t Button(uint8_t pin, uint8_t time_ms, uint8_t active_state)
{
    uint8_t mask = (uint8_t)(1u << pin);
    uint8_t want = active_state ? mask : 0;

    if ((PORTB & mask) != want) return 0;
    VDelay_ms(time_ms);
    if ((PORTB & mask) != want) return 0;
    return 255;
}

void IntToStr(int value, char *out)
{
    char buf[7];
    uint8_t i = 6;
    uint8_t neg = 0;
    unsigned int v;

    if (value < 0) { neg = 1; v = (unsigned int)(-(long)value); }
    else v = (unsigned int)value;

    buf[6] = '\0';
    do {
        buf[--i] = (char)('0' + (v % 10u));
        v /= 10u;
    } while (v != 0u && i > 0);
    if (neg && i > 0) buf[--i] = '-';
    while (i > 0) buf[--i] = ' ';

    for (i = 0; i < 7; i++) out[i] = buf[i];
}

uint8_t Bcd2Dec(uint8_t bcd)
{
    return (uint8_t)((bcd >> 4) * 10u + (bcd & 0x0Fu));
}

uint8_t Dec2Bcd(uint8_t dec)
{
    return (uint8_t)(((dec / 10u) << 4) | (dec % 10u));
}

uint8_t EEPROM_Read(uint8_t addr)
{
    EEADRL = addr;
    EECON1bits.CFGS = 0;
    EECON1bits.EEPGD = 0;
    EECON1bits.RD = 1;
    return EEDATL;
}

void EEPROM_Write(uint8_t addr, uint8_t data)
{
    uint8_t gie = INTCONbits.GIE;

    while (EECON1bits.WR) { }
    EEADRL = addr;
    EEDATL = data;
    EECON1bits.CFGS = 0;
    EECON1bits.EEPGD = 0;
    EECON1bits.WREN = 1;
    INTCONbits.GIE = 0;
    EECON2 = 0x55;
    EECON2 = 0xAA;
    EECON1bits.WR = 1;
    INTCONbits.GIE = gie;
    while (EECON1bits.WR) { }
    EECON1bits.WREN = 0;
}

void ADC_Init(void)
{
    // Right-justified, Fosc/16 (1 us TAD at 16 MHz), Vref- = Vss.
    // pic_init() then selects the FVR as Vref+ (ADPREF = 11).
    ADCON1 = 0b11010000;
    ADCON0bits.ADON = 1;
}

int ADC_Get_Sample(uint8_t channel)
{
    ADCON0 = (uint8_t)((channel << 2) | 0x01);   // CHS, ADON
    __delay_us(20);                              // acquisition time
    ADCON0bits.GO_nDONE = 1;
    while (ADCON0bits.GO_nDONE) { }
    return (int)(((uint16_t)ADRESH << 8) | ADRESL);
}
