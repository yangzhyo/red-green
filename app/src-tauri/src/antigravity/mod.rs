use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub const APP_BUNDLE_ID: &str = "com.google.antigravity";
pub const APP_TARGET: &str = "app:com.google.antigravity";
pub const DEFAULT_APP_IDLE_TIMEOUT_SECS: i64 = 20 * 60;

#[derive(Debug, PartialEq, Eq)]
struct LiveProc {
    tty: Option<String>,
    stat: String,
    comm: String,
}

impl LiveProc {
    /// macOS `ps stat` 含 `+` 表示位于控制终端前台进程组，且不以 `T`（Ctrl-Z 挂起）开头。
    fn is_foreground_running(&self) -> bool {
        self.stat.contains('+') && !self.stat.starts_with('T')
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForegroundStatus {
    Ready,
    Backgrounded,
    Gone,
}

#[derive(Default)]
struct AppAckTracker {
    /// full_sid ("antigravity-app-<cid>") -> (since_value, acked_at_unix_secs)
    acked: HashMap<String, (Value, i64)>,
}

impl AppAckTracker {
    fn record_acknowledged(&mut self, ack: &HashMap<String, Value>, now_sec: i64) {
        for (sid, since) in ack {
            if !sid.starts_with("antigravity-app-") {
                continue;
            }
            match self.acked.get(sid) {
                Some((prev_since, _)) if prev_since == since => {}
                _ => {
                    self.acked.insert(sid.clone(), (since.clone(), now_sec));
                }
            }
        }
    }

    fn is_expired(
        &mut self,
        full_sid: &str,
        state: &str,
        since: &Value,
        now_sec: i64,
        timeout_secs: i64,
    ) -> bool {
        if let Some((acked_since, _)) = self.acked.get(full_sid) {
            if acked_since != since {
                self.acked.remove(full_sid);
            }
        }
        if timeout_secs <= 0 {
            return false;
        }
        match state {
            "idle" => since
                .as_str()
                .and_then(parse_rfc3339_utc_secs)
                .is_some_and(|since_sec| now_sec - since_sec >= timeout_secs),
            "completed" | "aborted" => self
                .acked
                .get(full_sid)
                .is_some_and(|(acked_since, acked_at)| {
                    acked_since == since && now_sec - *acked_at >= timeout_secs
                }),
            // 运行中、待确认、轮到你绝不因超时离场。
            _ => false,
        }
    }
}

static APP_ACK_TRACKER: LazyLock<Mutex<AppAckTracker>> =
    LazyLock::new(|| Mutex::new(AppAckTracker::default()));

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn app_idle_timeout_secs() -> i64 {
    std::env::var("RED_GREEN_AGY_APP_IDLE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(DEFAULT_APP_IDLE_TIMEOUT_SECS)
}

pub fn record_app_acknowledged(ack: &HashMap<String, Value>) {
    let now = now_unix_secs();
    APP_ACK_TRACKER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .record_acknowledged(ack, now);
}

pub fn is_app_session(session: &Value) -> bool {
    session["source"].as_str() == Some("antigravity")
        && (session["client"].as_str() == Some("app")
            || session["session_id"]
                .as_str()
                .is_some_and(|s| s.starts_with("app-")))
}

fn is_agy_comm(comm: &str) -> bool {
    let name = Path::new(comm.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    matches!(name, "agy" | "agy-cli")
}

fn is_app_comm(comm: &str) -> bool {
    comm.trim()
        .ends_with("/Antigravity.app/Contents/MacOS/Antigravity")
}

/// 零依赖解析 RFC 3339 时间戳为 Unix 秒（支持小数秒、`Z` 与 `±HH:MM` 偏移）。
pub fn parse_rfc3339_utc_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 20 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    let hour: i64 = s[11..13].parse().ok()?;
    let min: i64 = s[14..16].parse().ok()?;
    let sec: i64 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits = after_dot
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if digits == 0 {
            return None;
        }
        rest = &after_dot[digits..];
    }
    let offset_secs: i64 = if rest == "Z" || rest == "z" {
        0
    } else if rest.len() == 6 && matches!(rest.as_bytes()[0], b'+' | b'-') && rest.as_bytes()[3] == b':' {
        let sign = if rest.as_bytes()[0] == b'+' { 1 } else { -1 };
        let oh: i64 = rest[1..3].parse().ok()?;
        let om: i64 = rest[4..6].parse().ok()?;
        if oh > 23 || om > 59 {
            return None;
        }
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };
    let days = days_from_civil(year, month, day)?;
    Some(days * 86_400 + hour * 3600 + min * 60 + sec - offset_secs)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => return None,
    };
    if day > max_day {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

fn parse_ps_output(out: &str) -> HashMap<u32, LiveProc> {
    let mut map = HashMap::new();
    for line in out.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((pid_str, after_pid)) = trimmed.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let Some((tty_raw, after_tty)) = after_pid.trim_start().split_once(char::is_whitespace)
        else {
            continue;
        };
        let Some((stat_raw, after_stat)) = after_tty.trim_start().split_once(char::is_whitespace)
        else {
            continue;
        };
        let comm_raw = after_stat.trim();
        if comm_raw.is_empty() {
            continue;
        }
        let tty = (tty_raw != "??" && !tty_raw.is_empty()).then(|| format!("/dev/{tty_raw}"));
        map.insert(
            pid,
            LiveProc {
                tty,
                stat: stat_raw.to_owned(),
                comm: comm_raw.to_owned(),
            },
        );
    }
    map
}

fn query_live_processes(pids: &HashSet<u32>) -> HashMap<u32, LiveProc> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let mut list: Vec<u32> = pids.iter().copied().collect();
    list.sort_unstable();
    let arg = list
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let Ok(out) = Command::new("ps")
        .args(["-o", "pid=,tty=,stat=,comm=", "-p", &arg])
        .output()
    else {
        return HashMap::new();
    };
    parse_ps_output(&String::from_utf8_lossy(&out.stdout))
}

fn is_any_antigravity_app_running() -> bool {
    let Ok(out) = Command::new("ps").args(["-axo", "comm="]).output() else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .any(is_app_comm)
}

fn filter_with_state(
    sessions: Vec<Value>,
    procs: &HashMap<u32, LiveProc>,
    app_running: Option<bool>,
    check_procs: bool,
    tracker: &mut AppAckTracker,
    now_sec: i64,
    idle_timeout_secs: i64,
) -> Vec<Value> {
    sessions
        .into_iter()
        .filter(|session| {
            if session["source"].as_str() != Some("antigravity") {
                return true;
            }
            if is_app_session(session) {
                if check_procs {
                    if let Some(app_pid) = session["app_pid"]
                        .as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .filter(|&p| p > 0)
                    {
                        let alive = procs
                            .get(&app_pid)
                            .is_some_and(|proc| is_app_comm(&proc.comm));
                        if !alive {
                            return false;
                        }
                    } else if session["check_app_running"] == true
                        && app_running != Some(true)
                    {
                        return false;
                    }
                }
                let sid = session["session_id"].as_str().unwrap_or("");
                let full_sid = format!("antigravity-{sid}");
                let state = session["state"].as_str().unwrap_or("idle");
                return !tracker.is_expired(
                    &full_sid,
                    state,
                    &session["since"],
                    now_sec,
                    idle_timeout_secs,
                );
            }
            if !check_procs {
                return true;
            }
            let Some(pid) = session["pid"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&p| p > 0)
            else {
                // 隔离验证注入的假会话文件不带 pid 时直接放行。
                return true;
            };
            let Some(proc) = procs.get(&pid) else {
                return false;
            };
            if !is_agy_comm(&proc.comm) {
                return false;
            }
            if let Some(tty) = session["tty"]
                .as_str()
                .filter(|t| t.starts_with("/dev/tty"))
            {
                return proc.tty.as_deref() == Some(tty);
            }
            true
        })
        .collect()
}

/// 过滤掉进程已退出（或 PID 已被复用）的 Antigravity CLI 会话，
/// 以及宿主已退出或空闲/已阅超时的 Antigravity App 会话。
pub fn filter_alive(sessions: Vec<Value>) -> Vec<Value> {
    let check_procs = std::env::var_os("RED_GREEN_DISABLE_ANTIGRAVITY_PID_CHECK").is_none();
    let mut pids = HashSet::new();
    let mut need_any_app = false;
    if check_procs {
        for s in &sessions {
            if s["source"].as_str() != Some("antigravity") {
                continue;
            }
            if is_app_session(s) {
                if let Some(p) = s["app_pid"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .filter(|&p| p > 0)
                {
                    pids.insert(p);
                } else if s["check_app_running"] == true {
                    need_any_app = true;
                }
            } else if let Some(p) = s["pid"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .filter(|&p| p > 0)
            {
                pids.insert(p);
            }
        }
    }
    let procs = if pids.is_empty() {
        HashMap::new()
    } else {
        query_live_processes(&pids)
    };
    let app_running = need_any_app.then(is_any_antigravity_app_running);
    let now_sec = now_unix_secs();
    let timeout_secs = app_idle_timeout_secs();
    let mut tracker = APP_ACK_TRACKER
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    filter_with_state(
        sessions,
        &procs,
        app_running,
        check_procs,
        &mut tracker,
        now_sec,
        timeout_secs,
    )
}

/// 校验指定 PID 是否仍是对应 tty 上处于前台交互态（非 Ctrl-Z 挂起/后台）的 Antigravity CLI 进程。
/// 用于电纸书远程回复前兜底，避免 agy 被挂起后把按键误输入到宿主 shell。
pub fn foreground_status(pid: u32, expected_tty: &str) -> ForegroundStatus {
    if std::env::var_os("RED_GREEN_DISABLE_ANTIGRAVITY_PID_CHECK").is_some() {
        return ForegroundStatus::Ready;
    }
    if pid == 0 || !expected_tty.starts_with("/dev/tty") {
        return ForegroundStatus::Gone;
    }
    let procs = query_live_processes(&HashSet::from([pid]));
    let Some(proc) = procs.get(&pid) else {
        return ForegroundStatus::Gone;
    };
    if !is_agy_comm(&proc.comm) || proc.tty.as_deref() != Some(expected_tty) {
        return ForegroundStatus::Gone;
    }
    if proc.is_foreground_running() {
        ForegroundStatus::Ready
    } else {
        ForegroundStatus::Backgrounded
    }
}

/// 校验并归一化电纸书远程回复文本：统一换行，拒绝空串、超长或任何可能突破括号粘贴的控制字符。
pub fn validate_reply_text(text: &str) -> Result<String, u16> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.trim().is_empty() || normalized.chars().count() > 8192 {
        return Err(422);
    }
    if normalized
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(422);
    }
    Ok(normalized)
}

fn bucket_duration_minutes(window: Option<&str>, id: &str) -> Option<i64> {
    match window.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "5h" => return Some(300),
        "weekly" | "7d" => return Some(10_080),
        "daily" | "24h" | "1d" => return Some(1440),
        _ => {}
    }
    let lower = id.to_ascii_lowercase();
    if lower.ends_with("-5h") {
        return Some(300);
    }
    if lower.ends_with("-weekly") || lower.ends_with("-7d") {
        return Some(10_080);
    }
    if lower.ends_with("-daily") || lower.ends_with("-24h") || lower.ends_with("-1d") {
        return Some(1440);
    }
    if let Some((_, suffix)) = lower.rsplit_once('-') {
        if let Some(h) = suffix.strip_suffix('h').and_then(|v| v.parse::<i64>().ok()) {
            return Some(h * 60);
        }
        if let Some(d) = suffix.strip_suffix('d').and_then(|v| v.parse::<i64>().ok()) {
            return Some(d * 1440);
        }
        if let Some(m) = suffix.strip_suffix('m').and_then(|v| v.parse::<i64>().ok()) {
            return Some(m);
        }
    }
    None
}

