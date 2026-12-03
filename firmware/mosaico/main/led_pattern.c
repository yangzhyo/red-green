#include "led_pattern.h"

#include <string.h>

// 四分之一周期正弦表：round(sin(k * pi / 128) * 128)，k = 0..64。
static const uint8_t k_quarter_sin[65] = {
    0,   3,   6,   9,   13,  16,  19,  22,  25,  28,  31,  34,  37,
    40,  43,  46,  49,  52,  55,  58,  60,  63,  66,  68,  71,  74,
    76,  79,  81,  83,  86,  88,  90,  92,  94,  96,  98,  100, 102,
    104, 106, 107, 109, 110, 112, 113, 115, 116, 117, 118, 119, 120,
    121, 122, 123, 124, 124, 125, 126, 126, 127, 127, 127, 128, 128,
};

static uint8_t wave_cos01(uint8_t phase) {
  uint8_t q = phase & 63U;
  uint16_t v;
  switch (phase >> 6) {
  case 0:
    v = (uint16_t)(128U - k_quarter_sin[64U - q]);
    break;
  case 1:
    v = (uint16_t)(128U + k_quarter_sin[q]);
    break;
  case 2:
    v = (uint16_t)(128U + k_quarter_sin[64U - q]);
    break;
  default:
    v = (uint16_t)(128U - k_quarter_sin[q]);
    break;
  }
  return v > 255U ? 255U : (uint8_t)v;
}

static uint8_t scale8(uint8_t v, uint8_t factor) {
  return (uint8_t)(((uint16_t)v * factor + 127U) / 255U);
}

static uint8_t lerp8(uint8_t a, uint8_t b, uint8_t weight_b) {
  uint16_t inv = (uint16_t)(255U - weight_b);
  return (uint8_t)(((uint16_t)a * inv + (uint16_t)b * weight_b + 127U) / 255U);
}

static rg_rgb base_color(rg_led_kind kind) {
  switch (kind) {
  case RG_LED_AWAITING:
    return (rg_rgb){255, 24, 68};
  case RG_LED_ABORTED:
    return (rg_rgb){255, 92, 16};
  case RG_LED_YOUR_TURN:
    return (rg_rgb){28, 156, 255};
  case RG_LED_COMPLETED:
    return (rg_rgb){24, 214, 132};
  case RG_LED_RUNNING:
    return (rg_rgb){255, 176, 16};
  case RG_LED_IDLE:
    return (rg_rgb){130, 145, 165};
  default:
    return (rg_rgb){0, 0, 0};
  }
}

rg_led_kind rg_led_parse_state(const char *name) {
  if (!name)
    return RG_LED_IDLE;
  if (!strcmp(name, "awaiting"))
    return RG_LED_AWAITING;
  if (!strcmp(name, "aborted"))
    return RG_LED_ABORTED;
  if (!strcmp(name, "your_turn"))
    return RG_LED_YOUR_TURN;
  if (!strcmp(name, "completed"))
    return RG_LED_COMPLETED;
  if (!strcmp(name, "running"))
    return RG_LED_RUNNING;
  return RG_LED_IDLE;
}

void rg_led_init(rg_led_state *s) {
  memset(s, 0, sizeof(*s));
  s->enabled = true;
  s->scale = RG_LED_SCALE_FALLBACK;
}

void rg_led_set_active(rg_led_state *s, bool active) {
  if (!active) {
    s->active = false;
    s->baseline_ready = false;
    s->global_state = RG_LED_NONE;
    s->session_count = 0;
    s->pulse_active = false;
    return;
  }
  if (!s->active) {
    s->active = true;
    s->pulse_active = false;
  }
}

void rg_led_set_enabled(rg_led_state *s, bool enabled) {
  s->enabled = enabled;
  // 关闭立即停脉冲熄灯；重新开启时静默恢复当前态势，不补发关闭期间的旧脉冲。
  s->pulse_active = false;
}

static bool find_session_state(const rg_led_state *s, const char *id,
                               rg_led_kind *out) {
  for (size_t i = 0; i < s->session_count; i++) {
    if (!strcmp(s->sessions[i].id, id)) {
      *out = s->sessions[i].state;
      return true;
    }
  }
  return false;
}

