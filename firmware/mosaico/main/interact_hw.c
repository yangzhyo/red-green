#include "interact_hw.h"

#include "bsp/subboard.h"
#include "confirm_ctrl.h"
#include "device.h"
#include "driver/gpio.h"
#include "driver/i2c_master.h"
#include "driver/rmt_encoder.h"
#include "driver/rmt_tx.h"
#include "driver/touch_sens.h"
#include "esp_adc/adc_oneshot.h"
#include "esp_log.h"
#include "esp_rom_sys.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "led_pattern.h"
#include "soc/soc_caps.h"
#include "ui.h"
#include <stdatomic.h>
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

// 物理串联前 4 颗（0..3）为顶部灯带；实机丝印确认正放时左触摸区上方为 LED5、右触摸区上方为 LED4。
// 右槽物理旋转 180 度，因此顶部 4 颗与左右按键灯均按槽位翻转对齐。
static const uint8_t k_slot_led_map[BSP_SUBBOARD_SLOT_COUNT][RG_LED_COUNT] = {
    {0, 1, 2, 3},
    {3, 2, 1, 0},
};
static const uint8_t k_slot_pad_led_map[BSP_SUBBOARD_SLOT_COUNT][2] = {
    {5, 4}, // 左槽（正放）：逻辑左=LED5，逻辑右=LED4
    {4, 5}, // 右槽（旋转 180°）：逻辑左=LED4，逻辑右=LED5
};

static StaticSemaphore_t s_lock_storage;
static SemaphoreHandle_t s_lock;
static TaskHandle_t s_task;
static rg_led_state s_led;
static rg_pad_led_hint s_pad_hint;
static atomic_bool s_pad_left;
static atomic_bool s_pad_right;

typedef struct {
  bool attached;
  bsp_subboard_slot_t slot;
  uint8_t eeprom_addr;
  rmt_channel_handle_t rmt_chan;
  rmt_encoder_handle_t rmt_enc;
  adc_oneshot_unit_handle_t adc;
  adc_channel_t ldr_channel;
  touch_sensor_handle_t touch_ctrl;
  touch_channel_handle_t touch_left;
  touch_channel_handle_t touch_right;
  int touch_left_id;
  int touch_right_id;
  bool touch_enabled;
  bool touch_running;
  rg_rgb last_frame[RG_LED_HW_COUNT];
  bool frame_valid;
} hw_ctx_t;

static int gpio_to_touch_ch(gpio_num_t io) {
  if (io < GPIO_NUM_6 || io > GPIO_NUM_19)
    return -1;
  return (int)io - (int)GPIO_NUM_6;
}

static bool IRAM_ATTR touch_on_active(touch_sensor_handle_t sens,
                                      const touch_active_event_data_t *ev,
                                      void *ctx) {
  (void)sens;
  hw_ctx_t *hw = (hw_ctx_t *)ctx;
  if (ev->chan_id == hw->touch_left_id)
    atomic_store_explicit(&s_pad_left, true, memory_order_relaxed);
  if (ev->chan_id == hw->touch_right_id)
    atomic_store_explicit(&s_pad_right, true, memory_order_relaxed);
  return false;
}

static bool IRAM_ATTR touch_on_inactive(touch_sensor_handle_t sens,
                                        const touch_inactive_event_data_t *ev,
                                        void *ctx) {
  (void)sens;
  hw_ctx_t *hw = (hw_ctx_t *)ctx;
  if (ev->chan_id == hw->touch_left_id)
    atomic_store_explicit(&s_pad_left, false, memory_order_relaxed);
  if (ev->chan_id == hw->touch_right_id)
    atomic_store_explicit(&s_pad_right, false, memory_order_relaxed);
  return false;
}

static void touch_stop(hw_ctx_t *hw) {
  if (hw->touch_running && hw->touch_ctrl) {
    (void)touch_sensor_stop_continuous_scanning(hw->touch_ctrl);
    hw->touch_running = false;
  }
  if (hw->touch_enabled && hw->touch_ctrl) {
    (void)touch_sensor_disable(hw->touch_ctrl);
    hw->touch_enabled = false;
  }
  // 必须先停止连续扫描与控制器，再清零按压状态，杜绝 ISR 竞态卡死按压态。
  atomic_store_explicit(&s_pad_left, false, memory_order_relaxed);
  atomic_store_explicit(&s_pad_right, false, memory_order_relaxed);
  if (hw->touch_left) {
    (void)touch_sensor_del_channel(hw->touch_left);
    hw->touch_left = NULL;
  }
  if (hw->touch_right) {
    (void)touch_sensor_del_channel(hw->touch_right);
    hw->touch_right = NULL;
  }
  if (hw->touch_ctrl) {
    (void)touch_sensor_del_controller(hw->touch_ctrl);
    hw->touch_ctrl = NULL;
  }
  hw->touch_left_id = -1;
  hw->touch_right_id = -1;
}

