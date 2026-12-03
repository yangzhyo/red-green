#include "led_pattern.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

static bool all_off(const rg_rgb leds[RG_LED_COUNT]) {
  for (size_t i = 0; i < RG_LED_COUNT; i++) {
    if (leds[i].r || leds[i].g || leds[i].b)
      return false;
  }
  return true;
}

static bool any_lit(const rg_rgb leds[RG_LED_COUNT]) { return !all_off(leds); }

static rg_led_session make_sess(const char *id, rg_led_kind st) {
  rg_led_session s;
  memset(&s, 0, sizeof(s));
  snprintf(s.id, sizeof(s.id), "%s", id);
  s.state = st;
  return s;
}

static void test_priority_and_first_sync_silence(void) {
  rg_led_state s;
  rg_led_init(&s);
  rg_rgb out[RG_LED_COUNT];

  // 初始未授权：强制全灭
  rg_led_render(&s, 1000, true, out);
  assert(all_off(out));

  // BIND -> 首份 SNAPSHOT（此时尚未 GRANT，active=false）
  rg_led_session snap1[2] = {
      make_sess("p1", RG_LED_RUNNING),
      make_sess("p2", RG_LED_YOUR_TURN),
  };
  rg_led_apply_snapshot(&s, snap1, 2, 1000);
  assert(s.global_state == RG_LED_YOUR_TURN);
  assert(!s.pulse_active);
  rg_led_render(&s, 1050, true, out);
  assert(all_off(out)); // 未授权仍熄灭

  // GRANT 到来：静默亮起当前全局态势（your_turn 天蓝），不发脉冲
  rg_led_set_active(&s, true);
  assert(!s.pulse_active);
  rg_led_render(&s, 1200, true, out); // 正弦波峰
  assert(out[0].b > out[0].r && out[0].b > out[0].g);

  // 重复快照（如仅用量/名字变化或轮播）：不触发脉冲
  rg_led_apply_snapshot(&s, snap1, 2, 2000);
  assert(!s.pulse_active);

  // 优先级校验：awaiting > aborted > your_turn > completed > running > idle
  rg_led_session all6[6] = {
      make_sess("s1", RG_LED_IDLE),      make_sess("s2", RG_LED_RUNNING),
      make_sess("s3", RG_LED_COMPLETED), make_sess("s4", RG_LED_YOUR_TURN),
      make_sess("s5", RG_LED_ABORTED),   make_sess("s6", RG_LED_AWAITING),
  };
  rg_led_apply_snapshot(&s, all6, 6, 3000);
  assert(s.global_state == RG_LED_AWAITING);
  assert(s.pulse_active && s.pulse_state == RG_LED_AWAITING);
}

static void test_low_priority_change_pulse_and_exit(void) {
  rg_led_state s;
  rg_led_init(&s);
  rg_rgb out[RG_LED_COUNT];

  rg_led_session snap1[2] = {
      make_sess("a", RG_LED_AWAITING),
      make_sess("b", RG_LED_RUNNING),
  };
  rg_led_apply_snapshot(&s, snap1, 2, 1000);
  rg_led_set_active(&s, true);
  assert(!s.pulse_active);

  // 宠物 A 仍为 awaiting，宠物 B 变为 completed：
  // 全局态势仍为 awaiting，但必须先打出 650ms 的翡翠绿脉冲
  rg_led_session snap2[2] = {
      make_sess("a", RG_LED_AWAITING),
      make_sess("b", RG_LED_COMPLETED),
  };
  rg_led_apply_snapshot(&s, snap2, 2, 5000);
  assert(s.global_state == RG_LED_AWAITING);
  assert(s.pulse_active);
  assert(s.pulse_state == RG_LED_COMPLETED);
  assert(s.pulse_duration_ms == 650U);

  // t=5150ms 脉冲峰值：绿通道主导（翡翠绿 RGB(24,214,132)）
  rg_led_render(&s, 5150, true, out);
  assert(out[0].g > out[0].r && out[RG_LED_COUNT - 1].g > out[RG_LED_COUNT - 1].r);

  // t=5650ms 脉冲结束，落回 awaiting（玫红 RGB(255,24,68)，红通道主导）
  // 5650 % 1500 = 1150 -> 处于 25% 底亮段
  rg_led_render(&s, 5650, true, out);
  assert(out[0].r > out[0].g && out[0].r > out[0].b);

  // 会话退出且其余状态不变：平滑切态势，不发脉冲
  rg_led_session snap3[1] = {make_sess("b", RG_LED_COMPLETED)};
  rg_led_apply_snapshot(&s, snap3, 1, 7000);
  assert(s.global_state == RG_LED_COMPLETED);
  assert(!s.pulse_active);

  // 转为 idle 触发 400ms 柔和脉冲
  rg_led_session snap4[1] = {make_sess("b", RG_LED_IDLE)};
  rg_led_apply_snapshot(&s, snap4, 1, 8000);
  assert(s.global_state == RG_LED_IDLE);
  assert(s.pulse_active && s.pulse_state == RG_LED_IDLE);
  assert(s.pulse_duration_ms == 400U);
}

