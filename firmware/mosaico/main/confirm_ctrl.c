#include "confirm_ctrl.h"
#include <string.h>

static void copy_str(char *dst, size_t cap, const char *src) {
  if (!cap)
    return;
  if (!src) {
    dst[0] = '\0';
    return;
  }
  size_t n = strnlen(src, cap - 1U);
  memcpy(dst, src, n);
  dst[n] = '\0';
}

static int find_by_confirm(const rg_confirm_entry *items, size_t count,
                           const char *confirm_id) {
  if (!confirm_id || !confirm_id[0])
    return -1;
  for (size_t i = 0; i < count; i++) {
    if (!strcmp(items[i].confirm_id, confirm_id))
      return (int)i;
  }
  return -1;
}

static int find_by_session(const rg_confirm_entry *items, size_t count,
                           const char *session_id) {
  if (!session_id || !session_id[0])
    return -1;
  for (size_t i = 0; i < count; i++) {
    if (!strcmp(items[i].session_id, session_id))
      return (int)i;
  }
  return -1;
}

void rg_confirm_init(rg_confirm_ctrl *c) { memset(c, 0, sizeof(*c)); }

void rg_confirm_reset(rg_confirm_ctrl *c) { memset(c, 0, sizeof(*c)); }

void rg_confirm_apply(rg_confirm_ctrl *c, const rg_confirm_entry *items,
                      size_t count, uint64_t now) {
  (void)now;
  if (count > RG_CONFIRM_MAX_ITEMS)
    count = RG_CONFIRM_MAX_ITEMS;

  char prev_confirm[RG_CONFIRM_ID_MAX] = {0};
  char prev_session[RG_CONFIRM_SESSION_MAX] = {0};
  if (c->count > 0 && c->index < c->count) {
    copy_str(prev_confirm, sizeof(prev_confirm),
             c->items[c->index].confirm_id);
    copy_str(prev_session, sizeof(prev_session),
             c->items[c->index].session_id);
  }

  // 检查是否出现了之前队列里没有的新 confirm_id（用于自动弹出待确认卡片）
  bool has_new_confirm = false;
  size_t first_new_index = 0;
  for (size_t i = 0; i < count; i++) {
    if (find_by_confirm(c->items, c->count, items[i].confirm_id) < 0) {
      has_new_confirm = true;
      first_new_index = i;
      break;
    }
  }
  bool was_visible = c->card_visible;

  c->count = count;
  for (size_t i = 0; i < count; i++) {
    c->items[i] = items[i];
  }

  if (count == 0) {
    c->index = 0;
    c->selected_option = 0;
    c->card_visible = false;
    c->dismissed_id[0] = '\0';
    c->submitting = false;
    c->submitting_id[0] = '\0';
    c->hold_mode = 0;
    c->hold_latched = false;
    return;
  }

  // 尽量保持当前正在阅读的卡片；否则优先切到新出现的待确认卡片
  int match = find_by_confirm(c->items, c->count, prev_confirm);
  if (match < 0) {
    match = find_by_session(c->items, c->count, prev_session);
  }
  if (match >= 0) {
    c->index = (size_t)match;
  } else {
    c->index = 0;
    c->selected_option = 0;
  }
  if (c->items[c->index].option_count == 0 ||
      c->selected_option >= c->items[c->index].option_count) {
    c->selected_option = 0;
  }

  // 如果正在提交的 confirm_id 已消失，立即解除提交锁
  if (c->submitting &&
      find_by_confirm(c->items, c->count, c->submitting_id) < 0) {
    c->submitting = false;
    c->submitting_id[0] = '\0';
  }

  // 新待确认到来自动切入卡片；若此前已收起旧卡，直接跳到新卡展示
  if (has_new_confirm) {
    if (!was_visible) {
      c->index = first_new_index;
      c->selected_option = 0;
    }
    c->card_visible = true;
    c->dismissed_id[0] = '\0';
  } else if (!c->card_visible) {
    if (!c->dismissed_id[0] ||
        find_by_confirm(c->items, c->count, c->dismissed_id) < 0) {
      c->card_visible = true;
      c->dismissed_id[0] = '\0';
    }
  }
}

const rg_confirm_entry *rg_confirm_current(const rg_confirm_ctrl *c) {
  if (!c || c->count == 0 || c->index >= c->count)
    return NULL;
  return &c->items[c->index];
}

bool rg_confirm_is_visible(const rg_confirm_ctrl *c) {
  return c && c->count > 0 && c->card_visible;
}

bool rg_confirm_is_submitting(const rg_confirm_ctrl *c, uint64_t now) {
  if (!c || !c->submitting)
    return false;
  if (now >= c->submitting_since &&
      (now - c->submitting_since) >= RG_CONFIRM_SUBMIT_TIMEOUT_MS)
    return false;
  const rg_confirm_entry *cur = rg_confirm_current(c);
  return cur && !strcmp(cur->confirm_id, c->submitting_id);
}

void rg_confirm_open(rg_confirm_ctrl *c) {
  if (c && c->count > 0) {
    c->card_visible = true;
    c->dismissed_id[0] = '\0';
  }
}

void rg_confirm_dismiss(rg_confirm_ctrl *c) {
  if (!c)
    return;
  c->card_visible = false;
  c->hold_mode = 0;
  c->hold_latched = false;
  const rg_confirm_entry *cur = rg_confirm_current(c);
  if (cur)
    copy_str(c->dismissed_id, sizeof(c->dismissed_id), cur->confirm_id);
}

void rg_confirm_prev(rg_confirm_ctrl *c) {
  if (!c || c->count <= 1)
    return;
  c->index = (c->index + c->count - 1U) % c->count;
  c->selected_option = 0;
  c->hold_mode = 0;
}