static void touch_start(hw_ctx_t *hw, bsp_subboard_slot_t slot) {
  gpio_num_t key_l_io = bsp_subboard_map_gpio(slot, GPIO_NUM_13);
  gpio_num_t key_r_io = bsp_subboard_map_gpio(slot, GPIO_NUM_12);
  // 右槽旋转 180° 后物理左右互换
  gpio_num_t logical_l = slot == BSP_SUBBOARD_SLOT_RIGHT ? key_r_io : key_l_io;
  gpio_num_t logical_r = slot == BSP_SUBBOARD_SLOT_RIGHT ? key_l_io : key_r_io;
  int ch_l = gpio_to_touch_ch(logical_l);
  int ch_r = gpio_to_touch_ch(logical_r);
  if (ch_l < 0 || ch_r < 0) {
    ESP_LOGW(TAG, "触摸通道不可用 (GPIO%d/GPIO%d)", logical_l, logical_r);
    return;
  }
  (void)gpio_reset_pin(logical_l);
  (void)gpio_reset_pin(logical_r);
  vTaskDelay(pdMS_TO_TICKS(20));

  touch_sensor_sample_config_t sample_cfg[1] = {
      TOUCH_SENSOR_V3_DEFAULT_SAMPLE_CONFIG(8, 1, 1),
  };
  touch_sensor_config_t sens_cfg =
      TOUCH_SENSOR_DEFAULT_BASIC_CONFIG(1, sample_cfg);
  if (touch_sensor_new_controller(&sens_cfg, &hw->touch_ctrl) != ESP_OK) {
    ESP_LOGW(TAG, "触摸控制器创建失败，降级仅屏幕触摸");
    return;
  }
  touch_channel_config_t chan_cfg = {.active_thresh = {500}};
  if (touch_sensor_new_channel(hw->touch_ctrl, ch_l, &chan_cfg,
                               &hw->touch_left) != ESP_OK ||
      touch_sensor_new_channel(hw->touch_ctrl, ch_r, &chan_cfg,
                               &hw->touch_right) != ESP_OK) {
    ESP_LOGW(TAG, "触摸通道创建失败 (CH%d/CH%d)", ch_l, ch_r);
    touch_stop(hw);
    return;
  }
  touch_sensor_filter_config_t filter_cfg = TOUCH_SENSOR_DEFAULT_FILTER_CONFIG();
  (void)touch_sensor_config_filter(hw->touch_ctrl, &filter_cfg);

  // 初始 3 次采样取得静止基线，再按相对阈值（约 2%，下限 60）配置防误触门限
  if (touch_sensor_enable(hw->touch_ctrl) != ESP_OK) {
    touch_stop(hw);
    return;
  }
  for (int i = 0; i < 3; i++) {
    (void)touch_sensor_trigger_oneshot_scanning(hw->touch_ctrl, 500);
  }
  uint32_t bm_l[1] = {0}, bm_r[1] = {0};
  (void)touch_channel_read_data(hw->touch_left, TOUCH_CHAN_DATA_TYPE_BENCHMARK,
                                bm_l);
  (void)touch_channel_read_data(hw->touch_right, TOUCH_CHAN_DATA_TYPE_BENCHMARK,
                                bm_r);
  (void)touch_sensor_disable(hw->touch_ctrl);

  uint32_t th_l = bm_l[0] / 50U;
  uint32_t th_r = bm_r[0] / 50U;
  if (th_l < 60U)
    th_l = 60U;
  if (th_r < 60U)
    th_r = 60U;
  touch_channel_config_t cfg_l = {.active_thresh = {th_l}};
  touch_channel_config_t cfg_r = {.active_thresh = {th_r}};
  (void)touch_sensor_reconfig_channel(hw->touch_left, &cfg_l);
  (void)touch_sensor_reconfig_channel(hw->touch_right, &cfg_r);

  hw->touch_left_id = ch_l;
  hw->touch_right_id = ch_r;
  touch_event_callbacks_t cbs = {
      .on_active = touch_on_active,
      .on_inactive = touch_on_inactive,
  };
  if (touch_sensor_register_callbacks(hw->touch_ctrl, &cbs, hw) != ESP_OK ||
      touch_sensor_enable(hw->touch_ctrl) != ESP_OK) {
    ESP_LOGW(TAG, "触摸控制器使能失败，降级仅屏幕触摸");
    touch_stop(hw);
    return;
  }
  hw->touch_enabled = true;
  if (touch_sensor_start_continuous_scanning(hw->touch_ctrl) != ESP_OK) {
    ESP_LOGW(TAG, "触摸连续扫描启动失败，降级仅屏幕触摸");
    touch_stop(hw);
    return;
  }
  hw->touch_running = true;
  ESP_LOGI(TAG, "电容触摸已就绪: L=CH%d(bm=%lu,th=%lu) R=CH%d(bm=%lu,th=%lu)",
           ch_l, (unsigned long)bm_l[0], (unsigned long)th_l, ch_r,
           (unsigned long)bm_r[0], (unsigned long)th_r);
}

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

