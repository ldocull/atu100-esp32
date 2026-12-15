// ATU-100 EXT board firmware for PIC16F1938, MPLAB XC8 port.
//
// Based on the N7DDC ATU-100 firmware V3.2 by David Fainitski (2016),
// https://github.com/Dfinitski/N7DDC-ATU-100-mini-and-extended-boards
//
// Changes from the mikroC original:
//  - ported to XC8 (see compat.h for the mikroC library replacements)
//  - Bypass and Auto button actions moved into functions so the ESP32
//    link can trigger them too
//  - esp_service(): ESP32 link on the display I2C bus (see esp_link.h)
//  - the ESP32 can put a text message on the display (its IP address,
//    Wi-Fi setup hints); msg_show() / msg_end()

#include "compat.h"
#include "oled_control.h"
#include "pic_init.h"
#include "esp_link.h"

// Configuration words as in the original build: CONFIG1 0x3FC4, CONFIG2 0x1233
#pragma config FOSC = INTOSC, WDTE = OFF, PWRTE = ON, MCLRE = ON, CP = OFF, CPD = OFF
#pragma config BOREN = ON, CLKOUTEN = OFF, IESO = ON, FCMEN = ON
#pragma config WRT = OFF, VCAPEN = OFF, PLLEN = OFF, STVREN = ON, BORV = HI, LVP = OFF

#include "main.h"

// Variables
int SWR_fixed_old = 0, work_int;
char work_str[7], work_str_2[7];
int Power = 0, Power_old = 10000;
int SWR_old = 10000;
uint8_t type, Soft_tune = 0, Auto = 0;
uint8_t bypas = 0, cap_mem = 0, ind_mem = 0, SW_mem = 0, Auto_mem = 0;
int Auto_delta;
uint8_t Restart = 0, Test = 0, lcd_prep_short = 0;
uint8_t L = 1, but = 0;
int Cap1, Cap2, Cap3, Cap4, Cap5, Cap6, Cap7;
int Ind1, Ind2, Ind3, Ind4, Ind5, Ind6, Ind7;
uint8_t Dysp_delay = 0;
int dysp_cnt = 0;
float dysp_cnt_mult = 2.3;
uint8_t Loss_mode = 0, Fid_loss;
uint8_t dysp = 1;
uint8_t tune_btn_release;
int last_swr = 0;          // SWR shown on the display, for the ESP32 link
uint8_t tuning = 0;

static void bypass_toggle(void);
static void auto_toggle(void);
static void show_mode_mark(void);
static void display_wake(void);
static uint16_t calc_l_nh(void);
static uint16_t calc_c_pf(void);
static void esp_service(void);
static uint8_t buttons_active(void);
static void msg_end(void);

// ESP32 text message (see esp_link.h)
static char msg_text[ESP_TEXT_LINES * ESP_TEXT_COLS];
static int msg_cnt = 0;            // main-loop passes left; 0 = no message

void main(void)
{
    if (STATUSbits.nTO == 0) Restart = 1;
    pic_init();

    Delay_ms(300);
    CLRWDT();
    cells_init();
    Soft_I2C_Init();
    esp_link_init();
    if (type == 0) {   // 2-colour LED reset
        LATBbits.LATB6 = 1;
        LATBbits.LATB7 = 1;
    }
    dysp_cnt = (int)(Dysp_delay * dysp_cnt_mult);

    Delay_ms(300);
    CLRWDT();

    if (PORTBbits.RB1 == 0 && PORTBbits.RB2 == 0) {  // Test mode
        Test = 1;
        Auto = 0;
    }
    if (L_q == 5) L_mult = 1;
    else if (L_q == 6) L_mult = 2;
    else if (L_q == 7) L_mult = 4;
    if (C_q == 5) C_mult = 1;
    else if (C_q == 6) C_mult = 2;
    else if (C_q == 7) C_mult = 4;

    for (uint8_t i = 0; i < 5; i++) {
        Delay_ms(300);
        CLRWDT();
    }

    led_init();

    if (PORTBbits.RB1 == 0 && PORTBbits.RB2 == 0 && PORTBbits.RB0 == 0) {  // Fast test mode
        if (type == 4 || type == 5) led_wr_str(0, 12, "FAST TEST", 9);   // 128x64
        else if (type != 0) led_wr_str(0, 3, "FAST TEST", 9);           // 1602 | 128x32
        set_cap(255);
        if (L_invert == 0) set_ind(255);
        else set_ind(0);
        set_sw(1);
        CLRWDT();
        while (1) { Delay_ms(500); CLRWDT(); }
    }
    CLRWDT();

    if (Button(BTN_TUNE, 100, 0)) {   // feeder loss input
        if (type == 4 || type == 5) {
            led_wr_str(0, 6, "Fider Loss", 10);
            led_wr_str(2, 6, "input", 5);
            led_wr_str(4, 6 + 3 * 12, "dB", 2);
        } else if (type != 0) {
            led_wr_str(0, 0, "Fider Loss input", 16);
            led_wr_str(1, 3, "dB", 2);
        }
        Fid_loss = Bcd2Dec(EEPROM_Read(0x34));
        show_loss();

        while (1) {
            if (Button(BTN_BYP, 50, 0)) {
                if (Fid_loss < 99) {
                    Fid_loss++;
                    show_loss();
                    EEPROM_Write(0x34, Dec2Bcd(Fid_loss));
                }
                while (Button(BTN_BYP, 50, 0)) CLRWDT();
            }
            if (Button(BTN_AUTO, 50, 0)) {
                if (Fid_loss > 0) {
                    Fid_loss--;
                    show_loss();
                    EEPROM_Write(0x34, Dec2Bcd(Fid_loss));
                }
                while (Button(BTN_AUTO, 50, 0)) CLRWDT();
            }
            CLRWDT();
        }
    }

    if (Test == 0) {
        cap = EEPROM_Read(255);
        ind = EEPROM_Read(254);
        SW = EEPROM_Read(253);
        swr_a = EEPROM_Read(252) * 256;
        swr_a += EEPROM_Read(251);
        set_ind(ind);
        set_cap(cap);
        set_sw(SW);
        if (Restart == 1) lcd_prep_short = 1;
        lcd_prep();
    } else test_init();

    lcd_ind();
    tune_btn_release = 1;

    while (1) {
        CLRWDT();
        lcd_pwr();

        if (msg_cnt != 0) {        // ESP32 message on screen
            if (--msg_cnt == 0 || Power >= 10 || Soft_tune || buttons_active()) msg_end();
        }

        if (Test == 0) button_proc();
        else button_proc_test();

        if (dysp_cnt != 0) dysp_cnt--;
        else if (Test == 0 && Dysp_delay != 0 && dysp == 1) {
            if (Relay_off) {
                set_ind(0);
                set_cap(0);
                set_sw(0);
            }
            dysp = 0;
            dysp_off();
        }

        esp_service();
    }
}

