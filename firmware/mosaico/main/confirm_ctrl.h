#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define RG_CONFIRM_MAX_ITEMS 32U
#define RG_CONFIRM_ID_MAX 65U
#define RG_CONFIRM_SESSION_MAX 33U
#define RG_CONFIRM_HOLD_MS 450U
#define RG_CONFIRM_BOTH_GRACE_MS 160U
#define RG_CONFIRM_FLASH_MS 280U
#define RG_CONFIRM_SUBMIT_TIMEOUT_MS 4000U

typedef enum {
  RG_CONFIRM_NONE = 0,
  RG_CONFIRM_FOCUS = 1,
  RG_CONFIRM_BINARY = 2,
  RG_CONFIRM_CHOICE = 3,
} rg_confirm_kind;

typedef enum {
  RG_PAD_NONE = 0,
  RG_PAD_LEFT = 1,
  RG_PAD_RIGHT = 2,
  RG_PAD_BOTH = 3,
} rg_pad_action;

typedef struct {
  char session_id[RG_CONFIRM_SESSION_MAX];
  char confirm_id[RG_CONFIRM_ID_MAX];
  rg_confirm_kind kind;
  uint8_t option_count;
  bool can_focus;
} rg_confirm_entry;

typedef struct {
  rg_confirm_kind kind;
  bool visible;
  bool submitting;
  uint8_t left_progress;
  uint8_t right_progress;
  bool left_flash;
  bool right_flash;
} rg_pad_led_hint;

typedef struct {
  rg_confirm_entry items[RG_CONFIRM_MAX_ITEMS];
  size_t count;
  size_t index;
  uint8_t selected_option;
  bool card_visible;
  char dismissed_id[RG_CONFIRM_ID_MAX];
  bool submitting;
  char submitting_id[RG_CONFIRM_ID_MAX];
  uint64_t submitting_since;
  // 方案 A：左右对称电容触摸按住防误碰状态
  uint8_t hold_mode; // 0=idle, 1=left, 2=right, 3=both
  uint64_t hold_start;
  bool hold_latched;
  uint8_t flash_mask; // bit0=left, bit1=right
  uint64_t flash_until;
} rg_confirm_ctrl;

void rg_confirm_init(rg_confirm_ctrl *c);
void rg_confirm_reset(rg_confirm_ctrl *c);
void rg_confirm_apply(rg_confirm_ctrl *c, const rg_confirm_entry *items,
                      size_t count, uint64_t now);
const rg_confirm_entry *rg_confirm_current(const rg_confirm_ctrl *c);
bool rg_confirm_is_visible(const rg_confirm_ctrl *c);
bool rg_confirm_is_submitting(const rg_confirm_ctrl *c, uint64_t now);
void rg_confirm_open(rg_confirm_ctrl *c);
void rg_confirm_dismiss(rg_confirm_ctrl *c);
void rg_confirm_prev(rg_confirm_ctrl *c);
void rg_confirm_next(rg_confirm_ctrl *c);
void rg_confirm_select_option(rg_confirm_ctrl *c, uint8_t idx);
void rg_confirm_next_option(rg_confirm_ctrl *c);
void rg_confirm_begin_submit(rg_confirm_ctrl *c, uint8_t flash_mask,
                             uint64_t now);
rg_pad_action rg_confirm_tick_pads(rg_confirm_ctrl *c, bool left_pressed,
                                   bool right_pressed, uint64_t now,
                                   rg_pad_led_hint *hint);