static bool send_leds(hw_ctx_t *hw, const rg_rgb leds[RG_LED_HW_COUNT]) {
  if (!hw->rmt_chan || !hw->rmt_enc)
    return false;
  // 逻辑帧：[0..3]=顶部灯语，[4]=逻辑左键灯，[5]=逻辑右键灯；按槽位映射到物理 6 颗串联序号。
  uint8_t grb[RG_LED_HW_COUNT * 3U] = {0};
  const uint8_t *top_map = k_slot_led_map[hw->slot];
  for (size_t i = 0; i < RG_LED_COUNT; i++) {
    uint8_t dst = top_map[i];
    grb[dst * 3U + 0U] = leds[i].g;
    grb[dst * 3U + 1U] = leds[i].r;
    grb[dst * 3U + 2U] = leds[i].b;
  }
  const uint8_t *pad_map = k_slot_pad_led_map[hw->slot];
  for (size_t i = 0; i < 2; i++) {
    uint8_t dst = pad_map[i];
    grb[dst * 3U + 0U] = leds[RG_LED_COUNT + i].g;
    grb[dst * 3U + 1U] = leds[RG_LED_COUNT + i].r;
    grb[dst * 3U + 2U] = leds[RG_LED_COUNT + i].b;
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
  touch_stop(hw);
  if (hw->rmt_chan && hw->rmt_enc) {
    rg_rgb zeros[RG_LED_HW_COUNT] = {0};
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
  rg_rgb zeros[RG_LED_HW_COUNT] = {0};
  (void)send_leds(hw, zeros);
  touch_start(hw, slot);
  ESP_LOGI(TAG, "互动模块已挂载: slot=%s addr=0x%02X ws2812=GPIO%d ldr=GPIO%d(%s) touch=%s",
           slot == BSP_SUBBOARD_SLOT_LEFT ? "left" : "right", addr, ws_io,
           ldr_io, hw->adc ? "adc" : "fallback",
           hw->touch_running ? "on" : "off");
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

    rg_rgb frame[RG_LED_HW_COUNT] = {0};
    bool screen_on = rg_ui_screen_on();
    xSemaphoreTake(s_lock, portMAX_DELAY);
    rg_led_render(&s_led, now, screen_on, frame);
    rg_led_render_pads(&s_led, &s_pad_hint, now, screen_on,
                       &frame[RG_LED_COUNT], &frame[RG_LED_COUNT + 1]);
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

void rg_interact_set_pad_hint(const rg_pad_led_hint *hint) {
  if (!s_lock || !hint)
    return;
  if (xSemaphoreTake(s_lock, pdMS_TO_TICKS(5)) != pdTRUE)
    return;
  bool changed = memcmp(&s_pad_hint, hint, sizeof(s_pad_hint)) != 0;
  s_pad_hint = *hint;
  if (changed && s_task)
    xTaskNotifyGive(s_task);
  xSemaphoreGive(s_lock);
}

void rg_interact_read_pads(bool *left, bool *right) {
  if (left)
    *left = atomic_load_explicit(&s_pad_left, memory_order_relaxed);
  if (right)
    *right = atomic_load_explicit(&s_pad_right, memory_order_relaxed);
}