//***************** Routines *****************

void button_proc_test(void)
{
    if (Button(BTN_TUNE, 50, 0)) {    // Tune button
        Delay_ms(250);
        CLRWDT();
        if (PORTBbits.RB0 == 1) {     // short press
            SW = SW ? 0 : 1;
            set_sw(SW);
            lcd_ind();
        } else {                      // long press: switch L/C adjust
            L = L ? 0 : 1;
            if (L == 1) {
                if (type == 4 || type == 5) led_wr_str(0, 16 + 12 * 8, "l", 1);
                else if (type != 0) led_wr_str(0, 8, "l", 1);
            } else {
                if (type == 4 || type == 5) led_wr_str(0, 16 + 12 * 8, "c", 1);
                else if (type != 0) led_wr_str(0, 8, "c", 1);
            }
        }
        while (Button(BTN_TUNE, 50, 0)) { lcd_pwr(); CLRWDT(); }
    }

    if (Button(BTN_BYP, 50, 0)) {     // Bypass: increase
        CLRWDT();
        while (PORTBbits.RB2 == 0) {
            if (L && ind < 32 * L_mult - 1) {
                ind++;
                set_ind(ind);
            } else if (!L && cap < 32 * L_mult - 1) {
                cap++;
                set_cap(cap);
            }
            lcd_ind();
            lcd_pwr();
            Delay_ms(30);
            CLRWDT();
        }
    }

    if (Button(BTN_AUTO, 50, 0) && bypas == 0) {   // Auto: decrease
        CLRWDT();
        while (PORTBbits.RB1 == 0) {
            if (L && ind > 0) {
                ind--;
                set_ind(ind);
            } else if (!L && cap > 0) {
                cap--;
                set_cap(cap);
            }
            lcd_ind();
            lcd_pwr();
            Delay_ms(30);
            CLRWDT();
        }
    }
}

// Turn the display (and relays, if they were switched off) back on.
// Returns 1 if the display was off.
static uint8_t wake_if_off(void)
{
    if (dysp == 0) {
        if (Relay_off == 1) { set_ind(ind); set_cap(cap); set_sw(SW); }
        dysp = 1;
        dysp_on();
        dysp_cnt = (int)(Dysp_delay * dysp_cnt_mult);
        return 1;
    }
    dysp_cnt = (int)(Dysp_delay * dysp_cnt_mult);
    return 0;
}

static void display_wake(void)
{
    (void)wake_if_off();
}

