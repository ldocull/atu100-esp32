// ATU-100 Extended board firmware, 3.2-esp.
//
// A port of N7DDC's main.c, firmware 3.2 (mikroC PRO), to MPLAB XC8, with the display code
// removed and a serial command link to the ESP32 added on the display pins (RB6/RB7). The
// buttons, Auto mode, Tx_req, test modes and the EEPROM layout work as in the original.
// Protocol: docs/serial-protocol.md.

#include <ctype.h>
#include "hw.h"
#include "uart.h"
#include "atu.h"

#define FW_VERSION_LINE "I ATU-100 EXT 3.2-esp 1\n"

// State from the original main.c (display-only variables dropped)
static int16_t SWR_fixed_old = 0;
static int16_t Power = 0;           // last peak forward power (0.1 W, or W if P_High)
static int16_t SWR_last = 0;        // SWR at that peak, 0 below 1 W
static uint8_t Soft_tune = 0, Auto = 0;
static uint8_t bypas = 0, cap_mem = 0, ind_mem = 0, SW_mem = 0, Auto_mem = 0;
static int16_t Auto_delta;
static uint8_t Test = 0;
static uint8_t L = 1, but = 0;
static uint8_t Dysp_delay = 0;      // EEPROM 0x32: seconds of no RF before "display off"
static uint16_t dysp_cnt = 0;
static uint8_t dysp = 1;            // 0 = idle: with Relay_off set, the relays are released
static uint8_t tune_btn_release;

static void serial_poll(void);
static void send_status(char kind);

void __interrupt() isr(void) {
    uart_isr();
}

// ---------------------------------------------------------------- settings

static void cells_init(void) {
    CLRWDT();
    // 0: display address, 1: display type (no display in this firmware)
    if (ee_read(2) == 1) Auto = 1;
    Rel_Del = bcd2dec(ee_read(3));                       // relay delay, ms
    Auto_delta = bcd2dec(ee_read(4)) * 10;               // Auto mode SWR threshold
    min_for_start = bcd2dec(ee_read(5)) * 10;            // min power to tune
    max_for_start = bcd2dec(ee_read(6)) * 10;            // max power to tune
    // 7, 8: display shift
    max_swr = bcd2dec(ee_read(9)) * 10;                  // max SWR to try
    L_q = ee_read(10);
    L_linear = ee_read(11);
    C_q = ee_read(12);
    C_linear = ee_read(13);
    D_correction = ee_read(14);
    L_invert = ee_read(15);
    // 16..29, 32..45: relay values for the display; 0x33, 0x34: feeder loss display
    P_High = ee_read(0x30);                              // high power board
    K_Mult = bcd2dec(ee_read(0x31));                     // tandem match turns ratio
    Dysp_delay = bcd2dec(ee_read(0x32));                 // display (and relay) off delay
    Relay_off = bcd2dec(ee_read(0x35));                  // release relays when idle
    CLRWDT();
}

static uint16_t dysp_reload(void) {
    return (uint16_t)Dysp_delay * 23 / 10;               // stock: Dysp_delay * 2.3 loops
}

// Leave the idle state (stock: turn the display back on).
static void wake(void) {
    if (dysp == 0) {
        if (Relay_off == 1) {
            set_ind(ind);
            set_cap(cap);
            set_sw(SW);
        }
        dysp = 1;
    }
    dysp_cnt = dysp_reload();
}

// ---------------------------------------------------------------- tune, reset, bypass

void show_reset(void) {
    atu_reset();
    SW = 1;
    set_sw(SW);
    ee_write(255, 0);
    ee_write(254, 0);
    ee_write(253, 1);
    ee_write(252, 0);
    ee_write(251, 0);
    p_Tx = 0;
    n_Tx = 1;
    SWR = 0;
    PWR = 0;
    SWR_fixed_old = 0;
}

static void btn_push(void) {
    CLRWDT();
    tune_cancel = 0;
    tuning = 1;
    tune();
    tuning = 0;
    tune_cancel = 0;
    ee_write(255, cap);
    ee_write(254, ind);
    ee_write(253, SW);
    ee_write(252, (uint8_t)(swr_a / 256));
    ee_write(251, (uint8_t)(swr_a % 256));
    SWR_fixed_old = SWR;
    p_Tx = 0;
    n_Tx = 1;
    send_status('D');
    CLRWDT();
}