static void test_idle_screen_off_and_switch(void) {
  rg_led_state s;
  rg_led_init(&s);
  rg_rgb out[RG_LED_COUNT];

  rg_led_session snap_idle[1] = {make_sess("p1", RG_LED_IDLE)};
  rg_led_apply_snapshot(&s, snap_idle, 1, 1000);
  rg_led_set_active(&s, true);

  // 亮屏窗内：空闲微光点亮
  rg_led_render(&s, 2000, true, out);
  assert(any_lit(out));
  // 30s 全空闲熄屏后（screen_on=false）：完全熄灭
  rg_led_render(&s, 32000, false, out);
  assert(all_off(out));

  // Mac 托盘关闭灯语开关：立即熄灭并停脉冲
  rg_led_session snap_run[1] = {make_sess("p1", RG_LED_RUNNING)};
  rg_led_apply_snapshot(&s, snap_run, 1, 33000);
  assert(s.pulse_active);
  rg_led_set_enabled(&s, false);
  assert(!s.pulse_active);
  rg_led_render(&s, 33050, true, out);
  assert(all_off(out));

  // 关闭期间发生状态变化：静默更新基线，不记录旧脉冲
  rg_led_session snap_wait[1] = {make_sess("p1", RG_LED_AWAITING)};
  rg_led_apply_snapshot(&s, snap_wait, 1, 34000);
  assert(s.global_state == RG_LED_AWAITING);
  assert(!s.pulse_active);

  // 重新开启开关：静默恢复当前 awaiting 态势，不补发旧脉冲
  rg_led_set_enabled(&s, true);
  assert(!s.pulse_active);
  rg_led_render(&s, 34500, true, out); // 34500 % 1500 = 0 -> 三连闪首峰
  assert(out[0].r > 0 && out[0].r > out[0].g);

  // 重开后发生的新变化恢复正常脉冲
  rg_led_session snap_done[1] = {make_sess("p1", RG_LED_COMPLETED)};
  rg_led_apply_snapshot(&s, snap_done, 1, 36000);
  assert(s.pulse_active && s.pulse_state == RG_LED_COMPLETED);

  // 取消授权或空会话均熄灭
  rg_led_set_active(&s, false);
  rg_led_render(&s, 36050, true, out);
  assert(all_off(out));

  rg_led_set_active(&s, true);
  rg_led_apply_snapshot(&s, NULL, 0, 37000);
  rg_led_render(&s, 37050, true, out);
  assert(all_off(out));
}

