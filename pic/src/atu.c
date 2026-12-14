// Measurement and the auto-tune algorithm.
//
// A port of main.h from N7DDC's ATU-100 Extended firmware 3.2 (mikroC PRO) to MPLAB XC8.
// The algorithm and its constants are unchanged. Changes:
//   - the display calls are gone (show_pwr, lcd_ind)
//   - get_swr() polls the serial link, so R, V and X work during a tune, and X stops it
//   - get_pwr() keeps the raw detector readings for the serial status lines

#include "hw.h"
#include "atu.h"

uint8_t ind = 0, cap = 0, SW = 0, step_cap = 0, step_ind = 0;
uint8_t L_linear = 0, C_linear = 0, L_q = 7, C_q = 7, D_correction = 1, L_invert = 0;
uint8_t L_mult = 1, C_mult = 1;
uint8_t P_High = 0, K_Mult = 32, Overload = 0, Relay_off = 0;
uint8_t Rel_Del;
int16_t min_for_start, max_for_start, max_swr;
int16_t SWR, PWR, swr_a;
uint8_t rready = 0;
uint16_t fwd_mv, rvs_mv;
volatile uint8_t tuning, tune_cancel;

static int16_t correction(int16_t input) {
    if (input <= 80) return 0;
    if (input <= 171) input += 244;
    else if (input <= 328) input += 254;
    else if (input <= 582) input += 280;
    else if (input <= 820) input += 297;
    else if (input <= 1100) input += 310;
    else if (input <= 2181) input += 430;
    else if (input <= 3322) input += 484;
    else if (input <= 4623) input += 530;
    else if (input <= 5862) input += 648;
    else if (input <= 7146) input += 743;
    else if (input <= 8502) input += 800;
    else if (input <= 10500) input += 840;
    else input += 860;
    return input;
}

// Select the FVR range and wait for it to settle.
static void fvr(uint8_t range) {
    FVRCON = (uint8_t)(0b10000000 | range);   // FVREN, ADC reference = 1.024/2.048/4.096 V
    while (!FVRCONbits.FVRRDY) continue;
}

static int16_t get_reverse(void) {
    int16_t r;
    fvr(1);
    r = (int16_t)adc_sample(0);
    if (r <= 1000) return r;
    fvr(2);
    r = (int16_t)adc_sample(0);
    if (r <= 1000) return r * 2;
    fvr(3);
    r = (int16_t)adc_sample(0);
    return r * 4;
}

static int16_t get_forward(void) {
    int16_t f;
    fvr(1);
    f = (int16_t)adc_sample(1);
    if (f <= 1000) {
        Overload = 0;
        return f;
    }
    fvr(2);
    f = (int16_t)adc_sample(1);
    if (f <= 1000) {
        Overload = 0;
        return f * 2;
    }
    fvr(3);
    f = (int16_t)adc_sample(1);
    Overload = (f > 1000);
    return f * 4;
}

void get_pwr(void) {
    int32_t Forward, Reverse;
    float p;
    CLRWDT();

    Forward = get_forward();
    Reverse = get_reverse();
    fwd_mv = (uint16_t)Forward;
    rvs_mv = (uint16_t)Reverse;
    if (D_correction == 1) p = correction((int16_t)(Forward * 3));
    else p = (float)(Forward * 3);

    if (Reverse >= Forward)
        Forward = 999;
    else {
        Forward = ((Forward + Reverse) * 100) / (Forward - Reverse);
        if (Forward > 999) Forward = 999;
    }

    p = p * K_Mult / 1000.0f;     // mV to volts on the input
    p = p / 1.414f;
    if (P_High == 1) p = p * p / 50;  // 0 - 1500 W
    else p = p * p / 5;               // 0 - 151.0 W, in 0.1 W
    p = p + 0.5f;                     // rounding

    PWR = (int16_t)p;
    if (Forward < 100) SWR = 999;
    else SWR = (int16_t)Forward;
}

