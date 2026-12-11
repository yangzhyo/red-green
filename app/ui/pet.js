// 哑渲染器：只负责把 manager 发来的宠物模型画出来，点击时请求聚焦终端。
const { invoke } = window.__TAURI__.core;
const { listen, emit } = window.__TAURI__.event;

const sid = new URLSearchParams(location.search).get("sid");

const BUBBLE = {
  idle: "💤",
  awaiting: "🚩❗",
  your_turn: "👋💬",
  completed: "✨",
  aborted: "💥",
};

// Claude Code 风格的 spinner verbs：运行中随机换着显示
const VERBS = [
  "Thinking", "Pondering", "Sauteing", "Simmering", "Brewing",
  "Percolating", "Marinating", "Reticulating", "Noodling", "Herding",
  "Wrangling", "Conjuring", "Scheming", "Crunching", "Hatching",
  "Incubating", "Whirring", "Tinkering", "Mulling", "Churning",
  "Distilling", "Kneading", "Sculpting", "Vibing",
];

let model = null;
let verbTimer = null;
let spriteTimer = null;
let skin = null;

function pickVerb() {
  return VERBS[Math.floor(Math.random() * VERBS.length)] + "…";
}

// 只在状态或皮肤变化时重画，避免 1.5s 轮询不断重置动画帧相位
function renderSprite(state) {
  const spec = window.SPRITES.spec(skin, state);
  const cv = document.getElementById("sprite");
  clearInterval(spriteTimer);
  spriteTimer = null;
  const SCALE = window.SPRITES.SCALE;
  let i = 0;
  window.SPRITES.draw(cv, spec.frames[0], SCALE);
  if (spec.frames.length > 1) {
    spriteTimer = setInterval(() => {
      i = (i + 1) % spec.frames.length;
      window.SPRITES.draw(cv, spec.frames[i], SCALE);
    }, spec.interval || 400);
  }
}

function render(m) {
  const prev = model?.state;
  model = m;
  document.body.dataset.state = m.state;

  if (m.skin !== skin || m.state !== prev) {
    skin = m.skin;
    document.body.dataset.skin = skin;
    renderSprite(m.state);
  }

  const bubble = document.getElementById("bubble");
  if (m.state === "running") {
    bubble.classList.add("verb");
    if (prev !== "running") {
      bubble.textContent = pickVerb();
      clearInterval(verbTimer);
      verbTimer = setInterval(() => {
        bubble.textContent = pickVerb();
      }, 15000);
    }
  } else {
    bubble.classList.remove("verb");
    clearInterval(verbTimer);
    verbTimer = null;
    bubble.textContent = BUBBLE[m.state] ?? "";
  }

  const tag = document.getElementById("tag");
  const project = m.project || "?";
  tag.textContent = project;
  const SOURCE_NAME = {
    codex: "Codex CLI",
    antigravity: "Antigravity CLI",
    claude: "Claude Code",
  };
  // 名字截断后窗口内唯一能看全名的地方是这里：全名与近况合并进 tooltip
  const source =
    m.source === "antigravity"
      ? m.client === "app" || String(m.session_id ?? "").startsWith("antigravity-app-")
        ? "Antigravity App"
        : "Antigravity CLI"
      : (SOURCE_NAME[m.source] ?? "Claude Code");
  tag.title = `${source} · ${project}${m.detail ? ` — ${m.detail}` : ""}`;
}

listen("pet-update", (e) => {
  // Tauri 的 plain listen 是 Any-target：收得到发给所有窗口的事件，必须自筛
  if (e.payload.session_id !== sid) return;
  render(e.payload);
}).then(() => {
  // 首帧握手：窗口刚创建时 manager 的 emitTo 可能先于监听器就绪，
  // 就绪后自报家门请 manager 补发模型——不自取原始文件，已阅/皮肤的裁决只在 manager
  emit("pet-ready", sid);
});

// 整只宠物既可点也可拖（手势在 drag.js）：原地松手即点击聚焦终端
installDrag(() => {
  if (model?.tty) invoke("focus_terminal", { tty: model.tty });
});
