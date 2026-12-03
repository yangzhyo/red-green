use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{hash_map::DefaultHasher, HashSet};
use std::hash::{Hash, Hasher};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pet {
    pub sid: String,
    pub slot: u32,
    pub model: Value,
}
fn default_led_enabled() -> bool {
    true
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OutputSnapshot {
    pub pets: Vec<Pet>,
    pub desktop_usage: Vec<Value>,
    pub device_usage: Vec<Value>,
    #[serde(default = "default_led_enabled")]
    pub led_enabled: bool,
}
impl Default for OutputSnapshot {
    fn default() -> Self {
        Self {
            pets: Vec::new(),
            desktop_usage: Vec::new(),
            device_usage: Vec::new(),
            led_enabled: true,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Call {
    pub sid: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAction {
    pub sid: String,
    pub confirm_id: String,
    pub decision: String,
    pub option_index: Option<usize>,
}
impl OutputSnapshot {
    pub fn wire(&self, generation: &str, version: u64) -> Result<Value, String> {
        if self.pets.len() > 32 || self.device_usage.len() > 32 {
            return Err("设备快照超过容量，保留桌面输出".into());
        }
        let mut ordered: Vec<_> = self.pets.iter().collect();
        ordered.sort_by_key(|p| p.slot);
        let mut ids = HashSet::new();
        let mut sessions = vec![];
        for p in ordered {
            let source = p.model["source"].as_str().unwrap_or("claude");
            if !["claude", "codex", "antigravity"].contains(&source) {
                return Err("未知会话来源".into());
            }
            let project = bounded(&p.model, "project", 192)?;
            let skin = bounded(&p.model, "skin", 16)?;
            if !["robot", "crab", "cat"].contains(&skin.as_str()) {
                return Err("设备不支持该皮肤".into());
            }
            let state = p.model["state"].as_str().unwrap_or("idle");
            let state = if [
                "idle",
                "running",
                "awaiting",
                "your_turn",
                "completed",
                "aborted",
            ]
            .contains(&state)
            {
                state
            } else {
                "idle"
            };
            let id = opaque_id(&p.sid);
            if !ids.insert(id.clone()) {
                return Err("重复会话身份".into());
            }
            let duplicate = self
                .pets
                .iter()
                .filter(|q| {
                    q.model["project"] == p.model["project"]
                        && q.model["source"] == p.model["source"]
                })
                .count()
                > 1;
            let name = if duplicate {
                format!("{project} #{}", p.slot + 1)
            } else {
                project
            };
            let mut entry = json!({"id":id,"slot":p.slot,"name":name,"source":source,"skin":skin,"state":state});
            if state == "awaiting" {
                if let Some(confirm) = project_confirm(&p.model) {
                    entry["confirm"] = confirm;
                }
            }
            sessions.push(entry);
        }
        let mut usage = vec![];
        for g in &self.device_usage {
            let source = bounded(g, "source", 16)?;
            if !["claude", "codex", "antigravity"].contains(&source.as_str()) {
                return Err("未知用量来源".into());
            }
            let windows = g["windows"].as_array().ok_or("缺少用量窗口")?;
            if windows.len() > 32 {
                return Err("用量窗口数量超限".into());
            }
            let mut projected = vec![];
            for w in windows {
                let percentage = w["used_percentage"]
                    .as_f64()
                    .filter(|p| (0.0..=100.0).contains(p));
                projected.push(json!({"used_percentage":percentage,"duration_label":bounded(w,"duration_label",32)?,"reset_label":bounded(w,"reset_label",48)?,"status":if percentage.is_some(){"known"}else if w["status"]=="expired"{"expired"}else{"unknown"}}));
            }
            usage.push(json!({"id":bounded(g,"id",192)?,"source":source,"label":bounded(g,"label",128)?,"updated_label":bounded(g,"updated_label",80)?,"windows":projected}));
        }
        let out = json!({"type":"snapshot","generation":generation,"version":version,"led_enabled":self.led_enabled,"sessions":sessions,"usage":usage});
        super::protocol::encode(&out)?;
        Ok(out)
    }
}
pub fn opaque_id(sid: &str) -> String {
    let mut h = DefaultHasher::new();
    sid.hash(&mut h);
    format!("s{:016x}", h.finish())
}
fn bounded(v: &Value, key: &str, max: usize) -> Result<String, String> {
    let text = v[key].as_str().unwrap_or("");
    if text.len() > max || text.chars().any(char::is_control) {
        return Err(format!("设备字段 {key} 超长或含控制字符"));
    }
    Ok(text.into())
}
fn sanitize_text(raw: &str, max_bytes: usize, allow_newline: bool) -> String {
    let mut out = String::new();
    let mut prev_space = false;
    let mut truncated = false;
    for ch in raw.chars() {
        let mapped = if ch == '\r' {
            continue;
        } else if ch == '\n' {
            if allow_newline {
                '\n'
            } else {
                ' '
            }
        } else if ch == '\t' {
            ' '
        } else if ch.is_control() {
            continue;
        } else {
            ch
        };
        if mapped == ' ' && !allow_newline {
            if prev_space || out.is_empty() {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        if out.len() + mapped.len_utf8() > max_bytes {
            truncated = true;
            break;
        }
        out.push(mapped);
    }
    let trimmed = out.trim();
    if truncated {
        let mut s = trimmed.to_owned();
        while s.len() + 3 > max_bytes && !s.is_empty() {
            s.pop();
        }
        s.push_str("...");
        s
    } else {
        trimmed.to_owned()
    }
}
pub fn normalize_confirm_id(raw: &str) -> String {
    raw.chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_' || *ch == ':')
        .take(64)
        .collect()
}
fn project_confirm(model: &Value) -> Option<Value> {
    let c = model.get("confirm")?.as_object()?;
    let raw_id = c.get("id").and_then(Value::as_str).unwrap_or("");
    let id = normalize_confirm_id(raw_id);
    if id.is_empty() {
        return None;
    }
    let kind = match c.get("kind").and_then(Value::as_str) {
        Some("binary") => "binary",
        Some("choice") => "choice",
        _ => "focus",
    };
    let title = sanitize_text(
        c.get("title").and_then(Value::as_str).unwrap_or("待确认"),
        96,
        false,
    );
    let title = if title.is_empty() {
        "待确认".to_owned()
    } else {
        title
    };
    let body = sanitize_text(
        c.get("body")
            .and_then(Value::as_str)
            .unwrap_or("请查看终端确认详情"),
        480,
        true,
    );
    let body = if body.is_empty() {
        "请查看终端确认详情".to_owned()
    } else {
        body
    };
    let can_focus = c
        .get("can_focus")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| !model["tty"].as_str().unwrap_or("").is_empty());
    let mut out = json!({
        "id": id,
        "kind": kind,
        "title": title,
        "body": body,
        "can_focus": can_focus,
    });
    if kind == "binary" {
        let allow = sanitize_text(
            c.get("allow_label").and_then(Value::as_str).unwrap_or("允许"),
            32,
            false,
        );
        let deny = sanitize_text(
            c.get("deny_label").and_then(Value::as_str).unwrap_or("拒绝"),
            32,
            false,
        );
        out["allow_label"] = json!(if allow.is_empty() { "允许" } else { &allow });
        out["deny_label"] = json!(if deny.is_empty() { "拒绝" } else { &deny });
    } else if kind == "choice" {
        let options: Vec<String> = c
            .get("options")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|s| sanitize_text(s, 64, false))
            .filter(|s| !s.is_empty())
            .take(4)
            .collect();
        if options.is_empty() {
            out["kind"] = json!("focus");
        } else {
            out["options"] = json!(options);
        }
    }
    Some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn snapshot() -> OutputSnapshot {
        OutputSnapshot {
            pets: vec![Pet {
                sid: "real-session-id".into(),
                slot: 0,
                model: json!({"source":"codex","project":"工具箱","skin":"cat","state":"awaiting","tty":"/dev/private","cwd":"/private/path","detail":"secret conversation"}),
            }],
            ..Default::default()
        }
    }
    #[test]
    fn wire_contains_display_fields_without_private_model_data() {
        let s = snapshot();
        let wire = s.wire("generation1", 1).unwrap();
        assert_eq!(wire["sessions"][0]["name"], "工具箱");
        assert_eq!(wire["sessions"][0]["state"], "awaiting");
        let text = wire.to_string();
        for forbidden in [
            "real-session-id",
            "/dev/private",
            "/private/path",
            "secret conversation",
            "tty",
            "cwd",
            "detail",
        ] {
            assert!(!text.contains(forbidden));
        }
    }
    #[test]
    fn duplicate_project_names_have_distinct_stable_identities_and_numbers() {
        let mut s = snapshot();
        let mut second = s.pets[0].clone();
        second.sid = "other-session".into();
        second.slot = 1;
        s.pets.push(second);
        let w = s.wire("g", 1).unwrap();
        assert_ne!(w["sessions"][0]["id"], w["sessions"][1]["id"]);
        assert_eq!(w["sessions"][0]["name"], "工具箱 #1");
        assert_eq!(w["sessions"][1]["name"], "工具箱 #2");
    }
    #[test]
    fn antigravity_sessions_and_usage_encode_without_private_fields() {
        let s = OutputSnapshot {
            pets: vec![Pet {
                sid: "antigravity-pid-42".into(),
                slot: 0,
                model: json!({"source":"antigravity","project":"red-green","skin":"robot","state":"running","tty":"/dev/ttys003","cwd":"/private/repo"}),
            }],
            device_usage: vec![json!({
                "id": "antigravity:u:gemini",
                "source": "antigravity",
                "label": "Gemini",
                "updated_label": "数值更新于 11/28 14:30",
                "windows": [{"used_percentage": 15.0, "duration_label": "5h", "reset_label": "11/28 16:28", "status": "known"}]
            })],
            ..Default::default()
        };
        let wire = s.wire("g", 1).unwrap();
        assert_eq!(wire["sessions"][0]["source"], "antigravity");
        assert_eq!(wire["usage"][0]["source"], "antigravity");
        assert!(!wire.to_string().contains("/private/repo"));
    }

    #[test]
    fn invalid_skin_or_oversize_payload_cannot_take_over() {
        let mut s = snapshot();
        s.pets[0].model["skin"] = json!("unknown");
        assert!(s.wire("g", 1).is_err());
        let mut s = snapshot();
        s.pets[0].model["project"] = json!("x".repeat(65536));
        assert!(s.wire("g", 1).is_err());
    }

    #[test]
    fn wire_encodes_led_enabled_and_defaults_to_true() {
        let parsed: OutputSnapshot =
            serde_json::from_value(json!({"pets":[],"desktop_usage":[],"device_usage":[]}))
                .unwrap();
        assert!(parsed.led_enabled);
        assert_eq!(parsed.wire("g", 1).unwrap()["led_enabled"], true);

        let mut off = snapshot();
        off.led_enabled = false;
        assert_eq!(off.wire("g", 2).unwrap()["led_enabled"], false);
    }

    #[test]
    fn wire_projects_sanitized_confirm_only_when_awaiting() {
        let mut s = snapshot();
        s.pets[0].model["confirm"] = json!({
            "id": "c1-abc",
            "kind": "binary",
            "title": "Bash\x07\t权限",
            "body": format!("cmd: {}\x1b[31m\nnext", "a".repeat(600)),
            "allow_label": "允许",
            "deny_label": "拒绝",
            "can_focus": true
        });
        let w = s.wire("g", 1).unwrap();
        let c = &w["sessions"][0]["confirm"];
        assert_eq!(c["id"], "c1-abc");
        assert_eq!(c["kind"], "binary");
        assert_eq!(c["title"], "Bash 权限");
        assert!(c["body"].as_str().unwrap().len() <= 480);
        assert!(c["body"].as_str().unwrap().ends_with("..."));
        assert!(!c["body"].as_str().unwrap().contains('\x1b'));
        assert_eq!(c["allow_label"], "允许");
        assert_eq!(c["deny_label"], "拒绝");

        // 离开 awaiting 后 confirm 不得再下发到设备
        s.pets[0].model["state"] = json!("running");
        let w2 = s.wire("g", 2).unwrap();
        assert!(w2["sessions"][0].get("confirm").is_none());
    }
}
