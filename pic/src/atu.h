// Measurement and tuning: a port of N7DDC's main.h, firmware 3.2.
#ifndef ATU_H
#define ATU_H

#include <stdint.h>

// Relay state and tuning working values
extern uint8_t ind, cap, SW, step_cap, step_ind;
extern uint8_t L_linear, C_linear, L_q, C_q, D_correction, L_invert, L_mult, C_mult;
extern uint8_t P_High, K_Mult, Overload, Relay_off;
extern uint8_t Rel_Del;
extern int16_t min_for_start, max_for_start, max_swr;
extern int16_t SWR, PWR, swr_a;
extern uint8_t rready;

// Last raw detector readings, mV at the pins (for the F and V status fields)
extern uint16_t fwd_mv, rvs_mv;

// Set while a tune runs; set tune_cancel to make it stop at the next measurement.
extern volatile uint8_t tuning, tune_cancel;

void get_pwr(void);
void get_swr(void);
void set_ind(uint8_t Ind);
void set_cap(uint8_t Cap);
void set_sw(uint8_t sw);
void atu_reset(void);
void tune(void);
void set_mults(void);

// Provided by main.c: called from inside the tune's measurement loops
void show_reset(void);
void serial_poll_busy(void);

#endif
