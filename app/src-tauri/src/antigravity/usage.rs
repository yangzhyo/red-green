use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::parse_rfc3339_utc_secs;

const AGY_USAGE_TIMEOUT: Duration = Duration::from_secs(15);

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

fn run_with_timeout(bin: &PathBuf, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = reader.join().ok()?;
                return status.success().then_some(text);
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
        }
    }
}

pub fn poll_agy_usage(now_sec: i64) -> Option<Value> {
    let bin = find_agy_bin()?;
    let stdout = run_with_timeout(&bin, &["usage", "--json"], AGY_USAGE_TIMEOUT)?;
    parse_agy_usage_json(&stdout, now_sec)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn run_with_timeout_kills_stalled_subprocess() {
        let sleep_bin = PathBuf::from("/bin/sleep");
        let start = Instant::now();
        let res = run_with_timeout(&sleep_bin, &["5"], Duration::from_millis(120));
        assert!(res.is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
