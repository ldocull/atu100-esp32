// esp_link.h - PIC <-> ESP32 link over the shared display I2C bus
//
// The PIC is the only bus master. The ESP32 is an I2C slave at ESP_ADDR.
// Once per main-loop pass the PIC:
//   1. writes a STATUS frame to the ESP32, then
//   2. reads a COMMAND frame back.
// Each command carries a sequence number. The PIC runs a command once,
// then echoes its sequence number as ack_seq in the next STATUS frame so
// the ESP32 knows it was done. A missing ESP32 (address NACK) is ignored.
//
// STATUS frame, PIC -> ESP32 (16 bytes)
//   0  0xA5 magic           8-9  SWR x100, little endian (0 = no RF)
//   1  protocol version     10-11 L in nH, little endian
//   2  ack_seq              12-13 C in pF, little endian
//   3  flags (ESP_F_*)      14   reserved (0)
//   4  ind relay bits       15   checksum: all 16 bytes sum to 0 (mod 256)
//   5  cap relay bits
//   6-7 power, little endian: 0.1 W units, or 1 W units if ESP_F_P_HIGH
//
// COMMAND frame, ESP32 -> PIC (7 bytes)
//   0  0x5A magic   1  seq   2  cmd (ESP_CMD_*)   3-5  args   6  checksum
//
// Keep this file in step with esp32/src/link.rs.
#ifndef ESP_LINK_H
#define ESP_LINK_H

#include <stdint.h>

#define ESP_ADDR          0x42      // 7-bit I2C address of the ESP32
#define ESP_PROTO_VER     1

#define ESP_STATUS_MAGIC  0xA5
#define ESP_STATUS_LEN    16
#define ESP_CMD_MAGIC     0x5A
#define ESP_CMD_LEN       7

// status flags
#define ESP_F_AUTO        0x01
#define ESP_F_BYPASS      0x02
#define ESP_F_SW          0x04      // C on output side
#define ESP_F_OVERLOAD    0x08
#define ESP_F_TEST        0x10
#define ESP_F_TUNING      0x20
#define ESP_F_DISPLAY_ON  0x40
#define ESP_F_P_HIGH      0x80      // power in 1 W units (high power mode)

// commands
#define ESP_CMD_NOP       0
#define ESP_CMD_TUNE      1         // start a tune cycle (like a long Tune press)
#define ESP_CMD_RESET     2         // reset L/C (like a short Tune press); aborts a tune
#define ESP_CMD_BYPASS    3         // arg0: 0 = off, 1 = on
#define ESP_CMD_AUTO      4         // arg0: 0 = off, 1 = on
#define ESP_CMD_SET_LC    5         // arg0 ind bits, arg1 cap bits, arg2 SW (0/1)
#define ESP_CMD_WAKE      6         // display on

typedef struct {
    uint8_t flags;
    uint8_t ind;
    uint8_t cap;
    int16_t power;
    int16_t swr;
    uint16_t l_nh;
    uint16_t c_pf;
} esp_status_t;

typedef struct {
    uint8_t cmd;
    uint8_t arg[3];
} esp_cmd_t;

// Send status and fetch a command. Returns 1 if *cmd holds a new command
// to run (cmd != NOP and not yet done). The caller must then call
// esp_link_done() once it has run it.
uint8_t esp_link_exchange(const esp_status_t *st, esp_cmd_t *cmd);
void esp_link_done(void);

#endif