fn usage_group_meta(raw_name: &str, buckets: &[Value]) -> (String, String, u8) {
    let first_id = buckets
        .first()
        .and_then(|b| b["id"].as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let lower_name = raw_name.trim().to_ascii_lowercase();
    if first_id.starts_with("gemini-") || lower_name.starts_with("gemini") {
        return ("gemini".into(), "Gemini".into(), 0);
    }
    if first_id.starts_with("3p-")
        || lower_name.contains("claude")
        || lower_name.contains("gpt")
    {
        return ("3p".into(), "Claude / GPT".into(), 1);
    }
    let key = first_id
        .split('-')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("antigravity")
        .to_owned();
    let label = if raw_name.trim().is_empty() {
        "Antigravity".to_owned()
    } else {
        raw_name.trim().to_owned()
    };
    (key, label, 2)
}

/// 将 `agy usage --json` 输出归一化为与 `antigravity-usage.json` 一致的账号级额度组快照。
pub fn parse_agy_usage_json(raw: &str, now_sec: i64) -> Option<Value> {
    let parsed: Value = serde_json::from_str(raw.trim()).ok()?;
    if parsed["status"].as_str() != Some("SUCCESS") {
        return None;
    }
    let raw_groups = parsed["command"]["data"]["groups"].as_array()?;
    let mut grouped: Vec<(u8, String, Value)> = Vec::new();
    for g in raw_groups {
        let Some(buckets) = g["buckets"].as_array() else {
            continue;
        };
        let (prefix, label, order) = usage_group_meta(g["name"].as_str().unwrap_or(""), buckets);
        let mut windows: Vec<(i64, String, Value)> = Vec::new();
        for b in buckets {
            if b["disabled"].as_bool() == Some(true) {
                continue;
            }
            let key = b["id"].as_str().unwrap_or("primary").to_owned();
            let duration_minutes = bucket_duration_minutes(b["window"].as_str(), &key);
            let used_percentage = b["remaining_fraction"]
                .as_f64()
                .filter(|r| r.is_finite() && (0.0..=1.0).contains(r))
                .map(|r| (((1.0 - r) * 100.0) * 100.0).round() / 100.0)
                .map(|v| v.clamp(0.0, 100.0));
            let resets_at = b["reset_time"]
                .as_str()
                .and_then(parse_rfc3339_utc_secs)
                .filter(|&ts| ts > 0);
            windows.push((
                duration_minutes.unwrap_or(i64::MAX),
                key.clone(),
                json!({
                    "key": key,
                    "used_percentage": used_percentage,
                    "duration_minutes": duration_minutes,
                    "resets_at": resets_at,
                }),
            ));
        }
        if windows.is_empty() {
            continue;
        }
        windows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let rendered_windows: Vec<Value> = windows.into_iter().map(|(_, _, w)| w).collect();
        grouped.push((
            order,
            prefix.clone(),
            json!({
                "id": format!("antigravity:agy-cli:{prefix}"),
                "source": "antigravity",
                "account_id": "agy-cli",
                "label": label,
                "windows": rendered_windows,
            }),
        ));
    }
    grouped.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let groups: Vec<Value> = grouped.into_iter().map(|(_, _, g)| g).collect();
    Some(json!({
        "updated_at": now_sec,
        "account_id": "agy-cli",
        "groups": groups,
    }))
}

fn usage_updated_at(v: &Value) -> Option<i64> {
    v["updated_at"].as_i64().or_else(|| {
        v["updated_at"]
            .as_str()
            .and_then(parse_rfc3339_utc_secs)
    })
}

/// 合并 CLI 写入的 `antigravity-usage.json` 与 App 侧 `agy usage --json` 轮询快照：
/// 取更新时间较新的一份，避免双端共存或账号切换时覆盖新数据。
pub fn merge_usage_snapshots(file_usage: Value, polled_usage: Value) -> Value {
    match (file_usage.is_null(), polled_usage.is_null()) {
        (true, true) => Value::Null,
        (false, true) => file_usage,
        (true, false) => polled_usage,
        (false, false) => {
            let f_ts = usage_updated_at(&file_usage).unwrap_or(i64::MIN);
            let p_ts = usage_updated_at(&polled_usage).unwrap_or(i64::MIN);
            if p_ts > f_ts {
                polled_usage
            } else {
                file_usage
            }
        }
    }
}

pub fn find_agy_bin() -> Option<PathBuf> {
    if let Some(custom) = std::env::var_os("RED_GREEN_AGY_BIN") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".local/bin/agy"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/agy"));
    candidates.push(PathBuf::from("/usr/local/bin/agy"));
    for path in candidates {
        if path.is_file() {
            return Some(path);
        }
    }
    if Command::new("agy")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Some(PathBuf::from("agy"));
    }
    None
}

