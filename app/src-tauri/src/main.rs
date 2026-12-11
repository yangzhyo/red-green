#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use red_green::codex::{
    observer::{Observer, Snapshot},
    rpc::Rpc,
};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use tauri::{AppHandle, Emitter, Manager};

mod codex_terminals;
mod desktop_output;
mod ghostty;
mod reader_menu;
use red_green::output::{
    confirm::{ConfirmHub, ConfirmReply},
    model::{Call, DeviceAction, OutputSnapshot},
    runtime::{self, Control},
};

static CODEX: LazyLock<Mutex<Snapshot>> = LazyLock::new(|| Mutex::new(Snapshot::default()));
static ANTIGRAVITY_APP_USAGE: LazyLock<Mutex<Value>> = LazyLock::new(|| Mutex::new(Value::Null));
static CONFIRM_HUB: LazyLock<Mutex<Option<ConfirmHub>>> = LazyLock::new(|| Mutex::new(None));

fn status_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RED_GREEN_STATUS_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(std::env::var("HOME").expect("HOME not set"))
        .join(".claude")
        .join("session-status")
}

// 账号级用量文件：由 status line 脚本写入，与会话文件同目录、共用一个 watcher，
// 靠文件名区分（见 docs/protocol.md「用量文件」）
const USAGE_FILE: &str = "usage.json";
const ANTIGRAVITY_USAGE_FILE: &str = "antigravity-usage.json";

fn read_snapshot() -> Vec<Value> {
    let mut sessions = Vec::new();
    if let Ok(entries) = std::fs::read_dir(status_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if matches!(
                path.file_name().and_then(|n| n.to_str()),
                Some(USAGE_FILE | "codex-usage.json" | ANTIGRAVITY_USAGE_FILE)
            ) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    sessions.push(v);
                }
            }
        }
    }
    sessions = red_green::antigravity::filter_alive(sessions);
    sessions.extend(
        CODEX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .clone(),
    );
    if let Some(hub) = CONFIRM_HUB
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        hub.overlay_sessions(&mut sessions);
    }
    sessions.sort_by(|a, b| {
        a["session_id"]
            .as_str()
            .unwrap_or("")
            .cmp(b["session_id"].as_str().unwrap_or(""))
    });
    sessions
}

#[tauri::command]
fn get_sessions() -> Vec<Value> {
    read_snapshot()
}