void button_proc(void)
{
    // Button() always runs here, as in the original (it sets the loop timing)
    uint8_t up = Button(BTN_TUNE, 50, 1);
    if (tune_btn_release == 0 && up) tune_btn_release = 1;
    uint8_t down = Button(BTN_TUNE, 50, 0);
    if (tune_btn_release == 0 && down) dysp_cnt = (int)(Dysp_delay * dysp_cnt_mult);
    if ((Button(BTN_TUNE, 50, 0) && tune_btn_release) || Soft_tune) {
        if (wake_if_off()) return;
        Delay_ms(250);
        CLRWDT();
        if (Soft_tune == 0 && PORTBbits.RB0 == 1) {   // short press
            show_reset();
            bypas = 0;
        } else {                                         // long press
            p_Tx = 1;
            n_Tx = 0;        // TX request
            Delay_ms(250);
            btn_push();
            bypas = 0;
            Soft_tune = 0;
            tune_btn_release = 0;
        }
    }

    if (Button(BTN_BYP, 50, 0)) {     // Bypass button
        if (wake_if_off()) return;
        CLRWDT();
        bypass_toggle();
        CLRWDT();
        while (Button(BTN_BYP, 50, 0)) { lcd_pwr(); CLRWDT(); }
    }

    if (Button(BTN_AUTO, 50, 0) && bypas == 0) {   // Auto button
        if (wake_if_off()) return;
        CLRWDT();
        auto_toggle();
        CLRWDT();
        while (Button(BTN_AUTO, 50, 0)) { lcd_pwr(); CLRWDT(); }
    }
}

static void bypass_toggle(void)
{
    if (bypas == 0) {
        bypas = 1;
        cap_mem = cap;
        ind_mem = ind;
        SW_mem = SW;
        cap = 0;
        if (L_invert) ind = 255;
        else ind = 0;
        SW = 1;
        set_ind(ind);
        set_cap(cap);
        set_sw(SW);
        if (Loss_mode == 0) lcd_ind();
        Auto_mem = Auto;
        Auto = 0;
    } else {
        bypas = 0;
        cap = cap_mem;
        ind = ind_mem;
        SW = SW_mem;
        set_cap(cap);
        set_ind(ind);
        set_sw(SW);
        if (Loss_mode == 0) lcd_ind();
        Auto = Auto_mem;
    }
    show_mode_mark();
}

static void auto_toggle(void)
{
    Auto = Auto ? 0 : 1;
    EEPROM_Write(2, Auto);
    show_mode_mark();
}

// "." = Auto on, "_" = bypass, " " = neither
static void show_mode_mark(void)
{
    const char *m;
    if (Auto && !bypas) m = ".";
    else if (!Auto && bypas) m = "_";
    else m = " ";
    if (type == 4 || type == 5) led_wr_str(0, 16 + 8 * 12, m, 1);   // 128x64 OLED
    else if (type != 0) led_wr_str(0, 8, m, 1);                    // 1602 / 128x32
}

void show_reset(void)
{
    atu_reset();
    SW = 1;
    set_sw(SW);
    EEPROM_Write(255, 0);
    EEPROM_Write(254, 0);
    EEPROM_Write(253, 1);
    EEPROM_Write(252, 0);
    EEPROM_Write(251, 0);
    lcd_ind();
    Loss_mode = 0;
    p_Tx = 0;
    n_Tx = 1;
    SWR = 0;
    PWR = 0;
    SWR_fixed_old = 0;
    if (type == 4 || type == 5) {
        led_wr_str(2, 16, "RESET   ", 8);
        CLRWDT();
        Delay_ms(600);
        led_wr_str(2, 16, "SWR=0.00", 8);
        CLRWDT();
    } else if (type != 0) {
        led_wr_str(1, 0, "RESET   ", 8);
        CLRWDT();
        Delay_ms(600);
        led_wr_str(1, 0, "SWR=0.00", 8);
        CLRWDT();
    } else {
        LATBbits.LATB6 = 1;
        LATBbits.LATB7 = 1;
    }
    SWR_old = 10000;
    Power_old = 10000;
    lcd_pwr();
}

void btn_push(void)
{
    CLRWDT();
    if (type == 4 || type == 5) {
        led_wr_str(2, 16 + 12 * 4, "TUNE", 4);
    } else if (type != 0) {
        led_wr_str(1, 4, "TUNE", 4);
    } else {
        LATBbits.LATB6 = 1;
        LATBbits.LATB7 = 1;
    }
    tuning = 1;
    tune();
    tuning = 0;
    if (type == 0) {   // real-time 2-colour LED
        if (SWR <= 150) { LATBbits.LATB6 = 0; LATBbits.LATB7 = 1; }       // green
        else if (SWR <= 250) { LATBbits.LATB6 = 0; LATBbits.LATB7 = 0; }  // orange
        else { LATBbits.LATB6 = 1; LATBbits.LATB7 = 0; }                  // red
    } else if (Loss_mode == 0 || Loss_ind == 0) lcd_ind();
    EEPROM_Write(255, cap);
    EEPROM_Write(254, ind);
    EEPROM_Write(253, SW);
    EEPROM_Write(252, (uint8_t)(swr_a / 256));
    EEPROM_Write(251, (uint8_t)(swr_a % 256));
    SWR_old = 10000;
    Power_old = 10000;
    lcd_pwr();
    SWR_fixed_old = SWR;
    p_Tx = 0;
    n_Tx = 1;
    CLRWDT();
}