static void bypass_set(uint8_t on) {
    if (on && !bypas) {
        bypas = 1;
        cap_mem = cap;
        ind_mem = ind;
        SW_mem = SW;
        cap = 0;
        ind = L_invert ? 255 : 0;
        SW = 1;
        set_ind(ind);
        set_cap(cap);
        set_sw(SW);
        Auto_mem = Auto;
        Auto = 0;
    } else if (!on && bypas) {
        bypas = 0;
        cap = cap_mem;
        ind = ind_mem;
        SW = SW_mem;
        set_cap(cap);
        set_ind(ind);
        set_sw(SW);
        Auto = Auto_mem;
    }
}

// ---------------------------------------------------------------- buttons

static uint8_t any_button(void) {
    return !PIN_AUTO || !PIN_BYP || (!PIN_TUNE && tune_btn_release);
}

static void button_delay(void) {
    if (button(BTN_TUNE, 25, 0) || button(BTN_AUTO, 25, 0) || button(BTN_BYP, 25, 0)) but = 1;
}

static void button_proc_test(void) {
    if (button(BTN_TUNE, 50, 0)) {          // Tune: short press = C side, long = L/C select
        delay_ms(250);
        CLRWDT();
        if (PIN_TUNE) {
            SW = SW ? 0 : 1;
            set_sw(SW);
        } else {
            L = L ? 0 : 1;
        }
        while (button(BTN_TUNE, 50, 0)) CLRWDT();
    }
    if (button(BTN_BYP, 50, 0)) {           // Bypass: step up while held
        CLRWDT();
        while (!PIN_BYP) {
            if (L && ind < 32 * L_mult - 1) {
                ind++;
                set_ind(ind);
            } else if (!L && cap < 32 * C_mult - 1) {   // stock compares with L_mult here
                cap++;
                set_cap(cap);
            }
            delay_ms(30);
            CLRWDT();
        }
    }
    if (button(BTN_AUTO, 50, 0) && bypas == 0) {   // Auto: step down while held
        CLRWDT();
        while (!PIN_AUTO) {
            if (L && ind > 0) {
                ind--;
                set_ind(ind);
            } else if (!L && cap > 0) {
                cap--;
                set_cap(cap);
            }
            delay_ms(30);
            CLRWDT();
        }
    }
}

static void button_proc(void) {
    if (tune_btn_release == 0 && button(BTN_TUNE, 50, 1)) tune_btn_release = 1;
    if (tune_btn_release == 0 && button(BTN_TUNE, 50, 0)) dysp_cnt = dysp_reload();

    if ((button(BTN_TUNE, 50, 0) && tune_btn_release) || Soft_tune) {
        if (dysp == 0) {                    // first press only wakes, as in stock
            wake();
            return;
        }
        dysp_cnt = dysp_reload();
        delay_ms(250);
        CLRWDT();
        if (Soft_tune == 0 && PIN_TUNE) {   // short press: reset
            show_reset();
            bypas = 0;
        } else {                            // long press, Auto mode or T command: tune
            p_Tx = 1;                       // Tx request
            n_Tx = 0;
            delay_ms(250);
            btn_push();
            if (bypas) {                    // stock leaves Auto off here; restore it
                bypas = 0;
                Auto = Auto_mem;
            }
            Soft_tune = 0;
            tune_btn_release = 0;
        }
    }

    if (button(BTN_BYP, 50, 0)) {           // Bypass button
        if (dysp == 0) {
            wake();
            return;
        }
        dysp_cnt = dysp_reload();
        CLRWDT();
        bypass_set(!bypas);
        while (button(BTN_BYP, 50, 0)) CLRWDT();
    }

    if (button(BTN_AUTO, 50, 0) && bypas == 0) {   // Auto button
        if (dysp == 0) {
            wake();
            return;
        }
        dysp_cnt = dysp_reload();
        CLRWDT();
        Auto = Auto ? 0 : 1;
        ee_write(2, Auto);
        while (button(BTN_AUTO, 50, 0)) CLRWDT();
    }
}

// ---------------------------------------------------------------- measurement (stock lcd_pwr)