pub fn poll_agy_usage(now_sec: i64) -> Option<Value> {
    let bin = find_agy_bin()?;
    let out = Command::new(bin).args(["usage", "--json"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_agy_usage_json(&String::from_utf8_lossy(&out.stdout), now_sec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_rfc3339_utc_and_offset_timestamps() {
        assert_eq!(parse_rfc3339_utc_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_utc_secs("2026-12-11T07:21:44Z"),
            Some(1_796_973_704)
        );
        assert_eq!(
            parse_rfc3339_utc_secs("2026-12-11T07:21:44.918Z"),
            Some(1_796_973_704)
        );
        assert_eq!(
            parse_rfc3339_utc_secs("2026-12-11T15:21:44+08:00"),
            Some(1_796_973_704)
        );
        assert_eq!(parse_rfc3339_utc_secs("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(parse_rfc3339_utc_secs("2025-02-29T00:00:00Z"), None);
        assert_eq!(parse_rfc3339_utc_secs("not-a-time"), None);
    }

    #[test]
    fn parses_macos_ps_rows_including_multiple_spaces_and_paths_with_spaces() {
        let raw = "  2886   ttys000   S+   /Users/y9g/.local/bin/agy\n  3000   ttys001   T    /Users/y9g/.local/bin/agy\n  9999   ??        Ss   /Applications/Antigravity.app/Contents/MacOS/Antigravity\n";
        let parsed = parse_ps_output(raw);
        assert_eq!(
            parsed.get(&2886),
            Some(&LiveProc {
                tty: Some("/dev/ttys000".into()),
                stat: "S+".into(),
                comm: "/Users/y9g/.local/bin/agy".into(),
            })
        );
        assert!(parsed.get(&2886).unwrap().is_foreground_running());
        assert!(!parsed.get(&3000).unwrap().is_foreground_running());
        assert!(is_app_comm(&parsed.get(&9999).unwrap().comm));
    }

    #[test]
    fn filters_dead_reused_and_mismatched_tty_while_keeping_injected_and_other_sources() {
        let procs = HashMap::from([
            (
                100,
                LiveProc {
                    tty: Some("/dev/ttys001".into()),
                    stat: "S+".into(),
                    comm: "agy".into(),
                },
            ),
            (
                200,
                LiveProc {
                    tty: Some("/dev/ttys002".into()),
                    stat: "S+".into(),
                    comm: "/bin/zsh".into(),
                },
            ),
            (
                300,
                LiveProc {
                    tty: Some("/dev/ttys009".into()),
                    stat: "S+".into(),
                    comm: "/Users/y9g/.local/bin/agy".into(),
                },
            ),
            (
                6653,
                LiveProc {
                    tty: None,
                    stat: "S".into(),
                    comm: "/Applications/Antigravity.app/Contents/MacOS/Antigravity".into(),
                },
            ),
        ]);
        let sessions = vec![
            json!({"session_id":"c1","state":"running"}),
            json!({"session_id":"vfy","source":"antigravity","state":"awaiting","tty":"/dev/ttys099"}),
            json!({"session_id":"pid-100","source":"antigravity","pid":100,"tty":"/dev/ttys001"}),
            json!({"session_id":"pid-200","source":"antigravity","pid":200,"tty":"/dev/ttys002"}),
            json!({"session_id":"pid-300","source":"antigravity","pid":300,"tty":"/dev/ttys003"}),
            json!({"session_id":"pid-404","source":"antigravity","pid":404,"tty":"/dev/ttys004"}),
            json!({"session_id":"app-live","source":"antigravity","client":"app","app_pid":6653,"state":"running","since":"2026-12-11T07:00:00Z"}),
            json!({"session_id":"app-dead","source":"antigravity","client":"app","app_pid":9999,"state":"running","since":"2026-12-11T07:00:00Z"}),
            json!({"session_id":"app-injected","source":"antigravity","client":"app","state":"completed","since":"2026-12-11T06:00:00Z"}),
        ];
        let mut tracker = AppAckTracker::default();
        let now = parse_rfc3339_utc_secs("2026-12-11T07:30:00Z").unwrap();
        let kept: Vec<_> = filter_with_state(sessions, &procs, Some(true), true, &mut tracker, now, 1200)
            .into_iter()
            .map(|s| s["session_id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kept, ["c1", "vfy", "pid-100", "app-live", "app-injected"]);
    }

    #[test]
    fn app_sessions_expire_only_when_raw_idle_or_acked_without_resurrection() {
        let mut tracker = AppAckTracker::default();
        let t0 = parse_rfc3339_utc_secs("2026-12-11T07:00:00Z").unwrap();
        let idle_old = json!({"session_id":"app-idle","source":"antigravity","client":"app","state":"idle","since":"2026-12-11T07:00:00Z"});
        let completed = json!({"session_id":"app-done","source":"antigravity","client":"app","state":"completed","since":"2026-12-11T07:00:00Z"});
        let your_turn = json!({"session_id":"app-turn","source":"antigravity","client":"app","state":"your_turn","since":"2026-12-11T07:00:00Z"});
        let awaiting = json!({"session_id":"app-wait","source":"antigravity","client":"app","state":"awaiting","since":"2026-12-11T07:00:00Z"});

        // 25 分钟后：raw idle 离场；未已阅 completed、your_turn、awaiting 全部保留
        let t25 = t0 + 25 * 60;
        let kept: Vec<_> = filter_with_state(
            vec![idle_old, completed.clone(), your_turn.clone(), awaiting.clone()],
            &HashMap::new(),
            None,
            false,
            &mut tracker,
            t25,
            20 * 60,
        )
        .into_iter()
        .map(|s| s["session_id"].as_str().unwrap().to_owned())
        .collect();
        assert_eq!(kept, ["app-done", "app-turn", "app-wait"]);

        // t25 时用户切回 App 触发已阅：t25+10m 仍在，t25+20m 离场
        tracker.record_acknowledged(
            &HashMap::from([("antigravity-app-done".into(), json!("2026-12-11T07:00:00Z"))]),
            t25,
        );
        assert_eq!(
            filter_with_state(vec![completed.clone()], &HashMap::new(), None, false, &mut tracker, t25 + 10 * 60, 20 * 60).len(),
            1
        );
        assert_eq!(
            filter_with_state(vec![completed.clone()], &HashMap::new(), None, false, &mut tracker, t25 + 20 * 60, 20 * 60).len(),
            0
        );
        // 即使 manager 清理宠物后发来空 acknowledged，同一 since 也不复活
        tracker.record_acknowledged(&HashMap::new(), t25 + 21 * 60);
        assert_eq!(
            filter_with_state(vec![completed], &HashMap::new(), None, false, &mut tracker, t25 + 21 * 60, 20 * 60).len(),
            0
        );
        // 新回合改变 since 后立刻复活
        let revived = json!({"session_id":"app-done","source":"antigravity","client":"app","state":"running","since":"2026-12-11T08:00:00Z"});
        assert_eq!(
            filter_with_state(vec![revived], &HashMap::new(), None, false, &mut tracker, t25 + 22 * 60, 20 * 60).len(),
            1
        );
    }

    #[test]
    fn parses_agy_usage_json_and_merges_by_freshness() {
        let raw = r#"{
            "status":"SUCCESS",
            "command":{
                "name":"usage",
                "data":{
                    "groups":[
                        {
                            "name":"Claude and GPT models",
                            "buckets":[
                                {"id":"3p-weekly","window":"weekly","remaining_fraction":1},
                                {"id":"3p-5h","window":"5h","remaining_fraction":1}
                            ]
                        },
                        {
                            "name":"Gemini Models",
                            "buckets":[
                                {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.404448,"reset_time":"2026-12-13T02:30:54Z"},
                                {"id":"gemini-5h","window":"5h","remaining_fraction":0.848259,"reset_time":"2026-12-11T07:21:44Z"}
                            ]
                        }
                    ]
                }
            }
        }"#;
        let parsed = parse_agy_usage_json(raw, 1_796_970_000).unwrap();
        assert_eq!(parsed["groups"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["groups"][0]["label"], "Gemini");
        assert_eq!(parsed["groups"][0]["windows"][0]["key"], "gemini-5h");
        assert_eq!(parsed["groups"][0]["windows"][0]["used_percentage"], 15.17);
        assert_eq!(parsed["groups"][0]["windows"][0]["duration_minutes"], 300);
        assert_eq!(
            parsed["groups"][0]["windows"][0]["resets_at"],
            parse_rfc3339_utc_secs("2026-12-11T07:21:44Z").unwrap()
        );
        assert_eq!(parsed["groups"][1]["label"], "Claude / GPT");
        assert_eq!(parsed["groups"][1]["windows"][0]["key"], "3p-5h");
        assert_eq!(parsed["groups"][1]["windows"][0]["used_percentage"], 0.0);
        assert!(parsed["groups"][1]["windows"][0]["resets_at"].is_null());

        let older = json!({"updated_at": 100, "groups": [{"id": "old"}]});
        let newer = json!({"updated_at": 200, "groups": [{"id": "new"}]});
        assert_eq!(merge_usage_snapshots(older.clone(), newer.clone()), newer);
        assert_eq!(merge_usage_snapshots(newer.clone(), older), newer);
        assert_eq!(merge_usage_snapshots(Value::Null, newer.clone()), newer);
    }

    #[test]
    fn validates_reply_text_and_rejects_terminal_control_characters() {
        assert_eq!(
            validate_reply_text("第一行\r\n第二行\t继续").as_deref(),
            Ok("第一行\n第二行\t继续")
        );
        assert_eq!(validate_reply_text("   \n\t "), Err(422));
        assert_eq!(validate_reply_text("hi\x1b[201~bad"), Err(422));
        assert_eq!(validate_reply_text("hi\x03"), Err(422));
        assert_eq!(validate_reply_text("hi\x04"), Err(422));
        assert_eq!(validate_reply_text(&"a".repeat(8193)), Err(422));
    }
}
