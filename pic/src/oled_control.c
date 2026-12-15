// oled_control.c - 1602 LCD (PCF8574) / SSD1306 OLED driver and soft I2C
// Ported from N7DDC (David Fainitski) ATU-100 firmware V3.2.
//
// Changes from the mikroC original:
//  - Soft_I2C_Write returns the ACK bit, and Soft_I2C_Read was added, so the
//    ESP32 link can share the bus.
//  - SCL release waits for the line to go high (clock stretching), with a
//    timeout, because the ESP32 I2C slave may hold SCL low.
#include "oled_control.h"
#include "font5x8.h"

#define SCL_DIR   TRISBbits.TRISB6
#define SDA_DIR   TRISBbits.TRISB7
#define SCL_LAT   LATBbits.LATB6
#define SDA_LAT   LATBbits.LATB7
#define SCL_IN    PORTBbits.RB6
#define SDA_IN    PORTBbits.RB7

static uint8_t RS, RW, E, LED;
static uint8_t led_addr, led_type;
static uint8_t shift_line;
static uint8_t oled_shift;
uint8_t led_hold = 0;

static void oled_init(void);
static void send_command(uint8_t oled_command);
static void set_addressing(uint8_t pagenum, uint8_t c_start);
static void oled_wr_str(uint8_t col, uint8_t page, const char *str, uint8_t leng);

// Spread the low 4 bits of n so each bit fills two output bits
// (the font is drawn double height).
static uint8_t spread4(uint8_t n)
{
    uint8_t r = 0;
    if (n & 0x01) r |= 0x03;
    if (n & 0x02) r |= 0x0C;
    if (n & 0x04) r |= 0x30;
    if (n & 0x08) r |= 0xC0;
    return r;
}

static void led_send(uint8_t nible)
{
    uint8_t sdata;
    RW = 0; E = 1;
    sdata = (uint8_t)(nible << 4);
    if (LED) sdata += 8;
    if (E) sdata += 4;
    if (RW) sdata += 2;
    if (RS) sdata += 1;

    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(sdata);
    Soft_I2C_Stop();
    Delay_ms(1);
    sdata -= 4;  // E = 0
    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(sdata);
    Soft_I2C_Stop();
    Delay_ms(1);
}

void led_init(void)
{
    shift_line = EEPROM_Read(7);
    oled_shift = EEPROM_Read(8);
    if (led_type > 1) {
        oled_init();
    } else if (led_type == 1) {   // 1602 LCD
        LED = 1;
        RS = 0;
        led_send(3);
        Delay_ms(5);
        led_send(3);
        Delay_ms(1);
        led_send(3);
        led_send(2);

        led_send(2);
        led_send(8);

        led_send(0);
        led_send(8);        // LCD off

        led_send(0);
        led_send(1);        // clear
        Delay_ms(5);

        led_send(0);
        led_send(4 + 2);    // I/D, S

        led_send(0);
        led_send(8 + 4);    // LCD on
    }
}

void dysp_on(void)
{
    if (led_type > 1) send_command(0xAF);
    else if (led_type == 1) {
        LED = 1;
        RS = 0;
        led_send(0);
        led_send(0);
    }
}

void dysp_off(void)
{
    if (led_type > 1) send_command(0xAE);
    else if (led_type == 1) {
        LED = 0;
        RS = 0;
        led_send(0);
        led_send(0);
    }
}