static void measure(void) {
    int16_t p = 0, SWR_fixed = 0;
    int16_t delta = Auto_delta - 100;
    uint8_t peak_cnt;
    PWR = 0;
    CLRWDT();

    if (dysp == 0 && Relay_off == 1) {      // idle with relays released: wait for RF
        get_pwr();
        if (PWR >= 10) wake();
        return;
    }
    // peak detector, about 0.4 s
    for (peak_cnt = 0; peak_cnt < 120; peak_cnt++) {
        if (any_button()) {
            button_delay();
            if (but == 1) {
                but = 0;
                return;
            }
        }
        if (uart_line_waiting()) return;    // answer the ESP32 first
        get_pwr();
        if (PWR > p) {
            p = PWR;
            SWR_fixed = SWR;
        }
        delay_ms(3);
    }
    CLRWDT();
    if (p >= 100) {                         // round to 1 W above 10 W
        p = (p + 5) / 10;
        p *= 10;
    }
    Power = p;
    if (Power < 10) SWR_fixed = 0;
    SWR_last = SWR_fixed;
    if (Power >= 10) {
        if (Dysp_delay > 0) dysp_cnt = dysp_reload();
        if (dysp == 0) wake();
    }
    // Auto mode: retune when the SWR is above the threshold and has moved
    if (Auto && SWR_fixed >= Auto_delta &&
        ((SWR_fixed > SWR_fixed_old && (SWR_fixed - SWR_fixed_old) > delta) ||
         (SWR_fixed < SWR_fixed_old && (SWR_fixed_old - SWR_fixed) > delta) ||
         SWR_fixed_old == 999))
        Soft_tune = 1;
}

// ---------------------------------------------------------------- serial commands

static void put_field(char key, uint16_t v) {
    uart_putc(' ');
    uart_putc(key);
    uart_putc('=');
    uart_putu(v);
}

// "R ..." or "D ..." status line. See docs/serial-protocol.md.
static void send_status(char kind) {
    int16_t p, s;
    if (tuning || kind == 'D') {
        p = PWR;
        s = SWR;
    } else {
        p = Power;
        s = SWR_last;
    }
    if (s <= 0 || s > 999) s = 999;         // no reading
    if (p < 0) p = 0;
    uart_putc(kind);
    put_field('L', ind & 0x7F);
    put_field('C', cap & 0x7F);
    put_field('W', SW & 1);
    put_field('F', fwd_mv);
    put_field('V', rvs_mv);
    put_field('P', (uint16_t)p);
    put_field('S', (uint16_t)s);
    uart_puts(" M=");
    uart_putc(bypas ? 'B' : (Auto ? 'A' : 'M'));
    uart_putc('\n');
}

static void reply_ok(void) {
    uart_puts("OK\n");
}

static void reply_err(const char *why) {
    uart_puts("E ");
    uart_puts(why);
    uart_putc('\n');
}

// Parse up to 3 unsigned decimal arguments. Returns the count, or 255 on a malformed line.
static uint8_t parse_args(const char *s, uint16_t *v) {
    uint8_t n = 0;
    for (;;) {
        while (*s == ' ' || *s == '\t') s++;
        if (*s == 0) return n;
        if (n == 3 || !isdigit((unsigned char)*s)) return 255;
        v[n] = 0;
        while (isdigit((unsigned char)*s)) {
            if (v[n] > 999) return 255;
            v[n] = v[n] * 10 + (uint16_t)(*s - '0');
            s++;
        }
        if (*s != 0 && *s != ' ' && *s != '\t') return 255;
        n++;
    }
}

