import fs from "node:fs";
import test from "node:test";
import vm from "node:vm";
import assert from "node:assert/strict";

const EXPECTED_SOURCE = { codex: "Codex CLI", claude: "Claude Code", antigravity: "Antigravity CLI" };
for (const source of ["codex", "claude", "antigravity"]) {
  test(`${source} 首见静默、前台已阅与退出清理`, async () => {
    const handlers = new Map();
    const calls = [];
    let sessions = [];
    let front = null;
    const context = vm.createContext({
      console, setTimeout, Date, Set, Map, Promise,
      window: { __TAURI__: {
        core: { invoke: async (name, args) => {
          calls.push([name, args]);
          if (name === "get_sessions") return sessions;
          if (name === "frontmost_tty") return front;
          if (name === "get_usage") return null;
        } },
        event: {
          listen: (name, fn) => { handlers.set(name, fn); return Promise.resolve(() => {}); },
          emitTo: () => {},
        },
      } },
    });
    for (const file of ["skins", "calls", "usage-model", "manager"]) {
      vm.runInContext(fs.readFileSync(new URL(`../ui/${file}.js`, import.meta.url), "utf8"), context);
    }
    const settle = async () => {
      for (let i = 0; i < 20; i++) await new Promise((resolve) => setImmediate(resolve));
    };
    const update = async (state, since) => {
      sessions = [{session_id: "test", source, state, since, project: "delta", tty: "/dev/test"}];
      await handlers.get("sessions-changed")({payload: sessions});
      await settle();
    };
    const submissions = () => calls.filter(([name]) => name === "submit_output").map(([,args]) => args);
    const callCount = () => submissions().flatMap((args) => args.calls).length;
    const model = () => submissions().at(-1)?.snapshot.pets[0]?.model;
    await settle();
    await update("completed", "1");
    assert.equal(callCount(), 0);
    await update("running", "2");
    await update("awaiting", "3");
    assert.equal(callCount(), 1);
    // 桌面回退仍使用来源隔离后的窗口身份，真实 pet.js 必须能接受快照。
    const elements = new Map(["sprite", "bubble", "tag"].map((id) => [id, {
      textContent: "", classList: { add() {}, remove() {} },
    }]));
    let onUpdate;
    let drawn = 0;
    const renderer = vm.createContext({
      URLSearchParams, location: { search: `?sid=${source}-test` },
      document: { body: { dataset: {} }, getElementById: (id) => elements.get(id) },
      setInterval: () => 1, clearInterval() {}, installDrag() {},
      window: {
        SPRITES: { SCALE: 1, spec: () => ({ frames: [0] }), draw: () => drawn++ },
        __TAURI__: { core: { invoke() {} }, event: {
          listen: (_, fn) => { onUpdate = fn; return Promise.resolve(); }, emit() {},
        } },
      },
    });
    vm.runInContext(fs.readFileSync(new URL("../ui/pet.js", import.meta.url), "utf8"), renderer);
    onUpdate({ payload: model() });
    assert.equal(elements.get("tag").textContent, "delta");
    assert.equal(elements.get("tag").title, `${EXPECTED_SOURCE[source]} · delta`);
    assert.equal(drawn, 1);
    const otherSource = source === "codex" ? "claude" : "codex";
    onUpdate({ payload: { ...model(), session_id: `${otherSource}-test`, project: "other" } });
    assert.equal(elements.get("tag").textContent, "delta");
    await update("awaiting", "3");
    assert.equal(callCount(), 1);

    front = "/dev/test";
    await update("running", "4");
    await update("completed", "5");
    assert.equal(model().state, "idle");
    assert.equal(submissions().at(-1).acknowledged[`${source}-test`], "5");
    assert.equal(callCount(), 1);
    await update("your_turn", "6");
    assert.equal(model().state, "your_turn");
    assert.equal(Object.keys(submissions().at(-1).acknowledged).length, 0);
    assert.equal(callCount(), 1);
    front = null;
    await update("your_turn", "6");
    assert.equal(callCount(), 1);

    sessions = [];
    handlers.get("sessions-changed")({payload: []});
    await settle();
    assert.equal(submissions().at(-1).snapshot.pets.length, 0);
    assert.equal(calls.filter(([name]) => ["play_call","ensure_pet","remove_pet","ensure_gauge","remove_gauge"].includes(name)).length, 0);
  });
}