void rg_led_apply_snapshot(rg_led_state *s, const rg_led_session *items,
                           size_t count, uint64_t now) {
  if (count > RG_LED_MAX_SESSIONS)
    count = RG_LED_MAX_SESSIONS;

  rg_led_kind next_global = RG_LED_NONE;
  rg_led_kind best_pulse = RG_LED_NONE;
  bool can_pulse = s->active && s->enabled && s->baseline_ready;

  for (size_t i = 0; i < count; i++) {
    rg_led_kind st = items[i].state;
    if (st == RG_LED_NONE)
      st = RG_LED_IDLE;
    if (st > next_global)
      next_global = st;
    if (can_pulse) {
      rg_led_kind prev = RG_LED_NONE;
      bool existed = find_session_state(s, items[i].id, &prev);
      if ((existed && prev != st) || (!existed && st != RG_LED_IDLE)) {
        if (st > best_pulse)
          best_pulse = st;
      }
    }
  }

  s->session_count = count;
  for (size_t i = 0; i < count; i++) {
    size_t len = strnlen(items[i].id, RG_LED_ID_MAX - 1U);
    memcpy(s->sessions[i].id, items[i].id, len);
    s->sessions[i].id[len] = '\0';
    s->sessions[i].state =
        items[i].state == RG_LED_NONE ? RG_LED_IDLE : items[i].state;
  }
  s->global_state = next_global;
  s->baseline_ready = true;

  if (s->pulse_active &&
      (now < s->pulse_start_ms ||
       (now - s->pulse_start_ms) >= s->pulse_duration_ms)) {
    s->pulse_active = false;
  }

  if (best_pulse != RG_LED_NONE) {
    s->pulse_active = true;
    s->pulse_state = best_pulse;
    s->pulse_start_ms = now;
    s->pulse_duration_ms = best_pulse == RG_LED_IDLE ? 400U : 650U;
  }
}

void rg_led_update_light(rg_led_state *s, uint8_t light_level) {
  if (light_level > 100U)
    light_level = 100U;
  uint8_t target =
      (uint8_t)(RG_LED_SCALE_MIN +
                ((uint32_t)light_level * (RG_LED_SCALE_MAX - RG_LED_SCALE_MIN) +
                 50U) /
                    100U);
  if (!s->light_valid) {
    s->light_q8 = (int32_t)target * 256;
    s->scale = target;
    s->light_valid = true;
    return;
  }
  // 250 ms 周期下 alpha = 1/8，对应时间常数 tau 约 2 s；低亮区间 3..8 每步最多爬坡 ±1。
  s->light_q8 = (s->light_q8 * 7 + (int32_t)target * 256 + 4) / 8;
  int32_t filtered = (s->light_q8 + 128) / 256;
  if (s->scale < RG_LED_SCALE_MAX && filtered > (int32_t)s->scale) {
    s->scale++;
  } else if (s->scale > RG_LED_SCALE_MIN && filtered < (int32_t)s->scale) {
    s->scale--;
  }
}

void rg_led_reset_light(rg_led_state *s) {
  s->light_valid = false;
  s->light_q8 = 0;
  s->scale = RG_LED_SCALE_FALLBACK;
}

static uint8_t steady_level(rg_led_kind kind, uint64_t now, size_t idx) {
  switch (kind) {
  case RG_LED_AWAITING: {
    uint32_t p = (uint32_t)(now % 1500ULL);
    if (p < 120U || (p >= 210U && p < 330U) || (p >= 420U && p < 540U))
      return 255U;
    if (p < 630U)
      return 0U;
    return 64U; // 余 870 ms 保持 25% 底亮
  }
  case RG_LED_ABORTED: {
    uint32_t p = (uint32_t)(now % 1800ULL);
    if (p < 220U || (p >= 380U && p < 600U))
      return 255U;
    if (p < 380U)
      return 0U;
    return 51U; // 余 1200 ms 保持 20% 底亮
  }
  case RG_LED_YOUR_TURN: {
    uint8_t phase = (uint8_t)(((now % 2400ULL) * 256ULL) / 2400ULL);
    return (uint8_t)(64U + (((uint16_t)wave_cos01(phase) * 191U + 127U) / 255U));
  }
  case RG_LED_COMPLETED: {
    uint8_t phase = (uint8_t)(((now % 3600ULL) * 256ULL) / 3600ULL);
    return (uint8_t)(166U + (((uint16_t)wave_cos01(phase) * 89U + 127U) / 255U));
  }
  case RG_LED_RUNNING: {
    uint32_t shifted = (uint32_t)((now + (uint64_t)idx * 800ULL) % 3200ULL);
    uint8_t phase = (uint8_t)(((uint32_t)shifted * 256U) / 3200U);
    return (uint8_t)(89U + (((uint16_t)wave_cos01(phase) * 128U + 127U) / 255U));
  }
  case RG_LED_IDLE:
    return 102U; // 亮屏窗内极柔和微光（配合 3..8 全局缩放在暗光下仍可辨认）
  default:
    return 0U;
  }
}