// 文件不存在或不是合法 JSON 都返回 Null：前端据此整块不显示用量
fn read_usage() -> Value {
    let claude = std::fs::read_to_string(status_dir().join(USAGE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let codex = if std::env::var_os("RED_GREEN_DISABLE_CODEX").is_some() {
        std::fs::read_to_string(status_dir().join("codex-usage.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null)
    } else {
        CODEX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .usage
            .clone()
    };
    let antigravity_file = std::fs::read_to_string(status_dir().join(ANTIGRAVITY_USAGE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let antigravity_polled = ANTIGRAVITY_APP_USAGE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let antigravity =
        red_green::antigravity::merge_usage_snapshots(antigravity_file, antigravity_polled);
    serde_json::json!({"claude":claude,"codex":codex,"antigravity":antigravity})
}

#[tauri::command]
fn get_usage() -> Value {
    read_usage()
}

// ---- 宠物列的几何：沿工作区右缘从上往下排，用量表在最上，宠物从它下面依次往下叠 ----
// 屏幕右缘的上下两端都有常用按钮（聊天窗口右上的搜索、右下的发送），列从上排起、起点避开顶部工具栏，
// 下部留给发送按钮之类的东西
const PET_W: f64 = 116.0;
// 高度 = 内容 ~134 + 跳跃动画净空（振幅 18px）；再高只是死空间，会虚增视觉间距
const PET_H: f64 = 152.0;
// 内容在窗口内居中，精灵两侧留白约 22-27px，加上窗口边距视觉距右缘约 30px
const MARGIN_X: f64 = 4.0;
// 顶边距：工作区上缘（菜单栏之下）到用量表上缘。聊天类窗口贴顶时，工具栏（搜索等按钮）
// 约占工作区上缘以下 60–80pt，取 120 留出余量
const MARGIN_TOP: f64 = 120.0;
// 窗口间距 > 窗口高度：透明区重叠会抢走相邻宠物的点击
const SPACING: f64 = 158.0;
// 槽位间隙；用量表与 slot 0 之间也用它
const GAP: f64 = SPACING - PET_H;
// 用量表：与宠物同宽、同一条纵轴
const GAUGE_W: f64 = PET_W;
// 高度容纳来源/额度组标签、60px 圆表与底部投影
const GAUGE_H: f64 = 106.0;
const GAUGE_LABEL: &str = "usage-gauge";
// slot 0 上缘距工作区上缘：给用量表留位，没有用量表时这块也空着，宠物位置不因它来去而变
const PET_TOP: f64 = MARGIN_TOP + GAUGE_H + GAP;

// 宠物列的锚点：主显示器工作区（不含 Dock 与菜单栏）的右上角，逻辑坐标；
// 显示器并排摆放时工作区原点不为零，所以要带上 position。取不到显示器时用固定点
fn column_anchor(app: &AppHandle) -> (f64, f64) {
    match app.primary_monitor() {
        Ok(Some(m)) => {
            let scale = m.scale_factor();
            let wa = m.work_area();
            let pos = wa.position.to_logical::<f64>(scale);
            let size = wa.size.to_logical::<f64>(scale);
            (pos.x + size.width, pos.y)
        }
        // 让 slot 0 落在 (600, 194)：720-4-116 = 600，0+194 = 194
        _ => (720.0, 0.0),
    }
}

// 宠物与用量表共用的窗口形态：透明、无边框、无阴影、置顶、跨所有桌面空间、
// 首次点击即生效（不用先激活窗口）
fn ambient_window(
    app: &AppHandle,
    label: &str,
    url: &str,
    title: &str,
    size: (f64, f64),
    pos: (f64, f64),
) -> Result<(), String> {
    tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App(url.into()))
        .title(title)
        .inner_size(size.0, size.1)
        .position(pos.0, pos.1)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .accept_first_mouse(true)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn ensure_pet(app: AppHandle, sid: String, slot: u32) -> Result<(), String> {
    let label = format!("pet-{sid}");
    if app.get_webview_window(&label).is_some() {
        return Ok(());
    }
    // 宠物沿右缘从用量表下面往下叠
    let (right, top) = column_anchor(&app);
    let x = right - MARGIN_X - PET_W;
    let y = top + PET_TOP + slot as f64 * SPACING;
    ambient_window(
        &app,
        &label,
        &format!("pet.html?sid={sid}"),
        "red-green pet",
        (PET_W, PET_H),
        (x, y),
    )
}

// 用量表只有一个：列的最上面，下缘与 slot 0 宠物窗口隔一个槽位间隙
fn ensure_gauge(app: AppHandle) -> Result<(), String> {
    if app.get_webview_window(GAUGE_LABEL).is_some() {
        return Ok(());
    }
    let (right, top) = column_anchor(&app);
    let x = right - MARGIN_X - GAUGE_W;
    let y = top + MARGIN_TOP;
    ambient_window(
        &app,
        GAUGE_LABEL,
        "gauge.html",
        "red-green usage gauge",
        (GAUGE_W, GAUGE_H),
        (x, y),
    )
}

fn remove_gauge(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window(GAUGE_LABEL) {
        w.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

// 光标在用量表窗口内时给出窗口内的逻辑坐标，否则 None。
// 两边先各自化为逻辑坐标再比较：cursor_position 按主显示器的缩放给物理坐标，
// outer_position / outer_size 按窗口所在显示器的缩放——用量表被拖到缩放不同的外接屏时两者基准不同
fn gauge_cursor_local(app: &AppHandle, w: &tauri::WebviewWindow) -> Option<Value> {
    let primary_scale = app.primary_monitor().ok()??.scale_factor();
    let c = app.cursor_position().ok()?.to_logical::<f64>(primary_scale);
    let scale = w.scale_factor().ok()?;
    let p = w.outer_position().ok()?.to_logical::<f64>(scale);
    let s = w.outer_size().ok()?.to_logical::<f64>(scale);
    let (dx, dy) = (c.x - p.x, c.y - p.y);
    if dx < 0.0 || dy < 0.0 || dx >= s.width || dy >= s.height {
        return None;
    }
    Some(serde_json::json!({ "x": dx, "y": dy }))
}

// 日志不能落在 status_dir：那是被 watch 的契约目录（协议规定 app 只读），
// 写进去每条日志都会自触发一次 sessions-changed
fn dbg_log(msg: &str) {
    if let Ok(home) = std::env::var("HOME") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(format!("{home}/Library/Logs/red-green.log"))
        {
            let _ = writeln!(f, "{msg}");
        }
    }
}

// tmux 常见安装路径逐个尝试：将来以 .app 方式从 launchd 启动时没有 brew PATH
fn find_tmux_bin() -> Option<&'static str> {
    for bin in ["tmux", "/opt/homebrew/bin/tmux", "/usr/local/bin/tmux"] {
        if Command::new(bin)
            .arg("-V")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return Some(bin);
        }
    }
    None
}

fn tmux(args: &[&str]) -> Option<String> {
    let bin = find_tmux_bin()?;
    match Command::new(bin).args(args).output() {
        Ok(out) if out.status.success() => {
            Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        // 失败不记日志：心跳每 1.5s 走这里，无 tmux 的环境会刷爆日志文件
        _ => None,
    }
}

fn tmux_pane_id(pane_tty: &str) -> Option<String> {
    let panes = tmux(&["list-panes", "-a", "-F", "#{pane_tty} #{pane_id}"])?;
    panes.lines().find_map(|l| {
        let (ptty, id) = l.split_once(' ')?;
        (ptty == pane_tty && id.starts_with('%')).then(|| id.to_owned())
    })
}

// tmux 客户端清单：(client_tty, client_session) 对
fn tmux_clients() -> Vec<(String, String)> {
    tmux(&["list-clients", "-F", "#{client_tty} #{client_session}"])
        .map(|out| {
            out.lines()
                .filter_map(|l| {
                    l.split_once(' ')
                        .map(|(t, s)| (t.to_string(), s.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

// pane tty -> (tmux 目标 "session:window.pane", 挂在该 session 上的所有客户端 tty)
fn tmux_locate(pane_tty: &str) -> Option<(String, Vec<String>)> {
    // 分隔符用空格：tmux 会把输出中的控制字符（含制表符）消毒成 "_"
    let panes = tmux(&[
        "list-panes",
        "-a",
        "-F",
        "#{pane_tty} #{session_name}:#{window_index}.#{pane_index}",
    ])?;
    let target = match panes.lines().find_map(|l| {
        let (ptty, tgt) = l.split_once(' ')?;
        (ptty == pane_tty).then(|| tgt.to_string())
    }) {
        Some(t) => t,
        None => {
            dbg_log(&format!(
                "tmux_locate pane={pane_tty} not found, raw panes={panes:?}"
            ));
            return None;
        }
    };
    let session = target.split(':').next().unwrap_or_default().to_string();
    let clients: Vec<String> = tmux_clients()
        .into_iter()
        .filter_map(|(ctty, csess)| (csess == session).then_some(ctty))
        .collect();
    dbg_log(&format!(
        "tmux_locate pane={pane_tty} target={target} session={session} clients={clients:?}"
    ));
    Some((target, clients))
}

// 前台 tab 挂着 tmux 客户端时，用户实际看到的是该 session 当前窗口的活动 pane
fn tmux_client_active_pane(client_tty: &str) -> Option<String> {
    let session = tmux_clients()
        .into_iter()
        .find_map(|(ctty, cs)| (ctty == client_tty).then_some(cs))?;
    tmux(&["display-message", "-p", "-t", &session, "#{pane_tty}"])
}

// 成功给 stdout（去掉末尾换行），失败给 stderr
fn osascript(script: &str) -> Result<String, String> {
    let out = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

// 承载会话的终端 app。只认这两种：对不认识的终端什么都不做，
// 尤其不能去 tell Terminal——tell 一个没在跑的 app 会把它启动起来
#[derive(Clone, Copy, PartialEq)]
enum Host {
    AppleTerminal,
    Ghostty,
}

impl Host {
    const ALL: [Host; 2] = [Host::AppleTerminal, Host::Ghostty];

    fn bundle_id(self) -> &'static str {
        match self {
            Host::AppleTerminal => "com.apple.Terminal",
            Host::Ghostty => "com.mitchellh.ghostty",
        }
    }

    // 可执行文件路径里的 .app 目录
    fn app_dir(self) -> &'static str {
        match self {
            Host::AppleTerminal => "/Terminal.app/",
            Host::Ghostty => "/Ghostty.app/",
        }
    }
}

// 终端 app 为每个标签页在它的 tty 上起一个 login：该 tty 上父进程不在这个 tty 上的
// 那个进程就是 login，它的父进程就是终端 app，按可执行文件路径认
fn tty_host(tty: &str) -> Option<Host> {
    let name = tty.strip_prefix("/dev/")?;
    let out = Command::new("ps")
        .args(["-t", name, "-o", "pid=,ppid="])
        .output()
        .ok()?;
    let procs: Vec<(u32, u32)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut cols = l.split_whitespace();
            Some((cols.next()?.parse().ok()?, cols.next()?.parse().ok()?))
        })
        .collect();
    let app = procs
        .iter()
        .map(|&(_, ppid)| ppid)
        .find(|&ppid| ppid > 1 && !procs.iter().any(|&(pid, _)| pid == ppid))?;
    let out = Command::new("ps")
        .args(["-o", "comm=", "-p", &app.to_string()])
        .output()
        .ok()?;
    let exe = String::from_utf8_lossy(&out.stdout);
    Host::ALL.into_iter().find(|h| exe.contains(h.app_dir()))
}

// set frontmost 比 set index 可靠；activate 必须在命中之后——
// 放在最前会在找不到 tab 时把 Terminal 连同错误的窗口带到前台
fn focus_apple_terminal(tab_tty: &str) -> String {
    let script = format!(
        r#"tell application "Terminal"
    repeat with w in windows
        repeat with t in tabs of w
            if tty of t is "{tab_tty}" then
                set selected of t to true
                set frontmost of w to true
                activate
                return
            end if
        end repeat
    end repeat
end tell"#
    );
    match osascript(&script) {
        Ok(_) => "terminal=ok".to_string(),
        Err(e) => format!("terminal_err={e}"),
    }
}

fn focus_antigravity_app() -> String {
    let script = format!(
        r#"if application id "{}" is running then
    tell application id "{}" to activate
    return "app=ok"
end if
return "app=not_running""#,
        red_green::antigravity::APP_BUNDLE_ID,
        red_green::antigravity::APP_BUNDLE_ID
    );
    match osascript(&script) {
        Ok(status) => status,
        Err(e) => format!("app_err={e}"),
    }
}

#[tauri::command]
fn focus_terminal(tty: String) {
    if tty == red_green::antigravity::APP_TARGET {
        let msg = focus_antigravity_app();
        dbg_log(&format!("focus_terminal target={tty} {msg}"));
        return;
    }
    if tty.is_empty() || !tty.starts_with("/dev/tty") {
        return;
    }
    // tmux pane 里的会话：先让 tmux 切到对应 session/window/pane，
    // 再把「找 tab」的目标换成挂着 tmux 客户端的真实 tty
    let mut tab_tty = tty.clone();
    if let Some((target, clients)) = tmux_locate(&tty) {
        let session = target.split(':').next().unwrap_or_default().to_string();
        let window = target
            .rsplit_once('.')
            .map(|(w, _)| w.to_string())
            .unwrap_or_else(|| target.clone());
        let _ = tmux(&["switch-client", "-t", &session]);
        let _ = tmux(&["select-window", "-t", &window]);
        let _ = tmux(&["select-pane", "-t", &target]);
        if let Some(ct) = clients.into_iter().next() {
            tab_tty = ct;
        }
    }
    let msg = match tty_host(&tab_tty) {
        Some(Host::AppleTerminal) => focus_apple_terminal(&tab_tty),
        Some(Host::Ghostty) => ghostty::focus(&tab_tty),
        None => "host=unknown".to_string(),
    };
    // 现场日志：点击定位涉及 tmux 解析 + 终端识别 + TCC 权限 + AppleScript 几层，
    // 出问题时凭这行就能定位是哪层
    dbg_log(&format!("focus_terminal tty={tty} tab_tty={tab_tty} {msg}"));
}

fn apple_terminal_has_tty(tty: &str) -> bool {
    const SCRIPT: &str = r#"on run argv
    if not (application "Terminal" is running) then return false
    set targetTty to item 1 of argv
    tell application "Terminal"
        repeat with w in windows
            repeat with t in tabs of w
                if tty of t is targetTty then return true
            end repeat
        end repeat
    end tell
    return false
end run"#;
    Command::new("/usr/bin/osascript")
        .args(["-e", SCRIPT, "--", tty])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
}

pub(crate) fn prepare_antigravity_reply(
    tty: &str,
) -> Result<red_green::reader::live::AntigravityReplyTarget, u16> {
    use red_green::reader::live::AntigravityReplyTarget;
    if !tty.starts_with("/dev/tty") {
        return Err(424);
    }
    // 使用不可变 #{pane_id}（%N）而非 session:window.pane，避免窗格编号重排或会话前缀误匹配。
    if let Some(pane_id) = tmux_pane_id(tty) {
        return Ok(AntigravityReplyTarget::Tmux(pane_id));
    }
    match tty_host(tty) {
        Some(Host::Ghostty) => ghostty::resolve_id(tty)
            .map(AntigravityReplyTarget::Ghostty)
            .ok_or(424),
        Some(Host::AppleTerminal) => {
            if apple_terminal_has_tty(tty) {
                Ok(AntigravityReplyTarget::AppleTerminal(tty.to_owned()))
            } else {
                Err(424)
            }
        }
        None => Err(424),
    }
}

pub(crate) fn dispatch_antigravity_reply(
    target: &red_green::reader::live::AntigravityReplyTarget,
    text: &str,
) -> Result<(), u16> {
    use red_green::reader::live::AntigravityReplyTarget;
    let res: Result<(), String> = match target {
        AntigravityReplyTarget::Tmux(pane) => (|| {
            use std::io::Write;
            use std::process::Stdio;
            let bin = find_tmux_bin().ok_or_else(|| "tmux not found".to_string())?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default();
            let buf = format!("rg-reply-{}-{stamp:x}", std::process::id());
            let mut child = Command::new(bin)
                .args(["load-buffer", "-b", &buf, "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;
            let write_res = if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())
            } else {
                Ok(())
            };
            let load = child.wait_with_output().map_err(|e| e.to_string())?;
            write_res.map_err(|e| e.to_string())?;
            if !load.status.success() {
                return Err(String::from_utf8_lossy(&load.stderr).trim().to_owned());
            }
            let paste = Command::new(bin)
                .args(["paste-buffer", "-p", "-d", "-b", &buf, "-t", pane])
                .output()
                .map_err(|e| e.to_string())?;
            if !paste.status.success() {
                let _ = Command::new(bin).args(["delete-buffer", "-b", &buf]).output();
                return Err(String::from_utf8_lossy(&paste.stderr).trim().to_owned());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            let enter = Command::new(bin)
                .args(["send-keys", "-t", pane, "Enter"])
                .output()
                .map_err(|e| e.to_string())?;
            if !enter.status.success() {
                return Err(String::from_utf8_lossy(&enter.stderr).trim().to_owned());
            }
            Ok(())
        })(),
        AntigravityReplyTarget::Ghostty(id) => ghostty::send_input(id, text),
        AntigravityReplyTarget::AppleTerminal(tty) => {
            // 先校验 Terminal 正在运行，避免终端刚退出时被 AppleScript 重新拉起。
            // Apple Terminal 仅提供自带尾回车的 do script；实测 agy 1.5.19 可直接接收单次写入的括号粘贴 + CR。
            const SCRIPT: &str = r#"on run argv
    if not (application "Terminal" is running) then error "Terminal not running"
    set targetTty to item 1 of argv
    set payload to item 2 of argv
    tell application "Terminal"
        repeat with w in windows
            repeat with t in tabs of w
                if tty of t is targetTty then
                    do script payload in t
                    return "ok"
                end if
            end repeat
        end repeat
    end tell
    error "tab not found"
end run"#;
            let payload = format!("\x1b[200~{text}\x1b[201~");
            Command::new("/usr/bin/osascript")
                .args(["-e", SCRIPT, "--", tty, &payload])
                .output()
                .map_err(|e| e.to_string())
                .and_then(|o| {
                    if o.status.success() {
                        Ok(())
                    } else {
                        Err(String::from_utf8_lossy(&o.stderr).trim().to_owned())
                    }
                })
        }
        AntigravityReplyTarget::Custom(_) => Err("unsupported custom target".into()),
    };
    match res {
        Ok(()) => {
            dbg_log(&format!("antigravity_reply target={target:?} ok"));
            Ok(())
        }
        Err(err) => {
            dbg_log(&format!("antigravity_reply target={target:?} err={err}"));
            Err(502)
        }
    }
}

fn session_ttys() -> Vec<String> {
    read_snapshot()
        .iter()
        .filter_map(|s| s["tty"].as_str())
        .filter(|t| t.starts_with("/dev/tty"))
        .map(String::from)
        .collect()
}

// 会话所在的 Ghostty 标签页 tty：tmux pane 换成挂在它 session 上的客户端 tty——
// 同一个 session 可以同时挂在几个标签页上，每个都算；不在 Ghostty 里的不算
fn ghostty_tab_ttys(tty: &str) -> Vec<String> {
    let tabs = match tmux_locate(tty) {
        Some((_, clients)) => clients,
        None => vec![tty.to_string()],
    };
    tabs.into_iter()
        .filter(|t| tty_host(t) == Some(Host::Ghostty))
        .collect()
}

fn frontmost_tty_impl() -> Option<String> {
    let front = osascript(
        r#"tell application "System Events" to return bundle identifier of first process whose frontmost is true"#,
    )
    .ok()?;
    if front == red_green::antigravity::APP_BUNDLE_ID {
        return Some(red_green::antigravity::APP_TARGET.to_string());
    }
    // 各终端分开问：一段脚本里写 tell application "Ghostty"，没装 Ghostty 的机器上整段编译失败
    let s = match Host::ALL.into_iter().find(|h| h.bundle_id() == front)? {
        Host::AppleTerminal => osascript(
            r#"tell application "Terminal" to return tty of selected tab of front window"#,
        )
        .ok(),
        // tmux 客户端算进现状：在已登记过的标签页里 attach，也要重新发现
        Host::Ghostty => ghostty::front_tty(
            || format!("{:?} {:?}", session_ttys(), tmux_clients()),
            || {
                session_ttys()
                    .iter()
                    .flat_map(|t| ghostty_tab_ttys(t))
                    .collect()
            },
        ),
    }
    .filter(|s| !s.is_empty())?;
    if let Some(pane) = tmux_client_active_pane(&s) {
        return Some(pane);
    }
    Some(s)
}

#[tauri::command]
fn frontmost_tty() -> Option<String> {
    frontmost_tty_impl()
}

#[tauri::command]
fn submit_output(
    control: tauri::State<'_, Control>,
    snapshot: OutputSnapshot,
    calls: Vec<Call>,
    acknowledged: Option<reader_menu::Acknowledged>,
) -> Result<(), String> {
    control
        .0
        .try_send(runtime::Command::Submit {
            snapshot,
            calls,
            at: runtime::now_ms(),
        })
        .map_err(|e| e.to_string())?;
    let ack = acknowledged.unwrap_or_default();
    red_green::antigravity::record_app_acknowledged(&ack);
    reader_menu::update_acknowledged(ack);
    Ok(())
}
#[tauri::command]
fn refresh_output(control: tauri::State<'_, Control>) -> Result<(), String> {
    control
        .0
        .try_send(runtime::Command::Refresh)
        .map_err(|e| e.to_string())
}

fn codex_home() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::fs::read_to_string(home.join(".config/red-green/codex-home"))
                .ok()
                .map(|s| PathBuf::from(s.trim()))
        })
        .unwrap_or_else(|| home.join(".codex"))
}

fn start_codex_observer(app: AppHandle) {
    std::thread::spawn(move || {
        let socket = codex_home().join("app-server-control/app-server-control.sock");
        let mut rpc = None;
        let mut observer = Observer::default();
        let mut last_error = String::new();
        loop {
            let bindings = codex_terminals::discover();
            let next = if bindings.is_empty() {
                rpc = None;
                observer = Observer::default();
                Snapshot::default()
            } else {
                let result = (|| {
                    if rpc.is_none() {
                        rpc = Some(Rpc::connect(&socket)?);
                    }
                    observer.poll(rpc.as_mut().unwrap(), &bindings)
                })();
                match result {
                    Ok(snapshot) => {
                        last_error.clear();
                        snapshot
                    }
                    Err(error) => {
                        if error != last_error {
                            dbg_log(&format!("codex observer: {error}"));
                            last_error = error;
                        }
                        rpc = None;
                        observer = Observer::default();
                        Snapshot::default()
                    }
                }
            };
            let changed = {
                let mut current = CODEX.lock().unwrap_or_else(|e| e.into_inner());
                let changed = current.sessions != next.sessions || current.usage != next.usage;
                if changed {
                    *current = next;
                }
                changed
            };
            if changed {
                let _ = app.emit("sessions-changed", read_snapshot());
                let _ = app.emit("usage-changed", read_usage());
            }
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
    });
}

fn start_antigravity_usage_poller(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last_poll: Option<std::time::Instant> = None;
        loop {
            let snapshot = read_snapshot();
            let has_app = snapshot.iter().any(red_green::antigravity::is_app_session);
            let has_cli = snapshot.iter().any(|s| {
                s["source"].as_str() == Some("antigravity")
                    && !red_green::antigravity::is_app_session(s)
            });
            if !has_app {
                last_poll = None;
                let cleared = {
                    let mut guard = ANTIGRAVITY_APP_USAGE
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    if guard.is_null() {
                        false
                    } else {
                        *guard = Value::Null;
                        true
                    }
                };
                if cleared {
                    let _ = app.emit("usage-changed", read_usage());
                }
            } else if last_poll.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(60)) {
                let now_sec = red_green::antigravity::now_unix_secs();
                let cli_file_fresh = has_cli
                    && std::fs::read_to_string(status_dir().join(ANTIGRAVITY_USAGE_FILE))
                        .ok()
                        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                        .and_then(|v| v["updated_at"].as_i64())
                        .is_some_and(|ts| now_sec - ts < 55);
                if !cli_file_fresh {
                    let prev_effective = read_usage();
                    let next = red_green::antigravity::poll_agy_usage(now_sec).unwrap_or_else(
                        || serde_json::json!({"updated_at": now_sec, "groups": []}),
                    );
                    {
                        let mut guard = ANTIGRAVITY_APP_USAGE
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        *guard = next;
                    }
                    let next_effective = read_usage();
                    let changed = prev_effective["antigravity"]["groups"]
                        != next_effective["antigravity"]["groups"]
                        || prev_effective["antigravity"]["account_id"]
                            != next_effective["antigravity"]["account_id"];
                    if changed {
                        let _ = app.emit("usage-changed", next_effective);
                    }
                }
                last_poll = Some(std::time::Instant::now());
            }
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
    });
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--install-codex") {
        if let Err(e) = red_green::codex::install::run() {
            eprintln!("Codex 接入配置失败：{e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--check-codex") {
        let bindings = codex_terminals::discover();
        println!("已识别终端会话：{}", bindings.len());
        let result = Rpc::connect(&codex_home().join("app-server-control/app-server-control.sock"))
            .and_then(|mut rpc| Observer::default().poll(&mut rpc, &bindings));
        match result {
            Ok(snapshot) => {
                for session in snapshot.sessions {
                    println!(
                        "{} {} {} {}",
                        session["session_id"], session["state"], session["tty"], session["project"]
                    );
                }
                println!(
                    "可用额度组：{}",
                    snapshot.usage["groups"].as_array().map_or(0, Vec::len)
                );
            }
            Err(e) => {
                eprintln!("Codex 观察失败：{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let (output_tx, output_rx) = std::sync::mpsc::sync_channel(8);
    tauri::Builder::default()
        .manage(Control(output_tx))
        .invoke_handler(tauri::generate_handler![
            get_sessions,
            get_usage,
            focus_terminal,
            frontmost_tty,
            submit_output,
            refresh_output
        ])
        .setup(move |app| {
            // pets are ambient: no dock icon, no app switcher entry
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let initial_led_enabled = red_green::output::settings::load().led_enabled;
            reader_menu::install(app, initial_led_enabled)?;

            let dir = status_dir();
            std::fs::create_dir_all(&dir).ok();

            let change_handle = app.handle().clone();
            let confirm_hub = ConfirmHub::new(move || {
                let _ = change_handle.emit("sessions-changed", read_snapshot());
            });
            match confirm_hub.start_listener(&dir) {
                Ok(sock) => dbg_log(&format!("confirm hub listening at {}", sock.display())),
                Err(e) => dbg_log(&format!("confirm hub listen failed: {e}")),
            }
            *CONFIRM_HUB.lock().unwrap_or_else(|e| e.into_inner()) = Some(confirm_hub.clone());

            let desktop = desktop_output::DesktopOutput::new(app.handle().clone());
            let hub_mode = confirm_hub.clone();
            let hub_action = confirm_hub.clone();
            std::thread::spawn(move || {
                runtime::run_with_hooks(
                    desktop,
                    output_rx,
                    initial_led_enabled,
                    move |active| hub_mode.set_device_active(active),
                    move |action: DeviceAction| {
                        let hub = hub_action.clone();
                        // 在独立线程执行终端聚焦与回调，绝不阻塞 Mosaico USB 授权循环。
                        std::thread::spawn(move || {
                            dbg_log(&format!(
                                "mosaico action sid={} confirm_id={} decision={}",
                                action.sid, action.confirm_id, action.decision
                            ));
                            match action.decision.as_str() {
                                "allow" => {
                                    hub.resolve(
                                        &action.sid,
                                        &action.confirm_id,
                                        ConfirmReply::Allow,
                                    );
                                }
                                "deny" => {
                                    hub.resolve(
                                        &action.sid,
                                        &action.confirm_id,
                                        ConfirmReply::Deny,
                                    );
                                }
                                "select" => {
                                    if let Some(idx) = action.option_index {
                                        hub.resolve(
                                            &action.sid,
                                            &action.confirm_id,
                                            ConfirmReply::Select(idx),
                                        );
                                    }
                                }
                                "focus" => {
                                    let tty = hub.tty_for(&action.sid).or_else(|| {
                                        read_snapshot().into_iter().find_map(|s| {
                                            let src = s["source"].as_str().unwrap_or("claude");
                                            let raw_id = s["session_id"].as_str().unwrap_or("");
                                            if format!("{src}-{raw_id}") == action.sid {
                                                s["tty"]
                                                    .as_str()
                                                    .filter(|t| !t.is_empty())
                                                    .map(str::to_owned)
                                            } else {
                                                None
                                            }
                                        })
                                    });
                                    hub.resolve(
                                        &action.sid,
                                        &action.confirm_id,
                                        ConfirmReply::Passthrough,
                                    );
                                    if let Some(tty) = tty {
                                        focus_terminal(tty);
                                    }
                                }
                                _ => {}
                            }
                        });
                    },
                    dbg_log,
                )
            });

            if std::env::var_os("RED_GREEN_DISABLE_CODEX").is_none() {
                start_codex_observer(app.handle().clone());
            }
            if std::env::var_os("RED_GREEN_DISABLE_ANTIGRAVITY_USAGE_POLL").is_none()
                && std::env::var_os("RED_GREEN_DISABLE_ANTIGRAVITY_PID_CHECK").is_none()
            {
                start_antigravity_usage_poller(app.handle().clone());
            }

            let handle = app.handle().clone();
            std::thread::spawn(move || {
                use notify::{RecursiveMode, Watcher};
                let (tx, rx) = std::sync::mpsc::channel();
                let mut watcher = match notify::recommended_watcher(tx) {
                    Ok(w) => w,
                    Err(_) => return,
                };
                if watcher.watch(&dir, RecursiveMode::NonRecursive).is_err() {
                    return;
                }
                while rx.recv().is_ok() {
                    // swallow the burst, then push one snapshot
                    while rx
                        .recv_timeout(std::time::Duration::from_millis(120))
                        .is_ok()
                    {}
                    let _ = handle.emit("sessions-changed", read_snapshot());
                    // 用量文件与会话文件同目录：每次目录变化都顺带推一次，manager 侧去重
                    let _ = handle.emit("usage-changed", read_usage());
                }
            });

            // 用量表的悬停也在 Rust 侧：非焦点窗口收不到 WebKit 的 mousemove，
            // 只能轮询光标位置。进入窗口后持续推送窗口内的逻辑坐标（页面自己判定
            // 是否落在圆上），离开推一次 null；用量表不存在时什么都不做
            let hover = app.handle().clone();
            std::thread::spawn(move || {
                let mut inside = false;
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    let Some(w) = hover.get_webview_window(GAUGE_LABEL) else {
                        inside = false;
                        continue;
                    };
                    let local = gauge_cursor_local(&hover, &w);
                    if local.is_some() || inside {
                        inside = local.is_some();
                        let _ = hover.emit_to(GAUGE_LABEL, "gauge-hover", local);
                    }
                }
            });

            // 已阅心跳必须在 Rust 侧：manager 是隐藏窗口，
            // WebKit 会挂起不可见 webview 的 JS 定时器（事件不受影响）。
            // 同时复查 Antigravity CLI 进程存活：无 SessionEnd 钩子时，进程退出需在 1.5s 内同步托盘与宠物。
            let heartbeat = app.handle().clone();
            std::thread::spawn(move || {
                let mut prev_agy: Vec<String> = Vec::new();
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    let snapshot = read_snapshot();
                    let next_agy: Vec<String> = snapshot
                        .iter()
                        .filter(|s| s["source"] == "antigravity")
                        .filter_map(|s| s["session_id"].as_str().map(str::to_owned))
                        .collect();
                    if next_agy != prev_agy {
                        prev_agy = next_agy;
                        let _ = heartbeat.emit("sessions-changed", snapshot);
                        let _ = heartbeat.emit("usage-changed", read_usage());
                    }
                    let front = frontmost_tty_impl();
                    confirm_hub.on_foreground_tty(front.as_deref());
                    let _ = heartbeat.emit("front-tick", front);
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running red-green");
}
