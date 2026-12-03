#include "interact_hw.h"

#include "bsp/subboard.h"
#include "device.h"
#include "driver/i2c_master.h"
#include "driver/rmt_encoder.h"
#include "driver/rmt_tx.h"
#include "esp_adc/adc_oneshot.h"
#include "esp_log.h"
#include "esp_rom_sys.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "led_pattern.h"
#include "soc/soc_caps.h"
#include "ui.h"
#include <string.h>

static const char *TAG = "rg_interact";

#define INTERACT_BOARD_TYPE 0x16U
#define EEPROM_IMAGE_SIZE 0x86U
#define EEPROM_DESC_CRC_OFF 0x34U
#define EEPROM_MFG_DATA_OFF 0x36U
#define EEPROM_MFG_CRC_OFF 0x3EU
#define EEPROM_PARAM_DATA_OFF 0x40U
#define EEPROM_PARAM_CRC_OFF 0x84U
#define EEPROM_I2C_FREQ_HZ 100000U
#define EEPROM_TIMEOUT_MS 80
#define DEBOUNCE_COUNT 3U

#if CONFIG_IDF_TARGET_ESP32S31
#define LDR_S31_ZERO_CODE 2196
#define LDR_S31_HIGH_CODE 4393
#endif
#if SOC_ADC_ATTEN_NUM <= 1
#define INTERACT_ADC_ATTEN ADC_ATTEN_DB_0
#else
#define INTERACT_ADC_ATTEN ADC_ATTEN_DB_12
#endif

// 实机核对：底部扩展槽（SLOT_RIGHT / 0x51）正放，顶部左→右为 LED0..LED3；
// 顶部扩展槽（SLOT_LEFT / 0x50）倒置 180°，物理顺序倒置。
// 按键下方 LED4/LED5 固定置灭，待后续加装 MX 机械按键再启用（见 #56）。
static const uint8_t k_slot_led_map[BSP_SUBBOARD_SLOT_COUNT][RG_LED_COUNT] = {
    {3, 2, 1, 0},
    {0, 1, 2, 3},
};

static StaticSemaphore_t s_lock_storage;
static SemaphoreHandle_t s_lock;
static TaskHandle_t s_task;
static rg_led_state s_led;

typedef struct {
  bool attached;
  bsp_subboard_slot_t slot;
  uint8_t eeprom_addr;
  rmt_channel_handle_t rmt_chan;
  rmt_encoder_handle_t rmt_enc;
  adc_oneshot_unit_handle_t adc;
  adc_channel_t ldr_channel;
  rg_rgb last_frame[RG_LED_COUNT];
  bool frame_valid;
} hw_ctx_t;

