// main.h - measurement and tuning routines (included once, from main.c)
// Ported from N7DDC (David Fainitski) ATU-100 firmware V3.2, 2016.
//
// Changes from the mikroC original: mikroC bit syntax (x.Bn) and library
// calls replaced (see compat.h); the wait-for-RF loop in get_swr() also
// polls the ESP32 so a remote RESET can abort a tune.

static uint8_t ind = 0, cap = 0, SW = 0, step_cap = 0, step_ind = 0, L_linear = 0, C_linear = 0,
               L_q = 7, C_q = 7, D_correction = 1, L_invert = 0, L_mult = 1, C_mult = 1,
               P_High = 0, K_Mult = 32, Overload = 0, Loss_ind = 0, Relay_off = 0;
static int Rel_Del, min_for_start, max_for_start, max_swr;
int SWR, PWR, P_max, swr_a;
uint8_t rready = 0, p_cnt = 0;

void btn_push(void);
void lcd_prep(void);
void lcd_swr(int);
void lcd_pwr(void);
void show_pwr(int, int);
void lcd_ind(void);
void show_reset(void);
void cells_init(void);
void test_init(void);
void button_proc(void);
void button_proc_test(void);
void button_delay(void);
void show_loss(void);

void atu_reset(void);
int get_reverse(void);
int get_forward(void);
int correction(int);
void get_swr(void);
void get_pwr(void);
void set_ind(uint8_t);
void set_cap(uint8_t);
void set_sw(uint8_t);
void coarse_cap(void);
void sharp_cap(void);
void sharp_ind(void);
void coarse_tune(void);
void tune(void);
void sub_tune(void);

uint8_t esp_abort_requested(void);   // main.c