static void oled_init(void)
{
    uint8_t i, r;
    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(0);          // command stream
    Soft_I2C_Write(0xAE);       // display off

    if (led_type == 2 || led_type == 3) {   // 128x32 OLED
        Soft_I2C_Write(0xD5); Soft_I2C_Write(0x80);   // clock division
        Soft_I2C_Write(0xA8); Soft_I2C_Write(0x3F);   // multiplexer
        Soft_I2C_Write(0xD3);                         // offset
        if (led_type == 2) Soft_I2C_Write((uint8_t)(0 + shift_line));
        else Soft_I2C_Write((uint8_t)(31 + shift_line));
        Soft_I2C_Write(0x40);                         // start line 0
        Soft_I2C_Write(0x8D); Soft_I2C_Write(0x14);   // charge pump internal
        Soft_I2C_Write(0x81); Soft_I2C_Write(180);    // contrast
        Soft_I2C_Write(0xD9); Soft_I2C_Write(0x22);   // pre-charge
        Soft_I2C_Write(0x20); Soft_I2C_Write(0x02);   // page addressing
        Soft_I2C_Write(0x21); Soft_I2C_Write(0); Soft_I2C_Write(127);
        Soft_I2C_Write(0x2E);                         // stop scrolling
        if (led_type == 2) { Soft_I2C_Write(0xA0); Soft_I2C_Write(0xC0); }
        else               { Soft_I2C_Write(0xA1); Soft_I2C_Write(0xC8); }
        Soft_I2C_Write(0xDA); Soft_I2C_Write(0x02);   // COM pins
        Soft_I2C_Write(0xDB); Soft_I2C_Write(0x40);   // VCOM detect
    } else {                                  // 128x64 OLED
        Soft_I2C_Write(0xD5); Soft_I2C_Write(0x80);
        Soft_I2C_Write(0xA8); Soft_I2C_Write(63);
        Soft_I2C_Write(0xD3); Soft_I2C_Write(shift_line);
        Soft_I2C_Write(0x40);
        Soft_I2C_Write(0x8D); Soft_I2C_Write(0x14);
        Soft_I2C_Write(0x81); Soft_I2C_Write(255);
        Soft_I2C_Write(0xD9); Soft_I2C_Write(0xF1);
        Soft_I2C_Write(0x20); Soft_I2C_Write(0x02);
        Soft_I2C_Write(0x21); Soft_I2C_Write(0); Soft_I2C_Write(127);
        Soft_I2C_Write(0x2E);
        if (led_type == 4) { Soft_I2C_Write(0xA0); Soft_I2C_Write(0xC0); }
        else               { Soft_I2C_Write(0xA1); Soft_I2C_Write(0xC8); }
        Soft_I2C_Write(0xDA); Soft_I2C_Write(0x12);
        Soft_I2C_Write(0xDB); Soft_I2C_Write(0x40);
    }
    Soft_I2C_Write(0xA4);       // follow RAM
    Soft_I2C_Write(0xA6);       // normal (not inverse)
    Soft_I2C_Stop();

    // clear the display RAM
    Delay_ms(100);
    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(64);
    if (led_type == 2 || led_type == 3) {
        for (r = 0; r <= 3; r++) {
            set_addressing(r, 0);
            for (i = 0; i < 128; i++) Soft_I2C_Write(0);
        }
    } else {
        for (r = 0; r <= 7; r++) {
            set_addressing(r, 0);
            for (i = 0; i < 128; i++) Soft_I2C_Write(0);
        }
    }
    Soft_I2C_Stop();
    send_command(0xAF);         // display on
}

static void send_command(uint8_t oled_command)
{
    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(128);        // single command
    Soft_I2C_Write(oled_command);
    Soft_I2C_Stop();
}

static void set_addressing(uint8_t pagenum, uint8_t c_start)
{
    uint8_t a, b, c;
    c = (uint8_t)(c_start + oled_shift);
    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(0);
    Soft_I2C_Write((uint8_t)(0xB0 + pagenum));
    b = c / 16;
    a = (uint8_t)(c - b * 16);
    Soft_I2C_Write(a);
    Soft_I2C_Write((uint8_t)(0x10 + b));

    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(64);
}

void led_wr_str(uint8_t col, uint8_t pos, const char *str, uint8_t leng)
{
    uint8_t i;
    if (led_hold) return;
    if (led_type == 4 || led_type == 5) {
        oled_wr_str(pos, col, str, leng);                 // 128x64
    } else if (led_type == 2 || led_type == 3) {
        oled_wr_str((uint8_t)(7 * pos + 4), (uint8_t)(col * 2), str, leng);  // 128x32
    } else {                                            // 1602 LCD
        RS = 0;
        led_send((uint8_t)(8 + col * 4));
        led_send(pos);
        RS = 1;
        for (i = 0; i < leng; i++) {
            led_send((uint8_t)((uint8_t)str[i] >> 4));
            led_send((uint8_t)str[i]);
        }
    }
}

