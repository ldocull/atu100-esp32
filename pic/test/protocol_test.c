// Feeds command lines to main.c's handler and checks the replies. Hardware calls are stubbed.
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "xc.h"
#define main fw_main
#include "../src/main.c"
#undef main

XC_REGS(XC_DEF)

static char out[512];
static void cap_out(const char *s) { strncat(out, s, sizeof out - strlen(out) - 1); }
void uart_init(void) {}
void uart_isr(void) {}
void uart_putc(char c) { char s[2] = {c, 0}; cap_out(s); }
void uart_puts(const char *s) { cap_out(s); }
void uart_putu(uint16_t v) { char s[8]; snprintf(s, sizeof s, "%u", v); cap_out(s); }
char *uart_line(void) { return 0; }
void uart_line_done(void) {}
uint8_t uart_line_waiting(void) { return 0; }
static uint8_t ee[256];
uint8_t ee_read(uint8_t a) { return ee[a]; }
void ee_write(uint8_t a, uint8_t v) { ee[a] = v; }
void delay_ms(uint16_t ms) { (void)ms; }
uint16_t adc_sample(uint8_t ch) { return ch ? 500 : 20; }   // 500 mV forward, 20 mV reverse
uint8_t button(uint8_t p, uint8_t ms, uint8_t a) { (void)p; (void)ms; (void)a; return 0; }
uint8_t bcd2dec(uint8_t b) { return (uint8_t)((b >> 4) * 10 + (b & 15)); }
uint8_t dec2bcd(uint8_t d) { return d; }
void pic_init(void) {}

static void expect(const char *cmd, uint8_t busy, const char *reply) {
    out[0] = 0;
    handle_line(cmd, busy);
    if (strcmp(out, reply) != 0) {
        printf("FAIL: %s%s\n  got:  %s  want: %s", busy ? "(busy) " : "", cmd, out, reply);
        assert(0);
    }
}

int main(void) {
    FVRCONbits.FVRRDY = 1;
    K_Mult = 10;
    D_correction = 1;
    Auto = 1;

    expect("V", 0, "I ATU-100 EXT 3.2-esp 1\n");
    expect("  v ", 0, "I ATU-100 EXT 3.2-esp 1\n");
    expect("R", 0, "R L=0 C=0 W=0 F=0 V=0 P=0 S=999 M=A\n");
    expect("S 45 12 1", 0, "OK\n");
    expect("R", 0, "R L=45 C=12 W=1 F=0 V=0 P=0 S=999 M=A\n");
    expect("S 128 0 0", 0, "E args\n");
    expect("S 1 2", 0, "E args\n");
    expect("S 1 2 3 4", 0, "E args\n");
    expect("S 1 2 x", 0, "E args\n");
    expect("S 9999999 1 1", 0, "E args\n");
    expect("R 5", 0, "E args\n");
    expect("Q", 0, "E unknown\n");
    expect("RX", 0, "E unknown\n");
    expect("", 0, "");

    expect("B 1", 0, "OK\n");
    expect("R", 0, "R L=0 C=0 W=1 F=0 V=0 P=0 S=999 M=B\n");
    expect("A 0", 0, "OK\n");                 // while bypassed: remembered for later
    assert(ee[2] == 0);
    expect("B 0", 0, "OK\n");
    expect("R", 0, "R L=45 C=12 W=1 F=0 V=0 P=0 S=999 M=M\n");
    expect("A 1", 0, "OK\n");
    assert(ee[2] == 1);
    expect("B 2", 0, "E args\n");

    expect("X", 0, "OK\n");
    assert(!tune_cancel);
    expect("T", 0, "OK\n");
    assert(Soft_tune == 1);
    Soft_tune = 0;

    tuning = 1;                               // as during a tune
    expect("T", 1, "E busy\n");
    expect("S 1 1 1", 1, "E busy\n");
    expect("A 0", 1, "E busy\n");
    expect("V", 1, "I ATU-100 EXT 3.2-esp 1\n");
    get_pwr();
    expect("R", 1, "R L=45 C=12 W=1 F=500 V=20 P=37 S=108 M=A\n");
    expect("X", 1, "OK\n");
    assert(tune_cancel);
    get_swr();                                // a cancelled tune reads SWR 0
    assert(SWR == 0);

    puts("protocol_test: pass");
    return 0;
}
