// esp_link.c - PIC <-> ESP32 link over the shared display I2C bus
// Protocol described in esp_link.h.
#include "esp_link.h"
#include "oled_control.h"
#include "compat.h"

static uint8_t ack_seq = 0;      // last command sequence handled
static uint8_t pending_seq = 0;  // sequence of the command handed to the caller
static uint16_t user_id[4];      // firmware fingerprint, see esp_link.h

// Read one word of configuration space (0x8000 + addr)
static uint16_t config_read(uint8_t addr)
{
    uint16_t v;
    EEADRH = 0;
    EEADRL = addr;
    EECON1bits.CFGS = 1;
    EECON1bits.EEPGD = 1;
    EECON1bits.RD = 1;
    NOP();
    NOP();
    v = (uint16_t)(((uint16_t)EEDATH << 8) | EEDATL);
    EECON1bits.CFGS = 0;
    EECON1bits.EEPGD = 0;
    return v;
}

void esp_link_init(void)
{
    uint8_t i;
    for (i = 0; i < 4; i++) user_id[i] = config_read(i);
}

uint8_t esp_link_exchange(const esp_status_t *st, esp_cmd_t *cmd)
{
    uint8_t tx[ESP_STATUS_LEN];
    uint8_t rx[ESP_CMD_LEN];
    uint8_t i, sum;

    if (!Soft_I2C_Enabled()) return 0;

    tx[0]  = ESP_STATUS_MAGIC;
    tx[1]  = ESP_PROTO_VER;
    tx[2]  = ack_seq;
    tx[3]  = st->flags;
    tx[4]  = st->ind;
    tx[5]  = st->cap;
    tx[6]  = (uint8_t)st->power;
    tx[7]  = (uint8_t)((uint16_t)st->power >> 8);
    tx[8]  = (uint8_t)st->swr;
    tx[9]  = (uint8_t)((uint16_t)st->swr >> 8);
    tx[10] = (uint8_t)st->l_nh;
    tx[11] = (uint8_t)(st->l_nh >> 8);
    tx[12] = (uint8_t)st->c_pf;
    tx[13] = (uint8_t)(st->c_pf >> 8);
    for (i = 0; i < 4; i++) {
        tx[14 + 2 * i] = (uint8_t)user_id[i];
        tx[15 + 2 * i] = (uint8_t)(user_id[i] >> 8);
    }
    tx[22] = st->disp_type;
    sum = 0;
    for (i = 0; i < ESP_STATUS_LEN - 1; i++) sum += tx[i];
    tx[ESP_STATUS_LEN - 1] = (uint8_t)(0u - sum);

    // write status
    Soft_I2C_Start();
    if (!Soft_I2C_Write((uint8_t)(ESP_ADDR << 1))) {   // no ESP32 on the bus
        Soft_I2C_Stop();
        return 0;
    }
    for (i = 0; i < ESP_STATUS_LEN; i++) Soft_I2C_Write(tx[i]);
    Soft_I2C_Stop();

    // The ESP32 swaps the frame in its TX FIFO when it gets the status; a
    // read that overlaps the swap comes back garbled.
    Delay_ms(ESP_TURNAROUND_MS);

    // read command
    Soft_I2C_Start();
    if (!Soft_I2C_Write((uint8_t)((ESP_ADDR << 1) | 1))) {
        Soft_I2C_Stop();
        return 0;
    }
    for (i = 0; i < ESP_CMD_LEN; i++) {
        rx[i] = Soft_I2C_Read(i < ESP_CMD_LEN - 1);
    }
    Soft_I2C_Stop();

    sum = 0;
    for (i = 0; i < ESP_CMD_LEN; i++) sum += rx[i];
    if (rx[0] != ESP_CMD_MAGIC || sum != 0) return 0;

    if (rx[2] == ESP_CMD_NOP) {      // keep in step with the ESP32's sequence
        ack_seq = rx[1];
        return 0;
    }
    if (rx[1] == ack_seq) return 0;  // already done

    pending_seq = rx[1];
    cmd->cmd = rx[2];
    cmd->arg[0] = rx[3];
    cmd->arg[1] = rx[4];
    cmd->arg[2] = rx[5];
    return 1;
}

void esp_link_done(void)
{
    ack_seq = pending_seq;
}