void lcd_prep(void)
{
    CLRWDT();
    if (type == 4 || type == 5) {   // 128x64 OLED
        if (lcd_prep_short == 0) {
            led_wr_str(0, 22, "ATU-100", 7);
            led_wr_str(2, 6, "EXT board", 9);
            led_wr_str(4, 16, "by N7DDC", 8);
            led_wr_str(6, 4, "FW ver 3.2", 10);
            CLRWDT();
            Delay_ms(600);
            CLRWDT();
            Delay_ms(500);
            CLRWDT();
            led_wr_str(0, 16, "        ", 8);
            led_wr_str(2, 4, "          ", 10);
            led_wr_str(4, 16, "        ", 8);
            led_wr_str(6, 4, "          ", 10);
        }
        Delay_ms(150);
        if (P_High == 1) led_wr_str(0, 16, "PWR=  0W", 8);
        else led_wr_str(0, 16, "PWR=0.0W", 8);
        led_wr_str(2, 16, "SWR=0.00", 8);
        if (Auto) led_wr_str(0, 16 + 8 * 12, ".", 1);
    } else if (type != 0) {         // 1602 LCD & 128x32 OLED
        if (lcd_prep_short == 0) {
            led_wr_str(0, 4, "ATU-100", 7);
            led_wr_str(1, 3, "EXT board", 9);
            CLRWDT();
            Delay_ms(700);
            CLRWDT();
            Delay_ms(500);
            CLRWDT();
            led_wr_str(0, 4, "by N7DDC", 8);
            led_wr_str(1, 3, "FW ver 3.2", 10);
            CLRWDT();
            Delay_ms(600);
            CLRWDT();
            Delay_ms(500);
            CLRWDT();
            led_wr_str(0, 4, "        ", 8);
            led_wr_str(1, 3, "          ", 10);
        }
        Delay_ms(150);
        if (P_High == 1) led_wr_str(0, 0, "PWR=  0W", 8);
        else led_wr_str(0, 0, "PWR=0.0W", 8);
        led_wr_str(1, 0, "SWR=0.00", 8);
        if (Auto) led_wr_str(0, 8, ".", 1);
    }
    CLRWDT();
    lcd_ind();
}

void lcd_swr(int swr)
{
    CLRWDT();
    if (swr != SWR_old) {
        SWR_old = swr;
        if (SWR == 0) {   // low power
            if (type == 4 || type == 5) led_wr_str(2, 16 + 4 * 12, "0.00", 4);
            else if (type != 0) led_wr_str(1, 4, "0.00", 4);
            else {
                LATBbits.LATB6 = 1;
                LATBbits.LATB7 = 1;
            }
            SWR_old = 0;
        } else {
            IntToStr(swr, work_str);
            work_str_2[0] = work_str[3];
            work_str_2[1] = '.';
            work_str_2[2] = work_str[4];
            work_str_2[3] = work_str[5];
            if (type == 4 || type == 5) led_wr_str(2, 16 + 4 * 12, work_str_2, 4);
            else if (type != 0) led_wr_str(1, 4, work_str_2, 4);
            else {
                if (swr <= 150) { LATBbits.LATB6 = 0; LATBbits.LATB7 = 1; }
                else if (swr <= 250) { LATBbits.LATB6 = 0; LATBbits.LATB7 = 0; }
                else { LATBbits.LATB6 = 1; LATBbits.LATB7 = 0; }
            }
        }
    }
    CLRWDT();
}

void button_delay(void)
{
    uint8_t b0 = Button(BTN_TUNE, 25, 0);
    uint8_t b1 = Button(BTN_AUTO, 25, 0);
    uint8_t b2 = Button(BTN_BYP, 25, 0);
    if (b0 || b1 || b2) {
        but = 1;
    }
}

// Format a power value (0.1 W units, or W in high power mode) into work_str_2
static void format_power(int p)
{
    if (P_High == 0) {
        if (p >= 100) {   // > 10 W
            p += 5;       // round to 1 W
            IntToStr(p, work_str);
            work_str_2[0] = work_str[2];
            work_str_2[1] = work_str[3];
            work_str_2[2] = work_str[4];
            work_str_2[3] = 'W';
        } else {
            IntToStr(p, work_str);
            work_str_2[0] = (work_str[4] != ' ') ? work_str[4] : '0';
            work_str_2[1] = '.';
            work_str_2[2] = (work_str[5] != ' ') ? work_str[5] : '0';
            work_str_2[3] = 'W';
        }
    } else {
        IntToStr(p, work_str);
        if (p < 999) {
            work_str_2[0] = work_str[3];
            work_str_2[1] = work_str[4];
            work_str_2[2] = work_str[5];
            work_str_2[3] = 'W';
        } else {
            work_str_2[0] = work_str[2];
            work_str_2[1] = work_str[3];
            work_str_2[2] = work_str[4];
            work_str_2[3] = work_str[5];
        }
    }
}

