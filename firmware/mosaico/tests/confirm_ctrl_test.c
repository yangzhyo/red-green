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

static void test_navigation_options_and_submit_lock(void) {
  rg_confirm_ctrl c;
  rg_confirm_init(&c);
  rg_confirm_entry two[2] = {
      make_item("s1", "c1", RG_CONFIRM_CHOICE, 3, true),
      make_item("s2", "c2", RG_CONFIRM_BINARY, 0, true),
  };
  rg_confirm_apply(&c, two, 2, 1000);
  assert(c.selected_option == 0);
  rg_confirm_next_option(&c);
  assert(c.selected_option == 1);
  rg_confirm_select_option(&c, 2);
  assert(c.selected_option == 2);

  // 切卡后选项索引归零
  rg_confirm_next(&c);
  assert(!strcmp(rg_confirm_current(&c)->confirm_id, "c2"));
  assert(c.selected_option == 0);

  // 提交锁在超时前锁定当前卡，超时或新快照清除后解锁
  rg_confirm_begin_submit(&c, 2000);
  assert(rg_confirm_is_submitting(&c, 2500));
  assert(!rg_confirm_is_submitting(&c, 2000 + RG_CONFIRM_SUBMIT_TIMEOUT_MS));

  rg_confirm_begin_submit(&c, 7000);
  assert(rg_confirm_is_submitting(&c, 7100));
  rg_confirm_apply(&c, &two[0], 1, 7200);
  assert(!rg_confirm_is_submitting(&c, 7300));
}

int main(void) {
  test_auto_open_dismiss_and_reopen_on_new_id();
  test_navigation_options_and_submit_lock();
  puts("confirm_ctrl_test: ok");
  return 0;
}