static uint16_t read_le16(const uint8_t *p) {
  return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint16_t eeprom_crc16(const uint8_t *data, size_t len) {
  uint16_t crc = 0xFFFFU;
  for (size_t i = 0; i < len; i++) {
    crc ^= data[i];
    for (int bit = 0; bit < 8; bit++) {
      crc = (crc & 1U) ? (uint16_t)((crc >> 1) ^ 0xA001U) : (uint16_t)(crc >> 1);
    }
  }
  return crc;
}

static bool probe_interact_eeprom(i2c_master_bus_handle_t bus,
                                  i2c_master_dev_handle_t dev, uint8_t addr) {
  if (!bus || !dev)
    return false;
  if (i2c_master_probe(bus, addr, 50) != ESP_OK)
    return false;
  uint8_t reg0 = 0x00;
  uint8_t raw[EEPROM_IMAGE_SIZE];
  if (i2c_master_transmit_receive(dev, &reg0, 1, raw, sizeof(raw),
                                  EEPROM_TIMEOUT_MS) != ESP_OK)
    return false;
  if (memcmp(raw, "ESP", 3) != 0 || raw[0x03U] != INTERACT_BOARD_TYPE)
    return false;
  if (read_le16(raw + EEPROM_DESC_CRC_OFF) !=
          eeprom_crc16(raw, EEPROM_DESC_CRC_OFF) ||
      read_le16(raw + EEPROM_MFG_CRC_OFF) !=
          eeprom_crc16(raw + EEPROM_MFG_DATA_OFF,
                       EEPROM_MFG_CRC_OFF - EEPROM_MFG_DATA_OFF) ||
      read_le16(raw + EEPROM_PARAM_CRC_OFF) !=
          eeprom_crc16(raw + EEPROM_PARAM_DATA_OFF,
                       EEPROM_PARAM_CRC_OFF - EEPROM_PARAM_DATA_OFF))
    return false;
  return read_le16(raw + 0x42U) <= 0x40U;
}

static bool send_leds(hw_ctx_t *hw, const rg_rgb leds[RG_LED_COUNT]) {
  if (!hw->rmt_chan || !hw->rmt_enc)
    return false;
  // 发送完整 6 颗串联帧：仅填充顶部 4 颗，按键下方 LED4/LED5 显式输出 (0,0,0)。
  uint8_t grb[RG_LED_HW_COUNT * 3U] = {0};
  const uint8_t *map = k_slot_led_map[hw->slot];
  for (size_t i = 0; i < RG_LED_COUNT; i++) {
    uint8_t dst = map[i];
    grb[dst * 3U + 0U] = leds[i].g;
    grb[dst * 3U + 1U] = leds[i].r;
    grb[dst * 3U + 2U] = leds[i].b;
  }
  const rmt_transmit_config_t tx_cfg = {.loop_count = 0};
  if (rmt_transmit(hw->rmt_chan, hw->rmt_enc, grb, sizeof(grb), &tx_cfg) !=
      ESP_OK)
    return false;
  if (rmt_tx_wait_all_done(hw->rmt_chan, 50) != ESP_OK)
    return false;
  esp_rom_delay_us(60);
  return true;
}

static void hw_detach(hw_ctx_t *hw) {
  if (hw->rmt_chan && hw->rmt_enc) {
    rg_rgb zeros[RG_LED_COUNT] = {0};
    (void)send_leds(hw, zeros);
  }
  if (hw->rmt_chan) {
    (void)rmt_disable(hw->rmt_chan);
    (void)rmt_del_channel(hw->rmt_chan);
    hw->rmt_chan = NULL;
  }
  if (hw->rmt_enc) {
    (void)rmt_del_encoder(hw->rmt_enc);
    hw->rmt_enc = NULL;
  }
  if (hw->adc) {
    (void)adc_oneshot_del_unit(hw->adc);
    hw->adc = NULL;
  }
  hw->attached = false;
  hw->frame_valid = false;
  xSemaphoreTake(s_lock, portMAX_DELAY);
  rg_led_reset_light(&s_led);
  xSemaphoreGive(s_lock);
}

static bool hw_attach(hw_ctx_t *hw, bsp_subboard_slot_t slot, uint8_t addr) {
  gpio_num_t ws_io = bsp_subboard_map_gpio(slot, GPIO_NUM_15);
  gpio_num_t ldr_io = bsp_subboard_map_gpio(slot, GPIO_NUM_53);

  const rmt_tx_channel_config_t tx_cfg = {
      .gpio_num = ws_io,
      .clk_src = RMT_CLK_SRC_DEFAULT,
      .resolution_hz = 10 * 1000 * 1000,
      .mem_block_symbols = SOC_RMT_MEM_WORDS_PER_CHANNEL,
      .trans_queue_depth = 1,
  };
  if (rmt_new_tx_channel(&tx_cfg, &hw->rmt_chan) != ESP_OK) {
    ESP_LOGW(TAG, "WS2812 RMT 通道创建失败 (GPIO%d)", ws_io);
    return false;
  }
  const rmt_bytes_encoder_config_t enc_cfg = {
      .bit0 = {.level0 = 1, .duration0 = 3, .level1 = 0, .duration1 = 9},
      .bit1 = {.level0 = 1, .duration0 = 9, .level1 = 0, .duration1 = 3},
      .flags.msb_first = 1,
  };
  if (rmt_new_bytes_encoder(&enc_cfg, &hw->rmt_enc) != ESP_OK ||
      rmt_enable(hw->rmt_chan) != ESP_OK) {
    ESP_LOGW(TAG, "WS2812 RMT 编码器/使能失败");
    hw_detach(hw);
    return false;
  }

  // 光敏 ADC 初始化失败时仅降级固定亮度，不影响灯语。
  adc_unit_t unit = ADC_UNIT_1;
  adc_channel_t chan = 0;
  if (adc_oneshot_io_to_channel(ldr_io, &unit, &chan) == ESP_OK) {
    const adc_oneshot_unit_init_cfg_t unit_cfg = {
        .unit_id = unit,
        .ulp_mode = ADC_ULP_MODE_DISABLE,
    };
    const adc_oneshot_chan_cfg_t chan_cfg = {
        .bitwidth = ADC_BITWIDTH_DEFAULT,
        .atten = INTERACT_ADC_ATTEN,
    };
    if (adc_oneshot_new_unit(&unit_cfg, &hw->adc) == ESP_OK) {
      if (adc_oneshot_config_channel(hw->adc, chan, &chan_cfg) == ESP_OK) {
        hw->ldr_channel = chan;
      } else {
        (void)adc_oneshot_del_unit(hw->adc);
        hw->adc = NULL;
      }
    }
  }

  hw->slot = slot;
  hw->eeprom_addr = addr;
  hw->attached = true;
  hw->frame_valid = false;
  rg_rgb zeros[RG_LED_COUNT] = {0};
  (void)send_leds(hw, zeros);
  ESP_LOGI(TAG, "互动模块已挂载: slot=%s addr=0x%02X ws2812=GPIO%d ldr=GPIO%d(%s)",
           slot == BSP_SUBBOARD_SLOT_LEFT ? "left" : "right", addr, ws_io,
           ldr_io, hw->adc ? "adc" : "fallback");
  return true;
}

static void sample_ldr(hw_ctx_t *hw) {
  if (!hw->adc)
    return;
  int raw = 0;
  if (adc_oneshot_read(hw->adc, hw->ldr_channel, &raw) != ESP_OK) {
    xSemaphoreTake(s_lock, portMAX_DELAY);
    rg_led_reset_light(&s_led);
    xSemaphoreGive(s_lock);
    return;
  }
#if CONFIG_IDF_TARGET_ESP32S31
  const bool inverted = (hw->ldr_channel & 1U) == 0U;
  int level = inverted ? (LDR_S31_ZERO_CODE - raw) : (raw - LDR_S31_ZERO_CODE);
  const int span =
      inverted ? LDR_S31_ZERO_CODE : (LDR_S31_HIGH_CODE - LDR_S31_ZERO_CODE);
#else
  int level = raw;
  const int span = (1 << SOC_ADC_DIGI_MAX_BITWIDTH) - 1;
#endif
  if (level < 0)
    level = 0;
  if (level > span)
    level = span;
  uint8_t percent = (uint8_t)((level * 100 + span / 2) / span);
  xSemaphoreTake(s_lock, portMAX_DELAY);
  rg_led_update_light(&s_led, percent);
  xSemaphoreGive(s_lock);
}

static void interact_task(void *context) {
  (void)context;
  if (bsp_subboard_init() != ESP_OK) {
    ESP_LOGW(TAG, "扩展槽初始化失败，灯语任务停用");
    goto stop;
  }
  i2c_master_bus_handle_t bus = bsp_subboard_get_i2c_bus();
  if (!bus) {
    goto stop;
  }

  i2c_master_dev_handle_t devs[BSP_SUBBOARD_SLOT_COUNT] = {NULL, NULL};
  uint8_t addrs[BSP_SUBBOARD_SLOT_COUNT] = {BSP_SUBBOARD_EEPROM_ADDR_LEFT,
                                            BSP_SUBBOARD_EEPROM_ADDR_RIGHT};
  for (size_t i = 0; i < BSP_SUBBOARD_SLOT_COUNT; i++) {
    bsp_subboard_slot_config_t cfg = {0};
    if (bsp_subboard_get_slot_config((bsp_subboard_slot_t)i, &cfg) == ESP_OK)
      addrs[i] = cfg.eeprom_addr;
    const i2c_device_config_t dev_cfg = {
        .dev_addr_length = I2C_ADDR_BIT_LEN_7,
        .device_address = addrs[i],
        .scl_speed_hz = EEPROM_I2C_FREQ_HZ,
    };
    (void)i2c_master_bus_add_device(bus, &dev_cfg, &devs[i]);
  }

  hw_ctx_t hw = {0};
  uint8_t hit_count[BSP_SUBBOARD_SLOT_COUNT] = {0, 0};
  uint8_t miss_count = 0;
  uint64_t last_probe = 0;
  uint64_t last_ldr = 0;

  for (;;) {
    uint64_t now = rg_now();
    if (!hw.attached) {
      if (last_probe == 0 || now - last_probe >= 500ULL) {
        last_probe = now;
        for (size_t i = 0; i < BSP_SUBBOARD_SLOT_COUNT; i++) {
          if (probe_interact_eeprom(bus, devs[i], addrs[i])) {
            if (++hit_count[i] >= DEBOUNCE_COUNT) {
              hit_count[0] = hit_count[1] = 0;
              miss_count = 0;
              if (hw_attach(&hw, (bsp_subboard_slot_t)i, addrs[i])) {
                last_probe = now;
                last_ldr = 0;
                break;
              }
            }
          } else {
            hit_count[i] = 0;
          }
        }
      }
      if (!hw.attached) {
        (void)ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(500));
        continue;
      }
    }

    if (now - last_probe >= 500ULL) {
      last_probe = now;
      if (i2c_master_probe(bus, hw.eeprom_addr, 50) == ESP_OK) {
        miss_count = 0;
      } else if (++miss_count >= DEBOUNCE_COUNT) {
        ESP_LOGI(TAG, "互动模块已移除");
        hw_detach(&hw);
        continue;
      }
    }

    if (now - last_ldr >= 250ULL) {
      last_ldr = now;
      sample_ldr(&hw);
    }

    rg_rgb frame[RG_LED_COUNT];
    bool screen_on = rg_ui_screen_on();
    xSemaphoreTake(s_lock, portMAX_DELAY);
    rg_led_render(&s_led, now, screen_on, frame);
    xSemaphoreGive(s_lock);

    if (!hw.frame_valid || memcmp(frame, hw.last_frame, sizeof(frame)) != 0) {
      if (send_leds(&hw, frame)) {
        memcpy(hw.last_frame, frame, sizeof(frame));
        hw.frame_valid = true;
      }
    }

    (void)ulTaskNotifyTake(pdTRUE, pdMS_TO_TICKS(33));
  }

stop:
  xSemaphoreTake(s_lock, portMAX_DELAY);
  s_task = NULL;
  xSemaphoreGive(s_lock);
  vTaskDelete(NULL);
}