void rg_confirm_next(rg_confirm_ctrl *c) {
  if (!c || c->count <= 1)
    return;
  c->index = (c->index + 1U) % c->count;
  c->selected_option = 0;
  c->hold_mode = 0;
}

void rg_confirm_select_option(rg_confirm_ctrl *c, uint8_t idx) {
  const rg_confirm_entry *cur = rg_confirm_current(c);
  if (!cur || idx >= cur->option_count)
    return;
  c->selected_option = idx;
}

void rg_confirm_next_option(rg_confirm_ctrl *c) {
  const rg_confirm_entry *cur = rg_confirm_current(c);
  if (!cur || cur->option_count == 0)
    return;
  c->selected_option = (uint8_t)((c->selected_option + 1U) % cur->option_count);
}

void rg_confirm_begin_submit(rg_confirm_ctrl *c, uint8_t flash_mask,
                             uint64_t now) {
  const rg_confirm_entry *cur = rg_confirm_current(c);
  if (!cur)
    return;
  c->submitting = true;
  copy_str(c->submitting_id, sizeof(c->submitting_id), cur->confirm_id);
  c->submitting_since = now;
  c->hold_mode = 0;
  if (flash_mask) {
    c->flash_mask = flash_mask;
    c->flash_until = now + RG_CONFIRM_FLASH_MS;
  }
}

rg_pad_action rg_confirm_tick_pads(rg_confirm_ctrl *c, bool left_pressed,
                                   bool right_pressed, uint64_t now,
                                   rg_pad_led_hint *hint) {
  if (hint)
    memset(hint, 0, sizeof(*hint));
  if (!c)
    return RG_PAD_NONE;

  if (c->submitting && now >= c->submitting_since &&
      (now - c->submitting_since) >= RG_CONFIRM_SUBMIT_TIMEOUT_MS) {
    c->submitting = false;
    c->submitting_id[0] = '\0';
  }
  if (c->flash_mask && now >= c->flash_until) {
    c->flash_mask = 0;
  }

  const rg_confirm_entry *cur = rg_confirm_current(c);
  bool visible = rg_confirm_is_visible(c) && cur != NULL;
  bool submitting = visible && rg_confirm_is_submitting(c, now);

  if (hint) {
    hint->visible = visible;
    hint->kind = visible ? cur->kind : RG_CONFIRM_NONE;
    hint->submitting = submitting;
    hint->left_flash = visible && (c->flash_mask & 1U) != 0U;
    hint->right_flash = visible && (c->flash_mask & 2U) != 0U;
  }

  // 松手解除触发锁
  if (!left_pressed && !right_pressed) {
    c->hold_mode = 0;
    c->hold_latched = false;
    return RG_PAD_NONE;
  }

  // 非待确认卡片视图或提交中：彻底屏蔽电容触摸区，防止误触
  if (!visible || submitting || c->hold_latched) {
    c->hold_mode = 0;
    return RG_PAD_NONE;
  }

  bool allow_single =
      cur->kind == RG_CONFIRM_BINARY || cur->kind == RG_CONFIRM_CHOICE;
  bool allow_both = cur->can_focus;
  uint8_t desired = 0;
  if (left_pressed && right_pressed) {
    desired = allow_both ? 3U : 0U;
  } else if (left_pressed) {
    desired = allow_single ? 1U : 0U;
  } else if (right_pressed) {
    desired = allow_single ? 2U : 0U;
  }

  if (desired == 0U) {
    c->hold_mode = 0;
    return RG_PAD_NONE;
  }

  if (c->hold_mode == 0U) {
    c->hold_mode = desired;
    c->hold_start = now;
  } else if (c->hold_mode != desired) {
    // 刚按下单侧（≤160 ms）随即补按另一侧时，平滑转为双键按住聚焦终端
    if (desired == 3U && (c->hold_mode == 1U || c->hold_mode == 2U) &&
        now >= c->hold_start &&
        (now - c->hold_start) <= RG_CONFIRM_BOTH_GRACE_MS) {
      c->hold_mode = 3U;
    } else {
      c->hold_mode = desired;
      c->hold_start = now;
    }
  }

  uint64_t elapsed = now >= c->hold_start ? (now - c->hold_start) : 0ULL;
  uint8_t progress =
      elapsed >= RG_CONFIRM_HOLD_MS
          ? 255U
          : (uint8_t)((elapsed * 255ULL) / RG_CONFIRM_HOLD_MS);

  if (hint) {
    if (c->hold_mode == 1U || c->hold_mode == 3U)
      hint->left_progress = progress;
    if (c->hold_mode == 2U || c->hold_mode == 3U)
      hint->right_progress = progress;
  }

  if (elapsed >= RG_CONFIRM_HOLD_MS) {
    rg_pad_action fired = c->hold_mode == 1U   ? RG_PAD_LEFT
                          : c->hold_mode == 2U ? RG_PAD_RIGHT
                                               : RG_PAD_BOTH;
    c->hold_latched = true;
    c->hold_mode = 0;
    if (fired == RG_PAD_LEFT) {
      c->flash_mask = 1U;
      c->flash_until = now + RG_CONFIRM_FLASH_MS;
    } else if (fired == RG_PAD_RIGHT) {
      c->flash_mask = 2U;
      c->flash_until = now + RG_CONFIRM_FLASH_MS;
    } else if (fired == RG_PAD_BOTH) {
      c->flash_mask = 3U;
      c->flash_until = now + RG_CONFIRM_FLASH_MS;
    }
    if (hint) {
      hint->left_flash = (c->flash_mask & 1U) != 0U;
      hint->right_flash = (c->flash_mask & 2U) != 0U;
    }
    return fired;
  }
  return RG_PAD_NONE;
}