static void handle_line(const char *line, uint8_t busy) {
    uint16_t v[3];
    uint8_t n;
    char cmd;

    while (*line == ' ' || *line == '\t') line++;
    if (*line == 0) return;                 // empty line: ignore
    cmd = (char)toupper((unsigned char)*line);
    if (line[1] != 0 && line[1] != ' ' && line[1] != '\t') {
        reply_err("unknown");
        return;
    }
    n = parse_args(line + 1, v);
    if (n == 255) {
        reply_err("args");
        return;
    }

    switch (cmd) {
    case 'R':
        if (n) { reply_err("args"); return; }
        send_status('R');
        return;
    case 'V':
        if (n) { reply_err("args"); return; }
        uart_puts(FW_VERSION_LINE);
        return;
    case 'X':
        if (n) { reply_err("args"); return; }
        if (busy) tune_cancel = 1;          // the tune ends with a D line
        reply_ok();
        return;
    case 'T': case 'S': case 'B': case 'A':
        break;
    default:
        reply_err("unknown");
        return;
    }

    if (busy) {
        reply_err("busy");
        return;
    }

    switch (cmd) {
    case 'T':
        if (n) { reply_err("args"); return; }
        if (Test) { reply_err("test mode"); return; }
        reply_ok();
        wake();
        Soft_tune = 1;                      // runs as the Tune button's long press
        return;
    case 'S':
        if (n != 3 || v[0] > 127 || v[1] > 127 || v[2] > 1) { reply_err("args"); return; }
        if (bypas) {
            bypas = 0;
            Auto = Auto_mem;
        }
        ind = (uint8_t)v[0];
        cap = (uint8_t)v[1];
        SW = (uint8_t)v[2];
        dysp = 1;
        dysp_cnt = dysp_reload();
        set_ind(ind);
        set_cap(cap);
        set_sw(SW);
        SWR_fixed_old = 0;                  // Auto mode may retune if this setting is poor
        reply_ok();
        return;
    case 'B':
        if (n != 1 || v[0] > 1) { reply_err("args"); return; }
        wake();
        bypass_set((uint8_t)v[0]);
        reply_ok();
        return;
    case 'A':
        if (n != 1 || v[0] > 1) { reply_err("args"); return; }
        if (bypas) Auto_mem = (uint8_t)v[0];   // takes effect when bypass ends
        else Auto = (uint8_t)v[0];
        ee_write(2, (uint8_t)v[0]);
        reply_ok();
        return;
    }
}

static void serial_poll(void) {
    char *line = uart_line();
    if (line) {
        handle_line(line, 0);
        uart_line_done();
    }
}

// Called from inside the tune: only R, V and X are carried out.
void serial_poll_busy(void) {
    char *line = uart_line();
    if (line) {
        handle_line(line, 1);
        uart_line_done();
    }
}

// ---------------------------------------------------------------- start-up

static void test_init(void) {
    atu_reset();
    SW = 1;                                 // C to output
    set_sw(SW);
    ee_write(255, cap);
    ee_write(254, ind);
    ee_write(253, SW);
}

void main(void) {
    uint8_t i;

    pic_init();
    uart_init();
    delay_ms(300);
    CLRWDT();
    cells_init();
    delay_ms(300);
    CLRWDT();

    if (!PIN_AUTO && !PIN_BYP) {            // Auto + Bypass held at power-up: test mode
        Test = 1;
        Auto = 0;
    }
    set_mults();

    for (i = 0; i < 5; i++) {               // stock start-up time (was display init)
        delay_ms(300);
        CLRWDT();
    }
    uart_puts(FW_VERSION_LINE);

    if (!PIN_AUTO && !PIN_BYP && !PIN_TUNE) {   // all three held: fast test, all relays on
        uart_puts("I fast test\n");
        set_cap(255);
        set_ind(L_invert ? 0 : 255);
        set_sw(1);
        for (;;) {
            delay_ms(500);
            CLRWDT();
        }
    }
    // Stock's feeder-loss entry (Tune held at power-up) needs the display: not included.

    if (Test == 0) {
        cap = ee_read(255);
        ind = ee_read(254);
        SW = ee_read(253);
        swr_a = (int16_t)(ee_read(252) * 256);
        swr_a += ee_read(251);
        set_ind(ind);
        set_cap(cap);
        set_sw(SW);
    } else {
        uart_puts("I test mode\n");
        test_init();
    }
    tune_btn_release = 1;
    dysp_cnt = dysp_reload();

    for (;;) {
        CLRWDT();
        measure();
        serial_poll();
        if (Test == 0) button_proc();
        else button_proc_test();
        serial_poll();

        if (dysp_cnt != 0) dysp_cnt--;
        else if (Test == 0 && Dysp_delay != 0 && dysp == 1) {   // idle timeout
            if (Relay_off) {
                set_ind(0);
                set_cap(0);
                set_sw(0);
            }
            dysp = 0;
        }
    }
}
