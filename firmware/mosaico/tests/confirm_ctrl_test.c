#include "confirm_ctrl.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>

static rg_confirm_entry make_item(const char *sid, const char *cid,
                                  rg_confirm_kind kind, uint8_t opts,
                                  bool can_focus) {
  rg_confirm_entry e = {0};
  snprintf(e.session_id, sizeof(e.session_id), "%s", sid);
  snprintf(e.confirm_id, sizeof(e.confirm_id), "%s", cid);
  e.kind = kind;
  e.option_count = opts;
  e.can_focus = can_focus;
  return e;
}

static void test_auto_open_dismiss_and_reopen_on_new_id(void) {
  rg_confirm_ctrl c;
  rg_confirm_init(&c);
  assert(!rg_confirm_is_visible(&c));

  rg_confirm_entry a = make_item("s1", "c1", RG_CONFIRM_BINARY, 0, true);
  rg_confirm_apply(&c, &a, 1, 100);
  assert(rg_confirm_is_visible(&c));
  assert(!strcmp(rg_confirm_current(&c)->confirm_id, "c1"));

  // 用户手动切回总览：重复同快照不再自动弹出
  rg_confirm_dismiss(&c);
  assert(!rg_confirm_is_visible(&c));
  rg_confirm_apply(&c, &a, 1, 200);
  assert(!rg_confirm_is_visible(&c));

  // 新待确认 ID 到来：自动切入卡片，且直接跳到新到来的 c2 而非已收起的旧卡 c1
  rg_confirm_entry two[2] = {
      a,
      make_item("s2", "c2", RG_CONFIRM_FOCUS, 0, true),
  };
  rg_confirm_apply(&c, two, 2, 300);
  assert(rg_confirm_is_visible(&c));
  assert(c.count == 2);
  assert(!strcmp(rg_confirm_current(&c)->confirm_id, "c2"));

  // 全部离开待确认：自动退出
  rg_confirm_apply(&c, NULL, 0, 400);
  assert(!rg_confirm_is_visible(&c));
  assert(rg_confirm_current(&c) == NULL);
}

static void test_hold_to_confirm_anti_accidental_touch(void) {
  rg_confirm_ctrl c;
  rg_confirm_init(&c);
  rg_confirm_entry a = make_item("s1", "c1", RG_CONFIRM_BINARY, 0, true);
  rg_confirm_apply(&c, &a, 1, 1000);

  rg_pad_led_hint h;
  // 轻碰 200 ms 就松手：绝不触发
  assert(rg_confirm_tick_pads(&c, false, true, 1000, &h) == RG_PAD_NONE);
  assert(h.right_progress == 0);
  assert(rg_confirm_tick_pads(&c, false, true, 1200, &h) == RG_PAD_NONE);
  assert(h.right_progress > 0 && h.right_progress < 255);
  assert(rg_confirm_tick_pads(&c, false, false, 1250, &h) == RG_PAD_NONE);
  assert(h.right_progress == 0);

  // 持续按住 450 ms：精确触发一次并锁住直到松手
  assert(rg_confirm_tick_pads(&c, false, true, 2000, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, false, true, 2449, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, false, true, 2450, &h) == RG_PAD_RIGHT);
  assert(h.right_flash);
  assert(rg_confirm_tick_pads(&c, false, true, 2600, &h) == RG_PAD_NONE);

  // 提交中屏蔽所有触摸，直到新快照清除旧 confirm_id
  rg_confirm_begin_submit(&c, 2U, 2450);
  assert(rg_confirm_is_submitting(&c, 2500));
  assert(rg_confirm_tick_pads(&c, false, false, 2700, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, true, false, 3000, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, true, false, 3600, &h) == RG_PAD_NONE);
}

static void test_both_pads_focus_and_focus_only_blocks_single_pad(void) {
  rg_confirm_ctrl c;
  rg_confirm_init(&c);
  rg_confirm_entry f = make_item("s1", "c-focus", RG_CONFIRM_FOCUS, 0, true);
  rg_confirm_apply(&c, &f, 1, 100);

  rg_pad_led_hint h;
  // 仅聚焦卡片：单侧触摸不生效
  assert(rg_confirm_tick_pads(&c, true, false, 100, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, true, false, 700, &h) == RG_PAD_NONE);
  assert(h.left_progress == 0);

  // 双键同按住 450 ms：触发聚焦终端
  assert(rg_confirm_tick_pads(&c, false, false, 800, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, true, true, 1000, &h) == RG_PAD_NONE);
  assert(rg_confirm_tick_pads(&c, true, true, 1450, &h) == RG_PAD_BOTH);
  assert(h.left_flash && h.right_flash);
}

int main(void) {
  test_auto_open_dismiss_and_reopen_on_new_id();
  test_hold_to_confirm_anti_accidental_touch();
  test_both_pads_focus_and_focus_only_blocks_single_pad();
  puts("confirm_ctrl_test: ok");
  return 0;
}
