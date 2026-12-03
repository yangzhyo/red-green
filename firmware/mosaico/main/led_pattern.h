#pragma once

#include "confirm_ctrl.h"
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// 顶部 4 颗（LED0..3）表达全局态势；按键区 2 颗（左 LED5 / 右 LED4）在待确认卡片时指示左右按键语义。
#define RG_LED_COUNT 4U
#define RG_LED_HW_COUNT 6U
#define RG_LED_MAX_SESSIONS 32U
#define RG_LED_ID_MAX 33U

#define RG_LED_SCALE_MIN 3U
#define RG_LED_SCALE_MAX 8U
#define RG_LED_SCALE_FALLBACK 5U

// 枚举值按全局紧急度升序排列，便于直接比较优先级。
typedef enum {
  RG_LED_NONE = 0,
  RG_LED_IDLE = 1,
  RG_LED_RUNNING = 2,
  RG_LED_COMPLETED = 3,
  RG_LED_YOUR_TURN = 4,
  RG_LED_ABORTED = 5,
  RG_LED_AWAITING = 6,
} rg_led_kind;

typedef struct {
  uint8_t r;
  uint8_t g;
  uint8_t b;
} rg_rgb;

typedef struct {
  char id[RG_LED_ID_MAX];
  rg_led_kind state;
} rg_led_session;

typedef struct {
  bool active;
  bool enabled;
  bool baseline_ready;
  rg_led_kind global_state;
  size_t session_count;
  rg_led_session sessions[RG_LED_MAX_SESSIONS];
  bool pulse_active;
  rg_led_kind pulse_state;
  uint64_t pulse_start_ms;
  uint32_t pulse_duration_ms;
  uint8_t scale;
  int32_t light_q8;
  bool light_valid;
} rg_led_state;

rg_led_kind rg_led_parse_state(const char *name);
void rg_led_init(rg_led_state *s);
void rg_led_set_active(rg_led_state *s, bool active);
void rg_led_set_enabled(rg_led_state *s, bool enabled);
void rg_led_apply_snapshot(rg_led_state *s, const rg_led_session *items,
                           size_t count, uint64_t now);
void rg_led_update_light(rg_led_state *s, uint8_t light_level);
void rg_led_reset_light(rg_led_state *s);
void rg_led_render(const rg_led_state *s, uint64_t now, bool screen_on,
                   rg_rgb out[RG_LED_COUNT]);
void rg_led_render_pads(const rg_led_state *s, const rg_pad_led_hint *hint,
                        uint64_t now, bool screen_on, rg_rgb *left_out,
                        rg_rgb *right_out);
