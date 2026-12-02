// 与 Issue #52 设计方案 1:1 对齐的纯灯语状态机 + GL5506 调光 + 30s 全空闲熄屏模型。
globalThis.INTERACT_LED = (function () {
  var LED_COUNT = 6;
  var SCALE_MIN = 8;
  var SCALE_MAX = 48;
  var SCALE_FALLBACK = 24;
  var IDLE_TIMEOUT_MS = 30000;

  var STATES = {
    awaiting:  { key: "awaiting",  label: "待确认",   prio: 0, rgb: [255, 24, 68],   hex: "#ff335c", tile: "#bf2942", sym: "❗" },
    aborted:   { key: "aborted",   label: "异常中止", prio: 1, rgb: [255, 92, 16],   hex: "#ff6e26", tile: "#a63c27", sym: "💥" },
    your_turn: { key: "your_turn", label: "轮到你",   prio: 2, rgb: [28, 156, 255],  hex: "#3aa6ff", tile: "#086eb5", sym: "👋" },
    completed: { key: "completed", label: "已完成",   prio: 3, rgb: [24, 214, 132],  hex: "#28d68a", tile: "#087e56", sym: "✨" },
    running:   { key: "running",   label: "运行中",   prio: 4, rgb: [255, 176, 16],  hex: "#e7b42b", tile: "#e7b42b", sym: "…" },
    idle:      { key: "idle",      label: "空闲",     prio: 5, rgb: [130, 145, 165], hex: "#9aa5b4", tile: "#41474e", sym: "💤" },
  };
  var ORDER = ["awaiting", "aborted", "your_turn", "completed", "running", "idle"];

  function createEngine(now) {
    return {
      active: true,
      ledEnabled: true,
      hasBaseline: false,
      prevMap: {},
      sessionCount: 0,
      globalState: "idle",
      pulse: null, // { state, startedAt, duration }
      // GL5506 平滑调光状态
      ldrLevel: 55,
      ldrFiltered: 55,
      scale: 30,
      adcFailed: false,
      lastLdrTick: now,
      // 全空闲 30s 熄屏状态（对齐 firmware/mosaico/main/idle_screen.c）
      idleBusy: true,
      idleDeadline: now + IDLE_TIMEOUT_MS,
      screenOn: true,
    };
  }

  function setActive(eng, active, now) {
    eng.active = !!active;
    if (!eng.active) {
      eng.hasBaseline = false;
      eng.prevMap = {};
      eng.pulse = null;
    } else {
      eng.idleDeadline = now + IDLE_TIMEOUT_MS;
    }
  }

  function setLedEnabled(eng, enabled) {
    eng.ledEnabled = !!enabled;
    if (!eng.ledEnabled) eng.pulse = null;
  }

  function applySnapshot(eng, sessions, now) {
    var count = sessions.length;
    eng.sessionCount = count;
    var best = null;
    var changedBest = null;
    var nextMap = {};

    for (var i = 0; i < count; i++) {
      var s = sessions[i];
      var st = STATES[s.state] || STATES.idle;
      nextMap[s.id] = st.key;
      if (!best || st.prio < best.prio) best = st;

      if (eng.active && eng.hasBaseline) {
        var prev = eng.prevMap[s.id];
        var changed = prev ? prev !== st.key : st.key !== "idle";
        if (changed && (!changedBest || st.prio < changedBest.prio)) {
          changedBest = st;
        }
      }
    }

    eng.globalState = best ? best.key : "idle";
    eng.prevMap = nextMap;
    if (eng.active) {
      eng.hasBaseline = true;
      if (changedBest && eng.ledEnabled) {
        eng.pulse = {
          state: changedBest.key,
          startedAt: now,
          duration: changedBest.key === "idle" ? 400 : 650,
        };
      } else if (count === 0) {
        eng.pulse = null;
      }
    }
    return eng.ledEnabled && changedBest ? changedBest.key : null;
  }

  function updateIdleScreen(eng, now, touched) {
    var busy = eng.active && eng.sessionCount > 0 && eng.globalState !== "idle";
    if (touched || (eng.idleBusy && !busy)) {
      eng.idleDeadline = now + IDLE_TIMEOUT_MS;
    }
    eng.idleBusy = busy;
    eng.screenOn = busy || now < eng.idleDeadline;
    return eng.screenOn;
  }

  function tickLdr(eng, now) {
    if (now - eng.lastLdrTick < 250) return;
    eng.lastLdrTick = now;
    if (eng.adcFailed) {
      eng.scale = SCALE_FALLBACK;
      return;
    }
    // 慢速 IIR（τ ≈ 2s，dt = 0.25s -> α ≈ 0.12）
    eng.ldrFiltered += (eng.ldrLevel - eng.ldrFiltered) * 0.12;
    var target = Math.round(SCALE_MIN + (eng.ldrFiltered / 100) * (SCALE_MAX - SCALE_MIN));
    if (Math.abs(target - eng.scale) >= 2) {
      eng.scale += target > eng.scale ? 1 : -1;
    }
  }

  function steadyLevel(stateKey, idx, now) {
    if (stateKey === "awaiting") {
      var t = now % 1500;
      for (var k = 0; k < 3; k++) {
        var a = k * 210;
        if (t >= a && t < a + 120) return 1.0;
        if (t >= a + 120 && t < a + 210) return 0.08;
      }
      return 0.25;
    }
    if (stateKey === "aborted") {
      var t2 = now % 1800;
      if (t2 < 220) return 1.0;
      if (t2 < 380) return 0.08;
      if (t2 < 600) return 0.92;
      return 0.2;
    }
    if (stateKey === "your_turn") {
      var s = 0.5 - 0.5 * Math.cos((2 * Math.PI * (now % 2400)) / 2400);
      return 0.25 + 0.75 * s;
    }
    if (stateKey === "completed") {
      var s2 = 0.5 - 0.5 * Math.cos((2 * Math.PI * (now % 3600)) / 3600);
      return 0.65 + 0.35 * s2;
    }
    if (stateKey === "running") {
      var phase = ((now % 3200) / 3200) * 2 * Math.PI - (idx * Math.PI) / 3;
      return 0.6 + 0.25 * Math.sin(phase);
    }
    return 0.2; // idle 亮屏微光
  }

  function render(eng, now) {
    var out = [];
    if (!eng.active || !eng.ledEnabled || eng.sessionCount === 0 || !eng.screenOn) {
      for (var z = 0; z < LED_COUNT; z++) out.push({ raw: [0, 0, 0], scaled: [0, 0, 0], energy: 0 });
      return { leds: out, currentMa: 4, pulseLeft: 0 };
    }

    var base = STATES[eng.globalState] || STATES.idle;
    var pulse = eng.pulse;
    var pulseLeft = 0;
    if (pulse) {
      var elapsed = now - pulse.startedAt;
      if (elapsed >= pulse.duration) {
        eng.pulse = null;
        pulse = null;
      } else {
        pulseLeft = pulse.duration - elapsed;
      }
    }

    var scaleFactor = eng.scale / 255;
    var ma = 4; // EEPROM + 传感器静态底流约 4 mA
    for (var i = 0; i < LED_COUNT; i++) {
      var lv = steadyLevel(eng.globalState, i, now);
      var r = base.rgb[0] * lv;
      var g = base.rgb[1] * lv;
      var b = base.rgb[2] * lv;

      if (pulse) {
        var pSt = STATES[pulse.state] || STATES.idle;
        var pe = now - pulse.startedAt;
        var mix = 0;
        var pGain = 1.0;
        if (pulse.state === "idle") {
          mix = 1 - pe / pulse.duration;
          pGain = 0.45 * mix + 0.2;
        } else if (pe < 150) {
          // 前 150 ms 依次扫亮
          var delay = i * 18;
          var local = Math.max(0, Math.min(1, (pe - delay) / 70));
          mix = local;
          pGain = 0.35 + 0.65 * local;
        } else {
          var tail = (pe - 150) / (pulse.duration - 150);
          mix = Math.pow(1 - tail, 1.5);
          pGain = 1.0;
        }
        r = r * (1 - mix) + pSt.rgb[0] * pGain * mix;
        g = g * (1 - mix) + pSt.rgb[1] * pGain * mix;
        b = b * (1 - mix) + pSt.rgb[2] * pGain * mix;
      }

      var sr = Math.round(r * scaleFactor);
      var sg = Math.round(g * scaleFactor);
      var sb = Math.round(b * scaleFactor);
      ma += ((sr + sg + sb) / 255) * 19;
      out.push({
        raw: [Math.round(r), Math.round(g), Math.round(b)],
        scaled: [sr, sg, sb],
        energy: Math.max(r, g, b) / 255,
      });
    }
    return { leds: out, currentMa: Math.round(ma), pulseLeft: Math.round(pulseLeft) };
  }

  return {
    STATES: STATES,
    ORDER: ORDER,
    createEngine: createEngine,
    setActive: setActive,
    setLedEnabled: setLedEnabled,
    applySnapshot: applySnapshot,
    updateIdleScreen: updateIdleScreen,
    tickLdr: tickLdr,
    render: render,
  };
})();