void show_pwr(int Power, int SWR)
{
    int p_ant, eff;
    float a, b;
    a = 100;
    CLRWDT();

    if (Test == 0 && Loss_ind == 1 && Power >= 10) {
        if (Loss_mode == 0) {   // prepare
            if (type == 4 || type == 5) {
                if (P_High == 1) led_wr_str(4, 16, "ANT=  0W", 8);
                else led_wr_str(4, 16, "ANT=0.0W", 8);
                led_wr_str(6, 16, "EFF=  0%", 8);
            } else if (type == 2 || type == 3) {
                if (P_High == 1) led_wr_str(0, 9, "ANT=  0W", 8);
                else led_wr_str(0, 9, "ANT=0.0W", 8);
                led_wr_str(1, 9, "EFF=  0%", 8);
            } else if (type == 1) {
                if (P_High == 1) led_wr_str(0, 9, "AN=  0W", 7);
                else led_wr_str(0, 9, "AN=0.0W", 7);
                led_wr_str(1, 9, "EFF= 0%", 7);
            }
        }
        Loss_mode = 1;
    } else {
        if (Loss_mode == 1) lcd_ind();
        Loss_mode = 0;
    }
    CLRWDT();
    if (Power != Power_old) {
        Power_old = Power;

        if (P_High == 1 && Power > 9999) { Power = 9999; Overload = 1; }
        format_power(Power);
        if (type == 4 || type == 5) led_wr_str(0, 16 + 4 * 12, work_str_2, 4);
        else if (type != 0) led_wr_str(0, 4, work_str_2, 4);

        CLRWDT();
        if (Loss_mode == 1) {   // loss indication
            if (ind == 0 && cap == 0) swr_a = SWR;
            a = 1.0 / ((swr_a / 100.0 + 100.0 / swr_a) * Fid_loss / 10.0 * 0.115 + 1.0);  // feeder loss
            b = 4.0 / (2.0 + SWR / 100.0 + 100.0 / SWR);                                // SWR loss
            if (a >= 1.0) a = 1.0;
            if (b >= 1.0) b = 1.0;
            p_ant = (int)(Power * a * b);
            eff = (int)(a * b * 100);
            if (eff >= 100) eff = 99;

            format_power(p_ant);
            if (type == 4 || type == 5) led_wr_str(4, 16 + 4 * 12, work_str_2, 4);
            else if (type == 2 || type == 3) led_wr_str(0, 13, work_str_2, 4);
            else if (type != 0) led_wr_str(0, 12, work_str_2, 4);

            IntToStr(eff, work_str);
            work_str_2[0] = work_str[4];
            work_str_2[1] = work_str[5];
            if (type == 4 || type == 5) led_wr_str(6, 16 + 5 * 12, work_str_2, 2);
            else if (type == 2 || type == 3) led_wr_str(1, 14, work_str_2, 2);
            else if (type == 1) led_wr_str(1, 13, work_str_2, 2);
        }
    }
    CLRWDT();
}

// Any button down (Tune only counts once it has been released after a tune)
static uint8_t buttons_active(void)
{
    if (PORTBbits.RB1 == 0 || PORTBbits.RB2 == 0) return 1;
    return (PORTBbits.RB0 == 0 && tune_btn_release) ? 1 : 0;
}

void lcd_pwr(void)
{
    int p = 0;
    uint8_t peak_cnt;
    int delta = Auto_delta - 100;
    uint8_t cnt;
    int SWR_fixed = 0;
    PWR = 0;
    CLRWDT();

    if (dysp == 0 && Relay_off == 1) {
        get_pwr();
        if (PWR >= 10) {
            set_ind(ind);
            set_cap(cap);
            set_sw(SW);
            dysp = 1;
            dysp_on();
            dysp_cnt = (int)(Dysp_delay * dysp_cnt_mult);
        }
        return;
    }
    // peak detector
    cnt = 120;
    for (peak_cnt = 0; peak_cnt < cnt; peak_cnt++) {
        if (buttons_active()) {
            button_delay(); if (but == 1) { but = 0; return; }
        }
        get_pwr();
        if (PWR > p) { p = PWR; SWR_fixed = SWR; }
        Delay_ms(3);
    }
    CLRWDT();
    if (p >= 100) { p = (p + 5) / 10; p *= 10; }   // round to 1 W above 100 W
    Power = p;
    if (Power < 10) SWR_fixed = 0;
    last_swr = SWR_fixed;
    lcd_swr(SWR_fixed);
    if (Power >= 10) {
        if (Dysp_delay > 0)
            dysp_cnt = (int)(Dysp_delay * dysp_cnt_mult);
        if (dysp == 0) {
            if (Relay_off == 1) { set_ind(ind); set_cap(cap); set_sw(SW); }
            dysp = 1;
            dysp_on();
        }
    }

    if (Auto && SWR_fixed >= Auto_delta &&
        ((SWR_fixed > SWR_fixed_old && (SWR_fixed - SWR_fixed_old) > delta) ||
         (SWR_fixed < SWR_fixed_old && (SWR_fixed_old - SWR_fixed) > delta) ||
         SWR_fixed_old == 999))
        Soft_tune = 1;

    if (buttons_active()) {
        button_delay(); if (but == 1) { but = 0; return; }   // fast return if a button is pressed
    }

    show_pwr(Power, SWR_fixed);

    if (buttons_active()) {
        button_delay(); if (but == 1) { but = 0; return; }
    }
    CLRWDT();
    if (Overload == 1) {
        uint8_t row = (type == 4 || type == 5) ? 2 : 1;
        uint8_t colm = (type == 4 || type == 5) ? 16 : 0;
        if (type != 0) {
            led_wr_str(row, colm, "        ", 8);
            Delay_ms(100);
            for (uint8_t k = 0; k < 3; k++) {
                led_wr_str(row, colm, "OVERLOAD", 8);
                Delay_ms(500);
                CLRWDT();
                led_wr_str(row, colm, "        ", 8);
                VDelay_ms(k < 2 ? 300 : 100);
                CLRWDT();
            }
            led_wr_str(row, colm, "SWR=    ", 8);
        }
        CLRWDT();
        SWR_old = 10000;
        lcd_swr(SWR_fixed);
    }
}