static void test_light_dimming_and_32_cap(void) {
  rg_led_state s;
  rg_led_init(&s);
  assert(s.scale == RG_LED_SCALE_FALLBACK);

  // 首次读到最暗 0 -> 立刻对齐下限 3
  rg_led_update_light(&s, 0);
  assert(s.scale == RG_LED_SCALE_MIN);

  // 突增到最亮 100 -> 每次最多爬坡 +1，最终精确到达上限 8 且不越界
  uint8_t prev = s.scale;
  for (int i = 0; i < 120; i++) {
    rg_led_update_light(&s, 100);
    assert(s.scale >= prev && s.scale <= prev + 1);
    assert(s.scale <= RG_LED_SCALE_MAX);
    prev = s.scale;
  }
  assert(s.scale == RG_LED_SCALE_MAX);

  // 回落到最暗 0 -> 每次最多降 1，最终精确到达下限 3
  for (int i = 0; i < 120; i++) {
    rg_led_update_light(&s, 0);
    assert(s.scale <= prev && prev - s.scale <= 1);
    assert(s.scale >= RG_LED_SCALE_MIN);
    prev = s.scale;
  }
  assert(s.scale == RG_LED_SCALE_MIN);

  // 异常降级回退默认值 5
  rg_led_reset_light(&s);
  assert(s.scale == RG_LED_SCALE_FALLBACK);

  // 超过 32 会话被安全截断
  rg_led_session many[40];
  for (size_t i = 0; i < 40; i++) {
    char id[16];
    snprintf(id, sizeof(id), "s%02zu", i);
    many[i] = make_sess(id, i == 31 ? RG_LED_ABORTED : RG_LED_IDLE);
  }
  rg_led_apply_snapshot(&s, many, 40, 1000);
  assert(s.session_count == RG_LED_MAX_SESSIONS);
  assert(s.global_state == RG_LED_ABORTED);
}

static void test_pad_leds_follow_confirm_kind_and_progress(void) {
  rg_led_state s;
  rg_led_init(&s);
  rg_led_set_active(&s, true);

  rg_pad_led_hint h = {.kind = RG_CONFIRM_FOCUS, .visible = true};
  rg_rgb l, r;
  // 仅聚焦卡片不点亮左右键灯
  rg_led_render_pads(&s, &h, 1000, true, &l, &r);
  assert(l.r == 0 && l.g == 0 && l.b == 0);
  assert(r.r == 0 && r.g == 0 && r.b == 0);

  // 二元确认：左橙红、右翡翠绿；按住进度增大时亮度提升
  h.kind = RG_CONFIRM_BINARY;
  rg_led_render_pads(&s, &h, 1000, true, &l, &r);
  assert(l.r > l.g && r.g > r.r);
  rg_rgb r_idle = r;
  h.right_progress = 255;
  rg_led_render_pads(&s, &h, 1000, true, &l, &r);
  assert(r.g > r_idle.g);

  // 熄屏或灯语开关关闭时熄灭
  rg_led_render_pads(&s, &h, 1000, false, &l, &r);
  assert(l.r == 0 && r.g == 0);
  rg_led_set_enabled(&s, false);
  rg_led_render_pads(&s, &h, 1000, true, &l, &r);
  assert(l.r == 0 && r.g == 0);
}

int main(void) {
  assert(rg_led_parse_state("awaiting") == RG_LED_AWAITING);
  assert(rg_led_parse_state("aborted") == RG_LED_ABORTED);
  assert(rg_led_parse_state("your_turn") == RG_LED_YOUR_TURN);
  assert(rg_led_parse_state("completed") == RG_LED_COMPLETED);
  assert(rg_led_parse_state("running") == RG_LED_RUNNING);
  assert(rg_led_parse_state("idle") == RG_LED_IDLE);
  assert(rg_led_parse_state("unknown") == RG_LED_IDLE);

  test_priority_and_first_sync_silence();
  test_low_priority_change_pulse_and_exit();
  test_idle_screen_off_and_switch();
  test_light_dimming_and_32_cap();
  test_pad_leds_follow_confirm_kind_and_progress();
  puts("led_pattern_test: ok");
  return 0;
}