static uint8_t pulse_weight(rg_led_kind pulse_kind, uint32_t dt, uint32_t dur,
                            size_t idx) {
  if (pulse_kind == RG_LED_IDLE) {
    // 400 ms 柔和收束：前 100 ms 升至 55%，后 300 ms 淡出
    if (dt < 100U)
      return (uint8_t)((dt * 140U) / 100U);
    uint32_t rem = dur - dt;
    return (uint8_t)((rem * 140U) / 300U);
  }
  // 非空闲 650 ms：前 150 ms 沿顶部 4 颗灯错峰扫亮，后 500 ms 余弦平滑混合回常驻态势
  if (dt < 150U) {
    uint32_t start = (uint32_t)idx * 30U;
    if (dt <= start)
      return 0U;
    uint32_t local = dt - start;
    if (local >= 60U)
      return 255U;
    return (uint8_t)((local * 255U) / 60U);
  }
  uint8_t phase = (uint8_t)(128U + (((dt - 150U) * 128U) / 500U));
  return wave_cos01(phase);
}

void rg_led_render(const rg_led_state *s, uint64_t now, bool screen_on,
                   rg_rgb out[RG_LED_COUNT]) {
  if (!s->active || !s->enabled || s->global_state == RG_LED_NONE ||
      !screen_on) {
    memset(out, 0, sizeof(rg_rgb) * RG_LED_COUNT);
    return;
  }

  uint8_t scale = s->scale;
  if (scale > RG_LED_SCALE_MAX)
    scale = RG_LED_SCALE_MAX;

  rg_rgb steady_base = base_color(s->global_state);
  bool has_pulse = s->pulse_active && now >= s->pulse_start_ms &&
                   (now - s->pulse_start_ms) < s->pulse_duration_ms;
  uint32_t pulse_dt = has_pulse ? (uint32_t)(now - s->pulse_start_ms) : 0U;
  rg_rgb pulse_base = has_pulse ? base_color(s->pulse_state) : (rg_rgb){0, 0, 0};

  for (size_t i = 0; i < RG_LED_COUNT; i++) {
    uint8_t lvl = steady_level(s->global_state, now, i);
    rg_rgb c = {
        scale8(steady_base.r, lvl),
        scale8(steady_base.g, lvl),
        scale8(steady_base.b, lvl),
    };
    if (has_pulse) {
      uint8_t w = pulse_weight(s->pulse_state, pulse_dt, s->pulse_duration_ms, i);
      c.r = lerp8(c.r, pulse_base.r, w);
      c.g = lerp8(c.g, pulse_base.g, w);
      c.b = lerp8(c.b, pulse_base.b, w);
    }
    out[i].r = scale8(c.r, scale);
    out[i].g = scale8(c.g, scale);
    out[i].b = scale8(c.b, scale);
  }
}

static rg_rgb render_one_pad(rg_rgb base, uint8_t scale, uint8_t progress,
                             bool flash, uint64_t now) {
  uint8_t lvl = 150U;
  if (flash) {
    // 280 ms 内短促双闪确认
    lvl = ((now / 70ULL) % 2ULL) == 0ULL ? 255U : 40U;
    uint8_t boost = (uint8_t)(scale + 4U);
    if (boost > 14U)
      boost = 14U;
    scale = boost;
  } else if (progress > 0U) {
    // 按住 0..450 ms 期间平滑增亮，给足按压进度反馈
    lvl = (uint8_t)(150U + (((uint16_t)progress * 105U) / 255U));
    uint8_t extra = (uint8_t)(((uint16_t)progress * 4U) / 255U);
    uint8_t boost = (uint8_t)(scale + extra);
    if (boost > 12U)
      boost = 12U;
    scale = boost;
  }
  return (rg_rgb){
      scale8(scale8(base.r, lvl), scale),
      scale8(scale8(base.g, lvl), scale),
      scale8(scale8(base.b, lvl), scale),
  };
}

void rg_led_render_pads(const rg_led_state *s, const rg_pad_led_hint *hint,
                        uint64_t now, bool screen_on, rg_rgb *left_out,
                        rg_rgb *right_out) {
  rg_rgb zero = {0, 0, 0};
  if (left_out)
    *left_out = zero;
  if (right_out)
    *right_out = zero;
  if (!s || !hint || !s->active || !s->enabled || !screen_on || !hint->visible)
    return;
  if (hint->kind != RG_CONFIRM_BINARY && hint->kind != RG_CONFIRM_CHOICE)
    return;

  uint8_t scale = s->scale;
  if (scale > RG_LED_SCALE_MAX)
    scale = RG_LED_SCALE_MAX;

  rg_rgb left_base = hint->kind == RG_CONFIRM_BINARY
                         ? (rg_rgb){255, 64, 32}   // 橙红：拒绝
                         : (rg_rgb){28, 156, 255}; // 天蓝：切换选项
  rg_rgb right_base = (rg_rgb){24, 214, 132};      // 翡翠绿：允许/确认

  if (left_out)
    *left_out = render_one_pad(left_base, scale, hint->left_progress,
                               hint->left_flash, now);
  if (right_out)
    *right_out = render_one_pad(right_base, scale, hint->right_progress,
                                hint->right_flash, now);
}