static uint16_t calc_l_nh(void)
{
    uint16_t l = 0;
    if (BIT(ind, 0)) l += (uint16_t)Ind1;
    if (BIT(ind, 1)) l += (uint16_t)Ind2;
    if (BIT(ind, 2)) l += (uint16_t)Ind3;
    if (BIT(ind, 3)) l += (uint16_t)Ind4;
    if (BIT(ind, 4)) l += (uint16_t)Ind5;
    if (BIT(ind, 5)) l += (uint16_t)Ind6;
    if (BIT(ind, 6)) l += (uint16_t)Ind7;
    return l;
}

static uint16_t calc_c_pf(void)
{
    uint16_t c = 0;
    if (BIT(cap, 0)) c += (uint16_t)Cap1;
    if (BIT(cap, 1)) c += (uint16_t)Cap2;
    if (BIT(cap, 2)) c += (uint16_t)Cap3;
    if (BIT(cap, 3)) c += (uint16_t)Cap4;
    if (BIT(cap, 4)) c += (uint16_t)Cap5;
    if (BIT(cap, 5)) c += (uint16_t)Cap6;
    if (BIT(cap, 6)) c += (uint16_t)Cap7;
    return c;
}

void lcd_ind(void)
{
    uint8_t column;
    CLRWDT();

    work_int = (int)calc_l_nh();
    if (work_int > 9999) {   // more than 9999 nH
        work_int += 50;      // round
        IntToStr(work_int, work_str);
        work_str_2[0] = work_str[1];
        work_str_2[1] = work_str[2];
        work_str_2[2] = '.';
        work_str_2[3] = work_str[3];
    } else {
        IntToStr(work_int, work_str);
        work_str_2[0] = (work_str[2] != ' ') ? work_str[2] : '0';
        work_str_2[1] = '.';
        work_str_2[2] = (work_str[3] != ' ') ? work_str[3] : '0';
        work_str_2[3] = (work_str[4] != ' ') ? work_str[4] : '0';
    }
    if (type == 4 || type == 5) {          // 128x64 OLED
        column = (SW == 1) ? 4 : 6;
        led_wr_str(column, 16, "L=", 2);
        led_wr_str(column, 16 + 6 * 12, "uH", 2);
        led_wr_str(column, 16 + 2 * 12, work_str_2, 4);
    } else if (type == 2 || type == 3) {   // 128x32 OLED
        column = (SW == 1) ? 0 : 1;
        led_wr_str(column, 9, "L=", 2);
        led_wr_str(column, 15, "uH", 2);
        led_wr_str(column, 11, work_str_2, 4);
    } else if (type == 1) {                // 1602 LCD
        column = (SW == 1) ? 0 : 1;
        led_wr_str(column, 9, "L=", 2);
        led_wr_str(column, 15, "u", 1);
        led_wr_str(column, 11, work_str_2, 4);
    }
    CLRWDT();

    work_int = (int)calc_c_pf();
    IntToStr(work_int, work_str);
    work_str_2[0] = work_str[2];
    work_str_2[1] = work_str[3];
    work_str_2[2] = work_str[4];
    work_str_2[3] = work_str[5];
    if (type == 4 || type == 5) {
        column = (SW == 1) ? 6 : 4;
        led_wr_str(column, 16, "C=", 2);
        led_wr_str(column, 16 + 6 * 12, "pF", 2);
        led_wr_str(column, 16 + 2 * 12, work_str_2, 4);
    } else if (type == 2 || type == 3) {
        column = (SW == 1) ? 1 : 0;
        led_wr_str(column, 9, "C=", 2);
        led_wr_str(column, 15, "pF", 2);
        led_wr_str(column, 11, work_str_2, 4);
    } else if (type == 1) {
        column = (SW == 1) ? 1 : 0;
        led_wr_str(column, 9, "C=", 2);
        led_wr_str(column, 15, "p", 1);
        led_wr_str(column, 11, work_str_2, 4);
    }
    CLRWDT();
}