void rg_interact_start(void) {
  if (s_lock)
    return;
  s_lock = xSemaphoreCreateMutexStatic(&s_lock_storage);
  rg_led_init(&s_led);
  xSemaphoreTake(s_lock, portMAX_DELAY);
  if (xTaskCreate(interact_task, "rg_interact", 3072, NULL, 3, &s_task) !=
      pdPASS) {
    ESP_LOGW(TAG, "创建 rg_interact 任务失败");
    s_task = NULL;
  }
  xSemaphoreGive(s_lock);
}

void rg_interact_set_active(bool active) {
  if (!s_lock)
    return;
  if (xSemaphoreTake(s_lock, pdMS_TO_TICKS(10)) != pdTRUE)
    return;
  rg_led_set_active(&s_led, active);
  if (s_task)
    xTaskNotifyGive(s_task);
  xSemaphoreGive(s_lock);
}

void rg_interact_apply_snapshot(const cJSON *snapshot, uint64_t now) {
  if (!s_lock || !snapshot)
    return;

  rg_led_session items[RG_LED_MAX_SESSIONS];
  size_t count = 0;
  const cJSON *sessions = cJSON_GetObjectItemCaseSensitive(snapshot, "sessions");
  const cJSON *item = NULL;
  cJSON_ArrayForEach(item, sessions) {
    if (count >= RG_LED_MAX_SESSIONS)
      break;
    const char *id = rg_string(item, "id");
    size_t len = strnlen(id, RG_LED_ID_MAX - 1U);
    memcpy(items[count].id, id, len);
    items[count].id[len] = '\0';
    items[count].state = rg_led_parse_state(rg_string(item, "state"));
    count++;
  }

  const cJSON *led_flag =
      cJSON_GetObjectItemCaseSensitive(snapshot, "led_enabled");
  bool next_enabled = cJSON_IsBool(led_flag) ? cJSON_IsTrue(led_flag) : true;

  if (xSemaphoreTake(s_lock, pdMS_TO_TICKS(10)) != pdTRUE)
    return;
  rg_led_apply_snapshot(&s_led, items, count, now);
  if (next_enabled != s_led.enabled)
    rg_led_set_enabled(&s_led, next_enabled);
  if (s_task)
    xTaskNotifyGive(s_task);
  xSemaphoreGive(s_lock);
}
