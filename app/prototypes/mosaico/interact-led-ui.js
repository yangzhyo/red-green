(function () {
  var L = globalThis.INTERACT_LED;
  var $ = function (id) { return document.getElementById(id); };
  var SKIN_LABEL = { robot: "灯灯", crab: "钳钳", cat: "灰灰" };
  var EXTRA_NAMES = ["mosaico-fw", "api-gw", "nomad-ui", "infra", "blog"];

  var nowMs = 0;
  var lastPerf = performance.now();
  var paused = false;
  var slot = "left";
  var heroIdx = 0;
  var heroClock = 0;
  var waveHistory = [];
  var nextId = 6;

  var sessions = [
    { id: "s1", name: "red-green", state: "running" },
    { id: "s2", name: "portal",    state: "running" },
    { id: "s3", name: "工具箱",    state: "idle" },
    { id: "s4", name: "docs",      state: "idle" },
    { id: "s5", name: "notes",     state: "idle" },
  ].map(attachSkin);

  var eng = L.createEngine(0);
  L.applySnapshot(eng, sessions, 0); // 首帧静默同步，不发脉冲

  function attachSkin(s) {
    var skin = globalThis.SKINS ? SKINS.pick(s.name) : "robot";
    return { id: s.id, name: s.name, state: s.state, skin: skin };
  }

  function logEvent(msg) {
    $("event-log").textContent = msg;
  }

  function commitSnapshot(reason) {
    var pulseState = L.applySnapshot(eng, sessions, nowMs);
    L.updateIdleScreen(eng, nowMs, false);
    if (heroIdx >= sessions.length) heroIdx = 0;
    renderPetControls();
    renderMiniScreen();
    if (pulseState) {
      logEvent(reason + " → 触发「" + L.STATES[pulseState].label + "」瞬时脉冲，再落回「" + L.STATES[eng.globalState].label + "」");
    } else {
      logEvent(reason + " → 未触发脉冲，当前全局态势：「" + (sessions.length ? L.STATES[eng.globalState].label : "无会话") + "」");
    }
  }

  function renderPetControls() {
    var host = $("pet-list");
    host.innerHTML = "";
    sessions.forEach(function (s, idx) {
      var row = document.createElement("div");
      row.className = "pet-row";
      var top = document.createElement("div");
      top.className = "pet-row-top";
      top.innerHTML = "<strong>" + s.name + " <span class='pet-meta'>(" + (SKIN_LABEL[s.skin] || s.skin) + ")</span></strong>";
      var del = document.createElement("button");
      del.type = "button";
      del.className = "mini-btn";
      del.textContent = "退出";
      del.onclick = function () {
        sessions.splice(idx, 1);
        commitSnapshot("会话 " + s.name + " 退出");
      };
      top.appendChild(del);
      row.appendChild(top);

      var btns = document.createElement("div");
      btns.className = "state-btns";
      L.ORDER.forEach(function (key) {
        var st = L.STATES[key];
        var b = document.createElement("button");
        b.type = "button";
        b.textContent = st.label;
        b.style.setProperty("--st-col", st.hex);
        if (s.state === key) b.className = "on";
        b.onclick = function () {
          if (s.state === key) return;
          var oldLabel = L.STATES[s.state].label;
          s.state = key;
          heroIdx = idx;
          heroClock = nowMs;
          commitSnapshot(s.name + "：" + oldLabel + " → " + st.label);
        };
        btns.appendChild(b);
      });
      row.appendChild(btns);
      host.appendChild(row);
    });
  }

  function renderMiniScreen() {
    $("mini-count").textContent = sessions.length + " 个会话";
    var waitEl = $("mini-wait");
    var offEl = $("mini-off");
    if (!eng.active) {
      waitEl.textContent = "等待电脑连接";
      waitEl.hidden = false;
      offEl.hidden = true;
      return;
    }
    if (!eng.screenOn) {
      waitEl.hidden = true;
      offEl.hidden = false;
      return;
    }
    offEl.hidden = true;
    if (sessions.length === 0) {
      waitEl.textContent = "暂无会话";
      waitEl.hidden = false;
      return;
    }
    waitEl.hidden = true;
    var hero = sessions[heroIdx % sessions.length];
    var hst = L.STATES[hero.state];
    $("mini-bubble").textContent = hero.state === "running" ? "Thinking…" : hst.sym;
    $("mini-hero-name").textContent = hero.name;
    $("mini-hero-state").textContent = hst.label;
    $("mini-hero-state").style.color = hst.hex;

    if (globalThis.SPRITES) {
      var sp = SPRITES.spec(hero.skin, hero.state);
      var fIdx = sp.interval ? Math.floor(nowMs / sp.interval) % sp.frames.length : 0;
      SPRITES.draw($("pet-canvas"), sp.frames[fIdx], 8);
    }

    var rows = $("mini-rows");
    rows.innerHTML = "";
    sessions.slice(0, 5).forEach(function (s, i) {
      var st = L.STATES[s.state];
      var tile = document.createElement("div");
      tile.className = "mini-tile";
      tile.style.background = st.tile;
      tile.style.color = s.state === "running" ? "#111" : "#fff";
      tile.style.opacity = i === heroIdx % sessions.length ? "1" : "0.78";
      tile.innerHTML = "<span>" + s.name + "</span><span>" + st.label + "</span>";
      rows.appendChild(tile);
    });
  }

  function renderLeds(frame) {
    var dots = document.querySelectorAll(".led-dot");
    var scaleNorm = Math.pow(eng.scale / 48, 0.55); // 视觉伽马校正，便于屏幕看清暗光差异
    var sumR = 0, sumG = 0, sumB = 0, maxE = 0;

    dots.forEach(function (el) {
      var idx = Number(el.dataset.led);
      var px = slot === "none" ? { raw: [0, 0, 0], energy: 0 } : frame.leds[idx];
      var r = Math.round(px.raw[0] * (0.28 + 0.72 * scaleNorm));
      var g = Math.round(px.raw[1] * (0.28 + 0.72 * scaleNorm));
      var b = Math.round(px.raw[2] * (0.28 + 0.72 * scaleNorm));
      var active = px.raw[0] + px.raw[1] + px.raw[2] > 0;
      sumR += r; sumG += g; sumB += b;
      if (px.energy > maxE) maxE = px.energy;

      if (!active) {
        el.style.background = "rgb(22, 24, 30)";
        el.style.boxShadow = "none";
      } else {
        var glow = Math.round(10 + 22 * px.energy * scaleNorm);
        el.style.background = "rgb(" + r + "," + g + "," + b + ")";
        el.style.boxShadow = "0 0 " + glow + "px rgba(" + r + "," + g + "," + b + ",0.92), 0 0 " + (glow * 2) + "px rgba(" + r + "," + g + "," + b + ",0.45)";
      }
    });

    var halo = $("ambient-halo");
    if (slot === "none" || maxE <= 0.01) {
      halo.style.opacity = "0";
    } else {
      halo.style.setProperty("--halo-x", slot === "left" ? "33%" : "67%");
      halo.style.setProperty("--halo-rgb", "rgba(" + Math.round(sumR / 6) + "," + Math.round(sumG / 6) + "," + Math.round(sumB / 6) + ",0.42)");
      halo.style.opacity = String(Math.min(1, 0.25 + 0.75 * maxE * scaleNorm));
    }
  }

  function renderTelemetry(frame) {
    var gLabel = !eng.active ? "未接管（熄灭）" : !eng.ledEnabled ? "灯语已关（熄灭）" : sessions.length === 0 ? "无会话（熄灭）" : L.STATES[eng.globalState].label;
    $("t-global").textContent = gLabel;
    $("t-global").style.color = eng.active && eng.ledEnabled && sessions.length ? L.STATES[eng.globalState].hex : "#7b8494";
    $("t-pulse").textContent = eng.pulse ? L.STATES[eng.pulse.state].label + " · " + frame.pulseLeft + " ms" : "无";

    var leftSec = Math.max(0, Math.ceil((eng.idleDeadline - nowMs) / 1000));
    $("t-screen").textContent = !eng.screenOn ? "已熄屏（LED 同步灭）" : eng.idleBusy ? "亮屏 · 有活动" : "亮屏 · " + leftSec + "s 后熄屏";
    $("t-scale").textContent = (slot === "none" ? "未插模块" : eng.scale + "/255 · ~" + frame.currentMa + " mA" + (eng.adcFailed ? " (降级)" : ""));
    $("mod-ldr-val").textContent = eng.adcFailed ? "ERR" : Math.round(eng.ldrFiltered) + "%";

    // 绘制实时波形（取第 0 颗灯的 RGB + 能量）
    var c = $("wave-canvas");
    var ctx = c.getContext("2d");
    var p0 = slot === "none" ? { raw: [0, 0, 0], energy: 0 } : frame.leds[0];
    waveHistory.push({ rgb: p0.raw, e: p0.energy * (eng.scale / 48) });
    if (waveHistory.length > 160) waveHistory.shift();

    ctx.clearRect(0, 0, c.width, c.height);
    ctx.strokeStyle = "#1d222c";
    ctx.beginPath();
    ctx.moveTo(0, c.height - 10); ctx.lineTo(c.width, c.height - 10);
    ctx.stroke();

    var step = c.width / 160;
    for (var i = 1; i < waveHistory.length; i++) {
      var prev = waveHistory[i - 1], cur = waveHistory[i];
      var y1 = c.height - 10 - prev.e * (c.height - 20);
      var y2 = c.height - 10 - cur.e * (c.height - 20);
      ctx.strokeStyle = cur.e > 0.01 ? "rgb(" + cur.rgb[0] + "," + cur.rgb[1] + "," + cur.rgb[2] + ")" : "#394150";
      ctx.lineWidth = 2.5;
      ctx.beginPath();
      ctx.moveTo((i - 1) * step, y1);
      ctx.lineTo(i * step, y2);
      ctx.stroke();
    }
  }

  function applyPreset(name) {
    if (name === "empty") {
      sessions = [];
      commitSnapshot("场景：清空全部会话");
      return;
    }
    if (sessions.length < 3) {
      sessions = [
        { id: "s1", name: "red-green", state: "running" },
        { id: "s2", name: "portal",    state: "running" },
        { id: "s3", name: "工具箱",    state: "idle" },
      ].map(attachSkin);
    }
    if (name === "running") sessions.forEach(function (s) { s.state = "running"; });
    if (name === "awaiting") { sessions[0].state = "awaiting"; sessions[1].state = "running"; }
    if (name === "low-pulse") {
      sessions[0].state = "awaiting";
      L.applySnapshot(eng, sessions, nowMs);
      eng.pulse = null;
      sessions[1].state = "completed";
      commitSnapshot("测试：宠物 A 仍在待确认，宠物 B 刚变为已完成");
      return;
    }
    if (name === "aborted") { sessions[0].state = "aborted"; sessions[1].state = "running"; }
    if (name === "your_turn") { sessions[0].state = "your_turn"; sessions[1].state = "idle"; }
    if (name === "completed") sessions.forEach(function (s, i) { s.state = i < 2 ? "completed" : "idle"; });
    if (name === "all-idle") sessions.forEach(function (s) { s.state = "idle"; });
    commitSnapshot("切换场景：" + name);
  }

  // 事件绑定
  document.querySelectorAll("[data-slot]").forEach(function (btn) {
    btn.onclick = function () {
      slot = btn.dataset.slot;
      document.querySelectorAll("[data-slot]").forEach(function (b) { b.classList.toggle("active", b === btn); });
      $("assembly").className = "assembly slot-" + slot;
      logEvent(slot === "none" ? "模块已拔出：释放 RMT/ADC，主屏照常运行" : "模块已接入：" + (slot === "left" ? "左槽 H2 (0x50)" : "右槽 H1 (0x51，旋转 180°)"));
    };
  });
  $("auth-on").onclick = function () {
    $("auth-on").classList.add("active"); $("auth-off").classList.remove("active");
    L.setActive(eng, true, nowMs);
    L.applySnapshot(eng, sessions, nowMs); // 接管首帧静默同步
    logEvent("设备重新接管：首帧静默同步当前态势，不补发旧脉冲");
  };
  $("auth-off").onclick = function () {
    $("auth-off").classList.add("active"); $("auth-on").classList.remove("active");
    L.setActive(eng, false, nowMs);
    logEvent("取消授权 / 断连：≤ 50 ms 内立即熄灭 6 颗 LED 并显示等待电脑连接");
  };
  $("led-on").onclick = function () {
    $("led-on").classList.add("active"); $("led-off").classList.remove("active");
    L.setLedEnabled(eng, true);
    logEvent("Mac 菜单栏开启灯语：静默恢复当前态势，不补发关闭期间的旧脉冲");
  };
  $("led-off").onclick = function () {
    $("led-off").classList.add("active"); $("led-on").classList.remove("active");
    L.setLedEnabled(eng, false);
    logEvent("Mac 菜单栏关闭灯语：≤ 50 ms 内立即熄灭 LED，屏幕与叫声不受影响");
  };
  $("toggle-pause").onclick = function () {
    paused = !paused;
    $("toggle-pause").textContent = paused ? "继续动画" : "暂停动画";
  };
  document.querySelectorAll("[data-preset]").forEach(function (btn) {
    btn.onclick = function () { applyPreset(btn.dataset.preset); };
  });
  $("add-session").onclick = function () {
    if (sessions.length >= 6) return;
    var name = EXTRA_NAMES[(nextId - 6) % EXTRA_NAMES.length];
    sessions.push(attachSkin({ id: "s" + nextId++, name: name, state: "running" }));
    commitSnapshot("新会话接入：" + name + "（运行中）");
  };
  $("ldr-slider").oninput = function (e) {
    eng.ldrLevel = Number(e.target.value);
    $("ldr-label").textContent = eng.ldrLevel + "%";
    $("desk").style.setProperty("--room-l", (8 + eng.ldrLevel * 0.24).toFixed(1) + "%");
  };
  $("adc-fail").onchange = function (e) {
    eng.adcFailed = e.target.checked;
    logEvent(eng.adcFailed ? "模拟 ADC 异常：安全降级为固定亮度 24/255，灯语继续" : "ADC 恢复正常：恢复 GL5506 平滑调光");
  };
  $("fast-idle").onclick = function () {
    sessions.forEach(function (s) { s.state = "idle"; });
    L.applySnapshot(eng, sessions, nowMs);
    L.updateIdleScreen(eng, nowMs, false);
    eng.idleDeadline = nowMs + 2000;
    logEvent("已快进至全空闲第 28 秒，2 秒后屏幕与 LED 将同步熄灭");
  };
  function wake() {
    L.updateIdleScreen(eng, nowMs, true);
    logEvent("触摸亮屏：延长亮屏与微光窗 30 秒（不触发状态脉冲）");
  }
  $("touch-wake").onclick = wake;
  $("coreboard").onclick = wake;
  $("noop-dup").onclick = function () { commitSnapshot("收到重复快照"); };
  $("noop-usage").onclick = function () { commitSnapshot("收到仅用量更新快照"); };
  $("noop-hero").onclick = function () {
    if (sessions.length) heroIdx = (heroIdx + 1) % sessions.length;
    heroClock = nowMs;
    renderMiniScreen();
    logEvent("主角每 6 秒轮播切换：仅更新屏幕主角，不触发 LED 脉冲");
  };
  $("noop-rebind").onclick = function () {
    L.setActive(eng, false, nowMs);
    L.setActive(eng, true, nowMs);
    commitSnapshot("重连绑定首帧同步");
  };

  function loop(perf) {
    var dt = Math.min(100, perf - lastPerf);
    lastPerf = perf;
    if (!paused) {
      nowMs += dt;
      if (sessions.length > 1 && nowMs - heroClock >= 6000) {
        heroIdx = (heroIdx + 1) % sessions.length;
        heroClock = nowMs;
      }
      L.tickLdr(eng, nowMs);
      L.updateIdleScreen(eng, nowMs, false);
    }
    var frame = L.render(eng, nowMs);
    renderLeds(frame);
    renderMiniScreen();
    renderTelemetry(frame);
    requestAnimationFrame(loop);
  }

  $("desk").style.setProperty("--room-l", (8 + eng.ldrLevel * 0.24).toFixed(1) + "%");
  renderPetControls();
  requestAnimationFrame(loop);
})();