void test_init(void)   // test mode
{
    if (type == 4 || type == 5) led_wr_str(0, 10, "TEST MODE", 9);
    else if (type != 0) led_wr_str(0, 3, "TEST MODE", 9);
    for (uint8_t i = 0; i < 4; i++) {
        CLRWDT();
        Delay_ms(500);
    }
    CLRWDT();
    if (type == 4 || type == 5) led_wr_str(0, 10, "         ", 9);
    else if (type != 0) led_wr_str(0, 3, "         ", 9);
    atu_reset();
    SW = 1;   // C to output
    set_sw(SW);
    EEPROM_Write(255, cap);
    EEPROM_Write(254, ind);
    EEPROM_Write(253, SW);

    if (type == 4 || type == 5) led_wr_str(0, 16 + 12 * 8, "l", 1);
    else if (type != 0) led_wr_str(0, 8, "l", 1);

    lcd_prep_short = 1;
    lcd_prep();
}

void cells_init(void)
{
    CLRWDT();
    type = EEPROM_Read(1);                               // display type
    if (EEPROM_Read(2) == 1) Auto = 1;
    Rel_Del = Bcd2Dec(EEPROM_Read(3));                   // relay delay
    Auto_delta = Bcd2Dec(EEPROM_Read(4)) * 10;
    min_for_start = Bcd2Dec(EEPROM_Read(5)) * 10;
    max_for_start = Bcd2Dec(EEPROM_Read(6)) * 10;
    // 7 - shift down, 8 - shift left
    max_swr = Bcd2Dec(EEPROM_Read(9)) * 10;
    L_q = EEPROM_Read(10);
    L_linear = EEPROM_Read(11);
    C_q = EEPROM_Read(12);
    C_linear = EEPROM_Read(13);
    D_correction = EEPROM_Read(14);
    L_invert = EEPROM_Read(15);
    CLRWDT();
    Ind1 = Bcd2Dec(EEPROM_Read(16)) * 100 + Bcd2Dec(EEPROM_Read(17));
    Ind2 = Bcd2Dec(EEPROM_Read(18)) * 100 + Bcd2Dec(EEPROM_Read(19));
    Ind3 = Bcd2Dec(EEPROM_Read(20)) * 100 + Bcd2Dec(EEPROM_Read(21));
    Ind4 = Bcd2Dec(EEPROM_Read(22)) * 100 + Bcd2Dec(EEPROM_Read(23));
    Ind5 = Bcd2Dec(EEPROM_Read(24)) * 100 + Bcd2Dec(EEPROM_Read(25));
    Ind6 = Bcd2Dec(EEPROM_Read(26)) * 100 + Bcd2Dec(EEPROM_Read(27));
    Ind7 = Bcd2Dec(EEPROM_Read(28)) * 100 + Bcd2Dec(EEPROM_Read(29));

    Cap1 = Bcd2Dec(EEPROM_Read(32)) * 100 + Bcd2Dec(EEPROM_Read(33));
    Cap2 = Bcd2Dec(EEPROM_Read(34)) * 100 + Bcd2Dec(EEPROM_Read(35));
    Cap3 = Bcd2Dec(EEPROM_Read(36)) * 100 + Bcd2Dec(EEPROM_Read(37));
    Cap4 = Bcd2Dec(EEPROM_Read(38)) * 100 + Bcd2Dec(EEPROM_Read(39));
    Cap5 = Bcd2Dec(EEPROM_Read(40)) * 100 + Bcd2Dec(EEPROM_Read(41));
    Cap6 = Bcd2Dec(EEPROM_Read(42)) * 100 + Bcd2Dec(EEPROM_Read(43));
    Cap7 = Bcd2Dec(EEPROM_Read(44)) * 100 + Bcd2Dec(EEPROM_Read(45));

    P_High = EEPROM_Read(0x30);                // high power mode
    K_Mult = Bcd2Dec(EEPROM_Read(0x31));       // tandem match ratio
    Dysp_delay = Bcd2Dec(EEPROM_Read(0x32));   // display-off delay
    Loss_ind = EEPROM_Read(0x33);
    Fid_loss = Bcd2Dec(EEPROM_Read(0x34));
    Relay_off = Bcd2Dec(EEPROM_Read(0x35));
    CLRWDT();
}

void show_loss(void)
{
    IntToStr(Fid_loss, work_str);
    work_str_2[0] = (Fid_loss >= 10) ? work_str[4] : '0';
    work_str_2[1] = '.';
    work_str_2[2] = work_str[5];
    if (type == 4 || type == 5) led_wr_str(4, 6, work_str_2, 3);
    else if (type != 0) led_wr_str(1, 0, work_str_2, 3);
}

//***************** ESP32 link *****************

static void fill_status(esp_status_t *st)
{
    uint8_t f = 0;
    if (Auto) f |= ESP_F_AUTO;
    if (bypas) f |= ESP_F_BYPASS;
    if (SW) f |= ESP_F_SW;
    if (Overload) f |= ESP_F_OVERLOAD;
    if (Test) f |= ESP_F_TEST;
    if (tuning) f |= ESP_F_TUNING;
    if (dysp) f |= ESP_F_DISPLAY_ON;
    if (P_High) f |= ESP_F_P_HIGH;
    st->flags = f;
    st->ind = ind;
    st->cap = cap;
    st->power = (int16_t)(tuning ? PWR : Power);
    st->swr = (int16_t)(tuning ? SWR : last_swr);
    st->l_nh = calc_l_nh();
    st->c_pf = calc_c_pf();
    st->disp_type = type;
}