// Measure, waiting for usable RF. SWR = 0 means the tune was stopped (Tune button or X).
void get_swr(void) {
    get_pwr();
    serial_poll_busy();
    if (tune_cancel) {
        SWR = 0;
        return;
    }
    while (PWR < min_for_start || (PWR > max_for_start && max_for_start > 0)) {  // wait for good power
        CLRWDT();
        get_pwr();
        serial_poll_busy();
        if (tune_cancel) {
            SWR = 0;
            return;
        }
        if (button(BTN_TUNE, 5, 1)) rready = 1;
        if (rready == 1 && button(BTN_TUNE, 5, 0)) {  // Tune pressed: give up and reset
            show_reset();
            SWR = 0;
            return;
        }
    }
}

void set_ind(uint8_t Ind) {
    if (L_invert) Ind = (uint8_t)~Ind;
    Ind_005 = Ind & 1;
    Ind_011 = (Ind >> 1) & 1;
    Ind_022 = (Ind >> 2) & 1;
    Ind_045 = (Ind >> 3) & 1;
    Ind_1   = (Ind >> 4) & 1;
    Ind_22  = (Ind >> 5) & 1;
    Ind_45  = (Ind >> 6) & 1;
    delay_ms(Rel_Del);
}

void set_cap(uint8_t Cap) {
    Cap_10   = Cap & 1;
    Cap_22   = (Cap >> 1) & 1;
    Cap_47   = (Cap >> 2) & 1;
    Cap_100  = (Cap >> 3) & 1;
    Cap_220  = (Cap >> 4) & 1;
    Cap_470  = (Cap >> 5) & 1;
    Cap_1000 = (Cap >> 6) & 1;
    delay_ms(Rel_Del);
}

void set_sw(uint8_t sw) {  // 0 = capacitors on the input side, 1 = output side
    Cap_sw = sw & 1;
    delay_ms(Rel_Del);
}

void atu_reset(void) {
    ind = 0;
    cap = 0;
    set_ind(ind);
    set_cap(cap);
    delay_ms(Rel_Del);
}

void set_mults(void) {
    if (L_q == 5) L_mult = 1;
    else if (L_q == 6) L_mult = 2;
    else if (L_q == 7) L_mult = 4;
    if (C_q == 5) C_mult = 1;
    else if (C_q == 6) C_mult = 2;
    else if (C_q == 7) C_mult = 4;
}

static void coarse_cap(void) {
    uint8_t step = 3;
    uint8_t count;
    int16_t min_swr;

    cap = 0;
    set_cap(cap);
    step_cap = step;
    get_swr();
    if (SWR == 0) return;
    min_swr = SWR + SWR / 20;
    for (count = step; count <= 31;) {
        set_cap(count * C_mult);
        get_swr();
        if (SWR == 0) return;
        if (SWR < min_swr) {
            min_swr = SWR + SWR / 20;
            cap = count * C_mult;
            step_cap = step;
            if (SWR < 120) break;
            count += step;
            if (C_linear == 0 && count == 9) count = 8;
            else if (C_linear == 0 && count == 17) {
                count = 16;
                step = 4;
            }
        } else
            break;
    }
    set_cap(cap);
}

static void coarse_tune(void) {
    uint8_t step = 3;
    uint8_t count;
    uint8_t mem_cap, mem_step_cap;
    int16_t min_swr;

    mem_cap = 0;
    step_ind = step;
    mem_step_cap = 3;
    min_swr = SWR + SWR / 20;
    for (count = 0; count <= 31;) {
        set_ind(count * L_mult);
        coarse_cap();
        get_swr();
        if (SWR == 0) return;
        if (SWR < min_swr) {
            min_swr = SWR + SWR / 20;
            ind = count * L_mult;
            mem_cap = cap;
            step_ind = step;
            mem_step_cap = step_cap;
            if (SWR < 120) break;
            count += step;
            if (L_linear == 0 && count == 9) count = 8;
            else if (L_linear == 0 && count == 17) {
                count = 16;
                step = 4;
            }
        } else
            break;
    }
    cap = mem_cap;
    set_ind(ind);
    set_cap(cap);
    step_cap = mem_step_cap;
    delay_ms(10);
}

