pub mod usage;

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub use usage::{find_agy_bin, merge_usage_snapshots, parse_agy_usage_json, poll_agy_usage};

pub const APP_BUNDLE_ID: &str = "com.google.antigravity";
pub const APP_TARGET: &str = "app:com.google.antigravity";
pub const APP_SESSION_PREFIX: &str = "app-";
pub const APP_READER_PREFIX: &str = "antigravity-app-";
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
            if !is_app_reader_key(sid) {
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

struct LivenessContext<'a> {
    procs: &'a HashMap<u32, LiveProc>,
    app_running: Option<bool>,
    check_procs: bool,
    now_sec: i64,
    idle_timeout_secs: i64,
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

pub fn is_app_reader_key(key: &str) -> bool {
    key.starts_with(APP_READER_PREFIX)
}

pub fn is_app_session(session: &Value) -> bool {
    session["source"].as_str() == Some("antigravity")
        && (session["client"].as_str() == Some("app")
            || session["session_id"]
                .as_str()
                .is_some_and(|s| s.starts_with(APP_SESSION_PREFIX)))
}

fn session_pid(session: &Value, field: &str) -> Option<u32> {
    session[field]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&p| p > 0)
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
    } else if rest.len() == 6
        && matches!(rest.as_bytes()[0], b'+' | b'-')
        && rest.as_bytes()[3] == b':'
    {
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
    ctx: &LivenessContext<'_>,
    tracker: &mut AppAckTracker,
) -> Vec<Value> {
    sessions
        .into_iter()
        .filter(|session| {
            if session["source"].as_str() != Some("antigravity") {
                return true;
            }
            if is_app_session(session) {
                if ctx.check_procs {
                    if let Some(app_pid) = session_pid(session, "app_pid") {
                        let alive = ctx
                            .procs
                            .get(&app_pid)
                            .is_some_and(|proc| is_app_comm(&proc.comm));
                        if !alive {
                            return false;
                        }
                    } else if session["check_app_running"] == true && ctx.app_running != Some(true)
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
                    ctx.now_sec,
                    ctx.idle_timeout_secs,
                );
            }
            if !ctx.check_procs {
                return true;
            }
            let Some(pid) = session_pid(session, "pid") else {
                // 隔离验证注入的假会话文件不带 pid 时直接放行。
                return true;
            };
            let Some(proc) = ctx.procs.get(&pid) else {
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
                if let Some(p) = session_pid(s, "app_pid") {
                    pids.insert(p);
                } else if s["check_app_running"] == true {
                    need_any_app = true;
                }
            } else if let Some(p) = session_pid(s, "pid") {
                pids.insert(p);
            }
        }
    }
    let procs = if pids.is_empty() {
        HashMap::new()
    } else {
        query_live_processes(&pids)
    };
    let ctx = LivenessContext {
        procs: &procs,
        app_running: need_any_app.then(is_any_antigravity_app_running),
        check_procs,
        now_sec: now_unix_secs(),
        idle_timeout_secs: app_idle_timeout_secs(),
    };
    let mut tracker = APP_ACK_TRACKER
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    filter_with_state(sessions, &ctx, &mut tracker)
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
        assert_eq!(
            parse_rfc3339_utc_secs("2024-02-29T00:00:00Z"),
            Some(1_709_164_800)
        );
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
        let ctx = LivenessContext {
            procs: &procs,
            app_running: Some(true),
            check_procs: true,
            now_sec: parse_rfc3339_utc_secs("2026-12-11T07:30:00Z").unwrap(),
            idle_timeout_secs: 1200,
        };
        let kept: Vec<_> = filter_with_state(sessions, &ctx, &mut tracker)
            .into_iter()
            .map(|s| s["session_id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kept, ["c1", "vfy", "pid-100", "app-live", "app-injected"]);
    }

    #[test]
    fn app_sessions_expire_only_when_raw_idle_or_acked_without_resurrection() {
        let mut tracker = AppAckTracker::default();
        let empty = HashMap::new();
        let t0 = parse_rfc3339_utc_secs("2026-12-11T07:00:00Z").unwrap();
        let idle_old = json!({"session_id":"app-idle","source":"antigravity","client":"app","state":"idle","since":"2026-12-11T07:00:00Z"});
        let completed = json!({"session_id":"app-done","source":"antigravity","client":"app","state":"completed","since":"2026-12-11T07:00:00Z"});
        let your_turn = json!({"session_id":"app-turn","source":"antigravity","client":"app","state":"your_turn","since":"2026-12-11T07:00:00Z"});
        let awaiting = json!({"session_id":"app-wait","source":"antigravity","client":"app","state":"awaiting","since":"2026-12-11T07:00:00Z"});
        let make_ctx = |now_sec| LivenessContext {
            procs: &empty,
            app_running: None,
            check_procs: false,
            now_sec,
            idle_timeout_secs: 20 * 60,
        };

        // 25 分钟后：raw idle 离场；未已阅 completed、your_turn、awaiting 全部保留
        let t25 = t0 + 25 * 60;
        let kept: Vec<_> = filter_with_state(
            vec![
                idle_old,
                completed.clone(),
                your_turn.clone(),
                awaiting.clone(),
            ],
            &make_ctx(t25),
            &mut tracker,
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
            filter_with_state(
                vec![completed.clone()],
                &make_ctx(t25 + 10 * 60),
                &mut tracker
            )
            .len(),
            1
        );
        assert_eq!(
            filter_with_state(
                vec![completed.clone()],
                &make_ctx(t25 + 20 * 60),
                &mut tracker
            )
            .len(),
            0
        );
        // 即使 manager 清理宠物后发来空 acknowledged，同一 since 也不复活
        tracker.record_acknowledged(&HashMap::new(), t25 + 21 * 60);
        assert_eq!(
            filter_with_state(vec![completed], &make_ctx(t25 + 21 * 60), &mut tracker).len(),
            0
        );
        // 新回合改变 since 后立刻复活
        let revived = json!({"session_id":"app-done","source":"antigravity","client":"app","state":"running","since":"2026-12-11T08:00:00Z"});
        assert_eq!(
            filter_with_state(vec![revived], &make_ctx(t25 + 22 * 60), &mut tracker).len(),
            1
        );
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
