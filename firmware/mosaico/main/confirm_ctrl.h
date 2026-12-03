#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define RG_CONFIRM_MAX_ITEMS 32U
#define RG_CONFIRM_ID_MAX 65U
#define RG_CONFIRM_SESSION_MAX 33U
#define RG_CONFIRM_SUBMIT_TIMEOUT_MS 4000U

typedef enum {
  RG_CONFIRM_NONE = 0,
  RG_CONFIRM_FOCUS = 1,
  RG_CONFIRM_BINARY = 2,
  RG_CONFIRM_CHOICE = 3,
} rg_confirm_kind;

typedef struct {
  char session_id[RG_CONFIRM_SESSION_MAX];
  char confirm_id[RG_CONFIRM_ID_MAX];
  rg_confirm_kind kind;
  uint8_t option_count;
  bool can_focus;
} rg_confirm_entry;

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
void rg_confirm_begin_submit(rg_confirm_ctrl *c, uint64_t now);