static void sharp_cap(void) {
    uint8_t range, count, max_range, min_range;
    int16_t min_swr;
    range = step_cap * C_mult;

    max_range = cap + range;
    if (max_range > 32 * C_mult - 1) max_range = 32 * C_mult - 1;
    if (cap > range) min_range = cap - range;
    else min_range = 0;
    cap = min_range;
    set_cap(cap);
    get_swr();
    if (SWR == 0) return;
    min_swr = SWR;
    for (count = min_range + C_mult; count <= max_range; count += C_mult) {
        set_cap(count);
        get_swr();
        if (SWR == 0) return;
        if (SWR >= min_swr) { delay_ms(10); get_swr(); }
        if (SWR >= min_swr) { delay_ms(10); get_swr(); }
        if (SWR < min_swr) {
            min_swr = SWR;
            cap = count;
            if (SWR < 120) break;
        } else
            break;
    }
    set_cap(cap);
}

static void sharp_ind(void) {
    uint8_t range, count, max_range, min_range;
    int16_t min_swr;
    range = step_ind * L_mult;

    max_range = ind + range;
    if (max_range > 32 * L_mult - 1) max_range = 32 * L_mult - 1;
    if (ind > range) min_range = ind - range;
    else min_range = 0;
    ind = min_range;
    set_ind(ind);
    get_swr();
    if (SWR == 0) return;
    min_swr = SWR;
    for (count = min_range + L_mult; count <= max_range; count += L_mult) {
        set_ind(count);
        get_swr();
        if (SWR == 0) return;
        if (SWR >= min_swr) { delay_ms(10); get_swr(); }
        if (SWR >= min_swr) { delay_ms(10); get_swr(); }
        if (SWR < min_swr) {
            min_swr = SWR;
            ind = count;
            if (SWR < 120) break;
        } else
            break;
    }
    set_ind(ind);
}

static void sub_tune(void) {
    int16_t swr_mem;
    uint8_t ind_mem, cap_mem;

    swr_mem = SWR;
    coarse_tune(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;
    sharp_ind(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;
    sharp_cap(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;

    if (SWR < 200 && SWR < swr_mem && (swr_mem - SWR) > 100) return;
    swr_mem = SWR;
    ind_mem = ind;
    cap_mem = cap;

    // Try with the capacitors on the other side
    SW = SW ? 0 : 1;
    atu_reset();
    set_sw(SW);
    delay_ms(50);
    get_swr(); if (SWR < 120) return;

    coarse_tune(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;
    sharp_ind(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;
    sharp_cap(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;

    if (SWR > swr_mem) {  // the first side was better: go back to it
        SW = SW ? 0 : 1;
        set_sw(SW);
        ind = ind_mem;
        cap = cap_mem;
        set_ind(ind);
        set_cap(cap);
        SWR = swr_mem;
    }
    CLRWDT();
}

void tune(void) {
    CLRWDT();
    rready = 0;
    get_swr();
    if (SWR < 110) return;
    atu_reset();
    delay_ms(50);
    get_swr();
    swr_a = SWR;
    if (SWR < 110) return;
    if (max_swr > 110 && SWR > max_swr) return;

    sub_tune(); if (SWR == 0) { atu_reset(); return; }
    if (SWR < 120) return;
    if (C_q == 5 && L_q == 5) return;

    // Fine pass at single-relay resolution
    if (L_q > 5) {
        step_ind = L_mult;
        L_mult = 1;
        sharp_ind();
    }
    if (SWR < 120) {
        set_mults();
        return;
    }
    if (C_q > 5) {
        step_cap = C_mult;
        C_mult = 1;
        sharp_cap();
    }
    set_mults();
    CLRWDT();
}
