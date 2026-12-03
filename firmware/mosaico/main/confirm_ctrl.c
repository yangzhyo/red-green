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
  const rg_confirm_entry *cur = rg_confirm_current(c);
  if (cur)
    copy_str(c->dismissed_id, sizeof(c->dismissed_id), cur->confirm_id);
}

void rg_confirm_prev(rg_confirm_ctrl *c) {
  if (!c || c->count <= 1)
    return;
  c->index = (c->index + c->count - 1U) % c->count;
  c->selected_option = 0;
}

void rg_confirm_next(rg_confirm_ctrl *c) {
  if (!c || c->count <= 1)
    return;
  c->index = (c->index + 1U) % c->count;
  c->selected_option = 0;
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

void rg_confirm_begin_submit(rg_confirm_ctrl *c, uint64_t now) {
  const rg_confirm_entry *cur = rg_confirm_current(c);
  if (!cur)
    return;
  c->submitting = true;
  copy_str(c->submitting_id, sizeof(c->submitting_id), cur->confirm_id);
  c->submitting_since = now;
}
