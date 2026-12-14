// Configuration words for the PIC16F1938.
//
// Same as stock firmware 3.2 (CONFIG1 = 0x3FC4, CONFIG2 = 0x1233) except LVP, which is turned
// on here so that later flashes need no high voltage on MCLR (an MPLAB Snap works, and so does
// the ESP32 without its Vpp switch). With LVP on, MCLR is always the reset pin.

#include <xc.h>

// CONFIG1
#pragma config FOSC = INTOSC    // internal oscillator, I/O on CLKIN
#pragma config WDTE = OFF       // stock 3.2 has the watchdog off too (WDTE bits = 00)
#pragma config PWRTE = ON
#pragma config MCLRE = ON
#pragma config CP = OFF         // code protection off, so the chip can be read back
#pragma config CPD = OFF
#pragma config BOREN = ON
#pragma config CLKOUTEN = OFF
#pragma config IESO = ON
#pragma config FCMEN = ON

// CONFIG2
#pragma config WRT = OFF
#pragma config VCAPEN = OFF
#pragma config PLLEN = OFF      // 16 MHz from INTOSC, no PLL
#pragma config STVREN = ON
#pragma config BORV = HI
#pragma config LVP = ON         // changed from stock: low-voltage programming enabled
