// esp_link.h - PIC <-> ESP32 link over the shared display I2C bus
//
// The PIC is the only bus master. The ESP32 is an I2C slave at ESP_ADDR.
// Once per main-loop pass the PIC:
//   1. writes a STATUS frame to the ESP32, then
//   2. pauses ESP_TURNAROUND_MS while the ESP32 loads its reply
//      (it does so about 3 ms after the status), then
//   3. reads a COMMAND frame back.
// Each command carries a sequence number. The PIC runs a command once,
// then echoes its sequence number as ack_seq in the next STATUS frame so
// the ESP32 knows it was done. A missing ESP32 (address NACK) is ignored.
//
// STATUS frame, PIC -> ESP32 (24 bytes, protocol version 2)
//   0  0xA5 magic           8-9  SWR x100, little endian (0 = no RF)
//   1  protocol version     10-11 L in nH, little endian
//   2  ack_seq              12-13 C in pF, little endian
//   3  flags (ESP_F_*)      14-21 user ID words 0-3, little endian: the
//   4  ind relay bits             firmware fingerprint the ESP32 wrote
//   5  cap relay bits             when it programmed this chip
//   6-7 power, little endian: 0.1 W units, or 1 W units if ESP_F_P_HIGH
//   22 display type (EEPROM cell 1)
//   23 checksum: all 24 bytes sum to 0 (mod 256)
// Version 1 frames were 16 bytes: bytes 0-13 as above, 14 = 0, 15 = checksum.
//
// COMMAND frame, ESP32 -> PIC (7 bytes)
//   0  0x5A magic   1  seq   2  cmd (ESP_CMD_*)   3-5  args   6  checksum
//
// Text messages: the ESP32 sends TEXT_CLR, then TEXT_PUT for the non-blank
// characters, then TEXT_SHOW. The PIC keeps exchanging frames without
// waiting for its main loop while TEXT_CLR/TEXT_PUT commands arrive.
// The text buffer is 4 lines of 16 characters. 2-line displays show lines
// 0-1 (16 characters); 128x64 OLEDs show lines 0-3, 10 characters each.
// The message stays until its time runs out, RF power appears, a button
// is pressed or another command arrives; then the normal screen returns.
//
// Keep this file in step with esp32/src/link.rs.
#ifndef ESP_LINK_H
#define ESP_LINK_H

#include <stdint.h>

#define ESP_ADDR          0x42      // 7-bit I2C address of the ESP32
#define ESP_PROTO_VER     2

#define ESP_STATUS_MAGIC  0xA5
#define ESP_STATUS_LEN    24
#define ESP_CMD_MAGIC     0x5A
#define ESP_CMD_LEN       7
#define ESP_TURNAROUND_MS 8         // PIC's pause between STATUS and COMMAND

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
#define ESP_CMD_TEXT_CLR  7         // fill the text buffer with spaces
#define ESP_CMD_TEXT_PUT  8         // arg0 index (0-63), arg1-2 two characters
#define ESP_CMD_TEXT_SHOW 9         // arg0 seconds to show (0 = normal screen now)
#define ESP_CMD_SET_LC_NO_RF 10     // like SET_LC, but skipped (and acked) if there is RF

#define ESP_TEXT_LINES    4
#define ESP_TEXT_COLS     16

typedef struct {
    uint8_t flags;
    uint8_t ind;
    uint8_t cap;
    int16_t power;
    int16_t swr;
    uint16_t l_nh;
    uint16_t c_pf;
    uint8_t disp_type;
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

// Read the user ID words once at start-up (sent in every STATUS frame).
void esp_link_init(void);

#endif