int correction(int input)
{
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

int get_reverse(void)
{
    int Reverse;
    FVRCON = 0b10000001;            // ADC Vref 1.024 V
    while (!FVRCONbits.FVRRDY) { }
    Reverse = ADC_Get_Sample(0);
    if (Reverse <= 1000) return Reverse;
    FVRCON = 0b10000010;            // 2.048 V
    while (!FVRCONbits.FVRRDY) { }
    Reverse = ADC_Get_Sample(0);
    if (Reverse <= 1000) return Reverse * 2;
    FVRCON = 0b10000011;            // 4.096 V
    while (!FVRCONbits.FVRRDY) { }
    Reverse = ADC_Get_Sample(0);
    return Reverse * 4;
}

int get_forward(void)
{
    int Forward;
    FVRCON = 0b10000001;
    while (!FVRCONbits.FVRRDY) { }
    Forward = ADC_Get_Sample(1);
    if (Forward <= 1000) {
        Overload = 0;
        return Forward;
    }
    FVRCON = 0b10000010;
    while (!FVRCONbits.FVRRDY) { }
    Forward = ADC_Get_Sample(1);
    if (Forward <= 1000) {
        Overload = 0;
        return Forward * 2;
    }
    FVRCON = 0b10000011;
    while (!FVRCONbits.FVRRDY) { }
    Forward = ADC_Get_Sample(1);
    if (Forward > 1000) Overload = 1;
    else Overload = 0;
    return Forward * 4;
}

void get_pwr(void)
{
    long Forward, Reverse;
    float p;
    CLRWDT();

    Forward = get_forward();
    Reverse = get_reverse();
    if (D_correction == 1) p = correction((int)(Forward * 3));
    else p = Forward * 3;

    if (Reverse >= Forward)
        Forward = 999;
    else {
        Forward = ((Forward + Reverse) * 100) / (Forward - Reverse);
        if (Forward > 999) Forward = 999;
    }

    p = p * K_Mult / 1000.0;   // mV to volts on input
    p = p / 1.414;
    if (P_High == 1) p = p * p / 50;     // 0 - 1500 W
    else p = p * p / 5;                  // 0 - 151.0 W
    p = p + 0.5;

    PWR = (int)p;
    if (Forward < 100) SWR = 999;
    else SWR = (int)Forward;
}

void get_swr(void)
{
    uint8_t esp_cnt = 0;
    get_pwr();
    if (p_cnt != 100) {
        p_cnt += 1;
        if (PWR > P_max) P_max = PWR;
    } else {
        p_cnt = 0;
        show_pwr(P_max, SWR);
        P_max = 0;
    }
    while (PWR < min_for_start || (PWR > max_for_start && max_for_start > 0)) {  // wait for usable RF
        CLRWDT();
        get_pwr();
        if (p_cnt != 100) {
            p_cnt += 1;
            if (PWR > P_max) P_max = PWR;
        } else {
            p_cnt = 0;
            show_pwr(P_max, SWR);
            P_max = 0;
        }

        if (Button(BTN_TUNE, 5, 1)) rready = 1;
        uint8_t pressed = Button(BTN_TUNE, 5, 0);   // always runs, as in the original
        if (rready == 1 && pressed) {               // Tune pressed: abort
            show_reset();
            SWR = 0;
            return;
        }
        if ((++esp_cnt & 0x1F) == 0 && esp_abort_requested()) { // remote RESET: abort
            show_reset();
            SWR = 0;
            return;
        }
    }
}

void set_ind(uint8_t Ind)
{
    if (L_invert == 0) {
        Ind_005 = BIT(Ind, 0);
        Ind_011 = BIT(Ind, 1);
        Ind_022 = BIT(Ind, 2);
        Ind_045 = BIT(Ind, 3);
        Ind_1   = BIT(Ind, 4);
        Ind_22  = BIT(Ind, 5);
        Ind_45  = BIT(Ind, 6);
    } else {
        Ind_005 = !BIT(Ind, 0);
        Ind_011 = !BIT(Ind, 1);
        Ind_022 = !BIT(Ind, 2);
        Ind_045 = !BIT(Ind, 3);
        Ind_1   = !BIT(Ind, 4);
        Ind_22  = !BIT(Ind, 5);
        Ind_45  = !BIT(Ind, 6);
    }
    VDelay_ms(Rel_Del);
}

void set_cap(uint8_t Cap)
{
    Cap_10   = BIT(Cap, 0);
    Cap_22   = BIT(Cap, 1);
    Cap_47   = BIT(Cap, 2);
    Cap_100  = BIT(Cap, 3);
    Cap_220  = BIT(Cap, 4);
    Cap_470  = BIT(Cap, 5);
    Cap_1000 = BIT(Cap, 6);
    VDelay_ms(Rel_Del);
}

void set_sw(uint8_t sw)   // 0 - IN, 1 - OUT
{
    Cap_sw = sw ? 1 : 0;
    VDelay_ms(Rel_Del);
}

void atu_reset(void)
{
    ind = 0;
    cap = 0;
    set_ind(ind);
    set_cap(cap);
    VDelay_ms(Rel_Del);
}

void coarse_cap(void)
{
    uint8_t step = 3;
    uint8_t count;
    int min_swr;

    cap = 0;
    set_cap(cap);
    step_cap = step;
    get_swr(); if (SWR == 0) return;
    min_swr = SWR + SWR / 20;
    for (count = step; count <= 31;) {
        set_cap((uint8_t)(count * C_mult));
        get_swr(); if (SWR == 0) return;
        if (SWR < min_swr) {
            min_swr = SWR + SWR / 20;
            cap = (uint8_t)(count * C_mult);
            step_cap = step;
            if (SWR < 120) break;
            count += step;
            if (C_linear == 0 && count == 9) count = 8;
            else if (C_linear == 0 && count == 17) { count = 16; step = 4; }
        } else break;
    }
    set_cap(cap);
}

void coarse_tune(void)
{
    uint8_t step = 3;
    uint8_t count;
    uint8_t mem_cap, mem_step_cap;
    int min_swr;

    mem_cap = 0;
    step_ind = step;
    mem_step_cap = 3;
    min_swr = SWR + SWR / 20;
    for (count = 0; count <= 31;) {
        set_ind((uint8_t)(count * L_mult));
        coarse_cap();
        get_swr(); if (SWR == 0) return;
        if (SWR < min_swr) {
            min_swr = SWR + SWR / 20;
            ind = (uint8_t)(count * L_mult);
            mem_cap = cap;
            step_ind = step;
            mem_step_cap = step_cap;
            if (SWR < 120) break;
            count += step;
            if (L_linear == 0 && count == 9) count = 8;
            else if (L_linear == 0 && count == 17) { count = 16; step = 4; }
        } else break;
    }
    cap = mem_cap;
    set_ind(ind);
    set_cap(cap);
    step_cap = mem_step_cap;
    Delay_ms(10);
}

void sharp_cap(void)
{
    uint8_t range, count, max_range, min_range;
    int min_swr;
    range = (uint8_t)(step_cap * C_mult);

    max_range = (uint8_t)(cap + range);
    if (max_range > 32 * C_mult - 1) max_range = (uint8_t)(32 * C_mult - 1);
    if (cap > range) min_range = (uint8_t)(cap - range); else min_range = 0;
    cap = min_range;
    set_cap(cap);
    get_swr(); if (SWR == 0) return;
    min_swr = SWR;
    for (count = (uint8_t)(min_range + C_mult); count <= max_range; count += C_mult) {
        set_cap(count);
        get_swr(); if (SWR == 0) return;
        if (SWR >= min_swr) { Delay_ms(10); get_swr(); }
        if (SWR >= min_swr) { Delay_ms(10); get_swr(); }
        if (SWR < min_swr) {
            min_swr = SWR;
            cap = count;
            if (SWR < 120) break;
        } else break;
    }
    set_cap(cap);
}

void sharp_ind(void)
{
    uint8_t range, count, max_range, min_range;
    int min_SWR;
    range = (uint8_t)(step_ind * L_mult);

    max_range = (uint8_t)(ind + range);
    if (max_range > 32 * L_mult - 1) max_range = (uint8_t)(32 * L_mult - 1);
    if (ind > range) min_range = (uint8_t)(ind - range); else min_range = 0;
    ind = min_range;
    set_ind(ind);
    get_swr(); if (SWR == 0) return;
    min_SWR = SWR;
    for (count = (uint8_t)(min_range + L_mult); count <= max_range; count += L_mult) {
        set_ind(count);
        get_swr(); if (SWR == 0) return;
        if (SWR >= min_SWR) { Delay_ms(10); get_swr(); }
        if (SWR >= min_SWR) { Delay_ms(10); get_swr(); }
        if (SWR < min_SWR) {
            min_SWR = SWR;
            ind = count;
            if (SWR < 120) break;
        } else break;
    }
    set_ind(ind);
}

void sub_tune(void)
{
    int swr_mem;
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

    SW = SW ? 0 : 1;
    atu_reset();
    set_sw(SW);
    Delay_ms(50);
    get_swr(); if (SWR < 120) return;

    coarse_tune(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;
    sharp_ind(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;
    sharp_cap(); if (SWR == 0) { atu_reset(); return; }
    get_swr(); if (SWR < 120) return;

    if (SWR > swr_mem) {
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

void tune(void)
{
    CLRWDT();
    p_cnt = 0;
    P_max = 0;
    rready = 0;
    get_swr();
    if (SWR < 110) return;
    atu_reset();
    if (Loss_ind == 0) lcd_ind();
    Delay_ms(50);
    get_swr();
    swr_a = SWR;
    if (SWR < 110) return;
    if (max_swr > 110 && SWR > max_swr) return;

    sub_tune(); if (SWR == 0) { atu_reset(); return; }
    if (SWR < 120) return;
    if (C_q == 5 && L_q == 5) return;

    if (L_q > 5) {
        step_ind = L_mult;
        L_mult = 1;
        sharp_ind();
    }
    // Stock 3.2 returned here when SWR < 120, leaving L_mult at 1, so later coarse
    // tunes only reached a quarter of the inductor range until a power cycle.
    // Fall through instead so both multipliers are always restored below.
    if (SWR >= 120 && C_q > 5) {
        step_cap = C_mult;
        C_mult = 1;
        sharp_cap();
    }
    if (L_q == 5) L_mult = 1;
    else if (L_q == 6) L_mult = 2;
    else if (L_q == 7) L_mult = 4;
    if (C_q == 5) C_mult = 1;
    else if (C_q == 6) C_mult = 2;
    else if (C_q == 7) C_mult = 4;
    CLRWDT();
}