static void oled_wr_str(uint8_t col, uint8_t page, const char *str, uint8_t leng)
{
    uint8_t i, h, g, w1, w2;
    uint8_t even = (page == 2 || page == 4 || page == 6);

    Soft_I2C_Start();
    Soft_I2C_Write(led_addr);
    Soft_I2C_Write(64);
    set_addressing(page, col);

    for (i = 0; i < leng; i++) {        // upper half of the characters
        g = (str[i] == 0) ? 0 : (uint8_t)(str[i] - 32);
        for (h = 0; h <= 4; h++) {
            w1 = font5x8[g * 5 + h];
            w2 = even ? (uint8_t)(spread4(w1 & 0x07) << 2) : spread4(w1 & 0x0F);
            Soft_I2C_Write(w2);
            if (led_type == 4 || led_type == 5) Soft_I2C_Write(w2);
        }
        Soft_I2C_Write(0);
        Soft_I2C_Write(0);
    }
    set_addressing((uint8_t)(page + 1), col);

    for (i = 0; i < leng; i++) {        // lower half
        g = (str[i] == 0) ? 0 : (uint8_t)(str[i] - 32);
        for (h = 0; h <= 4; h++) {
            w1 = font5x8[g * 5 + h];
            w2 = even ? spread4((w1 >> 3) & 0x0F) : spread4(w1 >> 4);
            Soft_I2C_Write(w2);
            if (led_type == 4 || led_type == 5) Soft_I2C_Write(w2);
        }
        Soft_I2C_Write(0);
        Soft_I2C_Write(0);
    }
    Soft_I2C_Stop();
}

// ---------------------------------------------------------------- soft I2C
// Open-drain emulation: LAT stays 0, TRIS=1 releases the line (pull-up),
// TRIS=0 pulls it low. The PIC never drives the bus high.

static void scl_release(void)
{
    uint8_t t = 200;
    SCL_DIR = 1;
    while (!SCL_IN && --t) { Delay_us(5); }   // allow clock stretching (~1 ms)
}

void Soft_I2C_Init(void)
{
    led_addr = EEPROM_Read(0);   // 4E/7E for 1602, 78/7A for OLED
    led_type = EEPROM_Read(1);
    if (led_type == 0) {         // two-colour LED on RB6/RB7
        SCL_DIR = 0;
        SDA_DIR = 0;
        SCL_LAT = 1;
        SDA_LAT = 1;
    } else {
        SCL_DIR = 1;
        SDA_DIR = 1;
        SCL_LAT = 0;
        SDA_LAT = 0;
    }
}

uint8_t Soft_I2C_Enabled(void)
{
    return led_type != 0;
}

void Soft_I2C_Start(void)
{
    if (led_type == 0) return;
    scl_release();
    Delay_us(5);
    SDA_DIR = 1;
    Delay_us(5);
    SDA_DIR = 0;
    Delay_us(5);
    SCL_DIR = 0;
    Delay_us(5);
}

uint8_t Soft_I2C_Write(uint8_t d)
{
    uint8_t i, ack;
    if (led_type == 0) return 0;
    for (i = 0; i < 8; i++) {
        SDA_DIR = (d & 0x80) ? 1 : 0;
        Delay_us(5);
        scl_release();
        Delay_us(5);
        SCL_DIR = 0;
        Delay_us(5);
        d <<= 1;
    }
    SDA_DIR = 1;                 // release SDA for ACK
    Delay_us(5);
    scl_release();
    Delay_us(5);
    ack = SDA_IN ? 0 : 1;
    SCL_DIR = 0;
    Delay_us(5);
    return ack;
}

uint8_t Soft_I2C_Read(uint8_t ack)
{
    uint8_t i, d = 0;
    if (led_type == 0) return 0xFF;
    SDA_DIR = 1;
    for (i = 0; i < 8; i++) {
        Delay_us(5);
        scl_release();
        Delay_us(5);
        d = (uint8_t)((d << 1) | (SDA_IN ? 1 : 0));
        SCL_DIR = 0;
    }
    SDA_DIR = ack ? 0 : 1;       // ACK pulls SDA low, NACK leaves it high
    Delay_us(5);
    scl_release();
    Delay_us(5);
    SCL_DIR = 0;
    Delay_us(5);
    SDA_DIR = 1;
    return d;
}

void Soft_I2C_Stop(void)
{
    if (led_type == 0) return;
    SDA_DIR = 0;
    Delay_us(5);
    scl_release();
    Delay_us(5);
    SDA_DIR = 1;
    Delay_us(5);
}