// Draw the message buffer. 2-line displays: lines 0-1, 16 characters each
// (plus a space to blank column 16). 128x64: lines 0-3, 10 characters.
static void msg_draw(void)
{
    uint8_t l;
    led_hold = 0;
    if (type == 4 || type == 5) {
        for (l = 0; l < 4; l++) led_wr_str((uint8_t)(l * 2), 4, &msg_text[l * ESP_TEXT_COLS], 10);
    } else {
        for (l = 0; l < 2; l++) {
            led_wr_str(l, 0, &msg_text[l * ESP_TEXT_COLS], ESP_TEXT_COLS);
            if (type != 1) led_wr_str(l, ESP_TEXT_COLS, " ", 1);
        }
    }
    led_hold = 1;
}

static void msg_show(uint8_t secs)
{
    if (type == 0) return;           // no display
    if (secs == 0) { msg_end(); return; }
    (void)wake_if_off();
    if (Dysp_delay != 0) dysp_cnt = (int)((Dysp_delay + secs) * dysp_cnt_mult);
    msg_draw();
    msg_cnt = (int)(secs * dysp_cnt_mult);
    if (msg_cnt == 0) msg_cnt = 1;
}

// Back to the normal screen
static void msg_end(void)
{
    uint8_t i;
    if (led_hold == 0) { msg_cnt = 0; return; }
    for (i = 0; i < sizeof msg_text; i++) msg_text[i] = ' ';
    msg_draw();                      // blank the message area
    led_hold = 0;
    msg_cnt = 0;
    lcd_prep_short = 1;
    Loss_mode = 0;
    lcd_prep();                      // labels and L/C
    show_mode_mark();
    SWR_old = 10000;                 // values redraw on the next pass
    Power_old = 10000;
}

// Run one command. Returns 1 for text commands, which usually come in a
// burst, so the caller keeps exchanging frames.
static uint8_t esp_run(const esp_cmd_t *c)
{
    uint8_t i;
    if (c->cmd < ESP_CMD_TEXT_CLR) msg_end();

    switch (c->cmd) {
    case ESP_CMD_TUNE:
        Soft_tune = 1;             // button_proc() runs the tune next pass
        break;
    case ESP_CMD_RESET:
        display_wake();
        show_reset();
        bypas = 0;
        break;
    case ESP_CMD_BYPASS:
        display_wake();
        if ((c->arg[0] ? 1 : 0) != bypas) bypass_toggle();
        break;
    case ESP_CMD_AUTO:
        display_wake();
        if (bypas == 0 && (c->arg[0] ? 1 : 0) != Auto) auto_toggle();
        break;
    case ESP_CMD_SET_LC:
        display_wake();
        if (bypas == 0) {
            ind = c->arg[0] & 0x7F;
            cap = c->arg[1] & 0x7F;
            SW = c->arg[2] ? 1 : 0;
            set_ind(ind);
            set_cap(cap);
            set_sw(SW);
            lcd_ind();
            EEPROM_Write(255, cap);
            EEPROM_Write(254, ind);
            EEPROM_Write(253, SW);
        }
        break;
    case ESP_CMD_WAKE:
        display_wake();
        break;
    case ESP_CMD_TEXT_CLR:
        for (i = 0; i < sizeof msg_text; i++) msg_text[i] = ' ';
        return 1;
    case ESP_CMD_TEXT_PUT:
        i = c->arg[0];
        if (i < sizeof msg_text) {
            msg_text[i] = (c->arg[1] >= ' ' && c->arg[1] <= '~') ? (char)c->arg[1] : ' ';
            if (i + 1u < sizeof msg_text)
                msg_text[i + 1] = (c->arg[2] >= ' ' && c->arg[2] <= '~') ? (char)c->arg[2] : ' ';
        }
        return 1;
    case ESP_CMD_TEXT_SHOW:
        if (Power < 10 && !tuning) msg_show(c->arg[0]);
        break;
    default:
        break;
    }
    return 0;
}

static void esp_service(void)
{
    esp_status_t st;
    esp_cmd_t c;
    uint8_t n, miss = 0;

    for (n = 0; n < 100; n++) {
        CLRWDT();
        fill_status(&st);
        if (!esp_link_exchange(&st, &c)) {
            // In a burst the ESP32 needs a moment to queue the next frame
            if (n == 0 || ++miss > 3) return;
            Delay_ms(10);
            continue;
        }
        miss = 0;
        esp_link_done();
        if (Test) return;          // remote control is off in test mode
        if (!esp_run(&c)) return;
        Delay_ms(10);
    }
}

// Called from the wait-for-RF loop during a tune: returns 1 if the ESP32
// asked for RESET (other commands stay pending until the tune ends).
uint8_t esp_abort_requested(void)
{
    esp_status_t st;
    esp_cmd_t c;

    fill_status(&st);
    if (!esp_link_exchange(&st, &c)) return 0;
    if (c.cmd != ESP_CMD_RESET) return 0;
    esp_link_done();
    return 1;
}
