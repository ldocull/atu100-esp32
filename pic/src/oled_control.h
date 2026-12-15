// oled_control.h - display driver and bit-banged I2C bus (RB6 SCL, RB7 SDA)
// Ported from N7DDC (David Fainitski) ATU-100 firmware V3.2.
// The same bus also carries the ESP32 link (see esp_link.h).
#ifndef OLED_CONTROL_H
#define OLED_CONTROL_H

#include "compat.h"

void led_init(void);
void dysp_on(void);
void dysp_off(void);
void led_wr_str(uint8_t col, uint8_t pos, const char *str, uint8_t leng);

// While non-zero, led_wr_str() draws nothing: an ESP32 message is on the
// screen. The message code clears it around its own drawing.
extern uint8_t led_hold;

// Soft I2C master. The bus is only driven when an I2C display type is set
// in EEPROM cell 1 (type 0 uses RB6/RB7 for a two-colour LED instead).
void Soft_I2C_Init(void);
void Soft_I2C_Start(void);
uint8_t Soft_I2C_Write(uint8_t d);      // returns 1 if the slave ACKed
uint8_t Soft_I2C_Read(uint8_t ack);     // ack=1: ACK (more bytes), 0: NACK
void Soft_I2C_Stop(void);
uint8_t Soft_I2C_Enabled(void);

#endif