test("Antigravity App 窗口级前台静默、已阅、名牌提示与点击聚焦", async () => {
  const handlers = new Map();
  const calls = [];
  let sessions = [];
  let front = null;
  const context = vm.createContext({
    console, setTimeout, Date, Set, Map, Promise,
    window: { __TAURI__: {
      core: { invoke: async (name, args) => {
        calls.push([name, args]);
        if (name === "get_sessions") return sessions;
        if (name === "frontmost_tty") return front;
        if (name === "get_usage") return null;
      } },
      event: {
        listen: (name, fn) => { handlers.set(name, fn); return Promise.resolve(() => {}); },
        emitTo: () => {},
      },
    } },
  });
  for (const file of ["skins", "calls", "usage-model", "manager"]) {
    vm.runInContext(fs.readFileSync(new URL(`../ui/${file}.js`, import.meta.url), "utf8"), context);
  }
  const settle = async () => {
    for (let i = 0; i < 20; i++) await new Promise((resolve) => setImmediate(resolve));
  };
  const update = async (state, since) => {
    sessions = [{
      session_id: "app-cid-1",
      source: "antigravity",
      client: "app",
      state,
      since,
      project: "delta",
      tty: "app:com.google.antigravity",
    }];
    await handlers.get("sessions-changed")({ payload: sessions });
    await settle();
  };
  const submissions = () => calls.filter(([name]) => name === "submit_output").map(([, args]) => args);
  const callCount = () => submissions().flatMap((args) => args.calls).length;
  const model = () => submissions().at(-1)?.snapshot.pets[0]?.model;

  await settle();
  await update("running", "1");
  assert.equal(callCount(), 0);
  // App 在后台时进入 awaiting 响叫声
  await update("awaiting", "2");
  assert.equal(callCount(), 1);

  // pet.js 名牌 tooltip 显示 Antigravity App，点击聚焦传出 app:com.google.antigravity
  const elements = new Map(["sprite", "bubble", "tag"].map((id) => [id, {
    textContent: "", classList: { add() {}, remove() {} },
  }]));
  let onUpdate;
  let onClick;
  const petInvokes = [];
  const renderer = vm.createContext({
    URLSearchParams, location: { search: "?sid=antigravity-app-cid-1" },
    document: { body: { dataset: {} }, getElementById: (id) => elements.get(id) },
    setInterval: () => 1, clearInterval() {}, installDrag(cb) { onClick = cb; },
    window: {
      SPRITES: { SCALE: 1, spec: () => ({ frames: [0] }), draw() {} },
      __TAURI__: {
        core: { invoke: (cmd, args) => petInvokes.push([cmd, args]) },
        event: { listen: (_, fn) => { onUpdate = fn; return Promise.resolve(); }, emit() {} },
      },
    },
  });
  vm.runInContext(fs.readFileSync(new URL("../ui/pet.js", import.meta.url), "utf8"), renderer);
  onUpdate({ payload: model() });
  assert.equal(elements.get("tag").title, "Antigravity App · delta");
  onClick();
  assert.equal(petInvokes.length, 1);
  assert.equal(petInvokes[0][0], "focus_terminal");
  assert.equal(petInvokes[0][1].tty, "app:com.google.antigravity");

  // App 位于前台时：completed 前台静默并已阅，your_turn 不适用已阅且静默
  front = "app:com.google.antigravity";
  await update("running", "3");
  await update("completed", "4");
  assert.equal(model().state, "idle");
  assert.equal(submissions().at(-1).acknowledged["antigravity-app-cid-1"], "4");
  assert.equal(callCount(), 1);
  await update("your_turn", "5");
  assert.equal(model().state, "your_turn");
  assert.equal(Object.keys(submissions().at(-1).acknowledged).length, 0);
  assert.equal(callCount(), 1);
});
