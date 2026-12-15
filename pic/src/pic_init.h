// pic_init.h - ATU-100 EXT board pin map (PIC16F1938)
// Ported from N7DDC (David Fainitski) ATU-100 firmware V3.2
#ifndef PIC_INIT_H
#define PIC_INIT_H

#include "compat.h"

// Transceiver tune request
#define n_Tx      LATAbits.LATA6
#define p_Tx      LATAbits.LATA7

// Buttons (active low, weak pull-ups): RB0 Tune, RB1 Auto, RB2 Bypass
#define BTN_TUNE  0
#define BTN_AUTO  1
#define BTN_BYP   2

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

void pic_init(void);

#endif
