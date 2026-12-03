use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

pub fn bindings(
    rows: &[(String, String)],
    live_ttys: &HashSet<String>,
) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for (tty, title) in rows {
        if !live_ttys.contains(tty) {
            continue;
        }
        if let Some(id) = title_hint(title) {
            found
                .entry(id)
                .and_modify(|old: &mut String| {
                    if tty < old {
                        *old = tty.clone();
                    }
                })
                .or_insert_with(|| tty.clone());
        }
    }
    found
}

fn uuid_prefix(s: &str) -> bool {
    s.bytes().enumerate().all(|(i, b)| {
        if [8, 13, 18, 23].contains(&i) {
            b == b'-'
        } else {
            b.is_ascii_hexdigit()
        }
    })
}

pub fn is_thread_id(id: &str) -> bool {
    id.len() == 36 && uuid_prefix(id)
}

// 0.162.1 原生标题将 thread-id 截成 29 字符 + "..."。
// 这里只收集提示；必须与所有已加载 ID 唯一匹配后才能绑定。
pub fn title_hint(title: &str) -> Option<String> {
    let mut ids = title
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
        .filter_map(|s| {
            if is_thread_id(s) {
                Some(s)
            } else {
                s.strip_suffix("...")
                    .filter(|p| p.len() == 29 && uuid_prefix(p))
            }
        });
    let first = ids.next()?.to_ascii_lowercase();
    // thread-title 未命名时也会显示 ID；兼容同一 ID 的长短写法，优先完整值。
    ids.try_fold(first, |hint, id| {
        let id = id.to_ascii_lowercase();
        if id.starts_with(&hint) {
            Some(id)
        } else if hint.starts_with(&id) {
            Some(hint)
        } else {
            None
        }
    })
}

pub fn resolve_id(hint: &str, loaded: &[String]) -> Option<String> {
    let mut matches = loaded
        .iter()
        .filter(|id| is_thread_id(id) && id.starts_with(hint));
    let first = matches.next()?;
    matches.next().is_none().then(|| first.clone())
}

fn is_question(text: &str) -> bool {
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    let line: String = line
        .chars()
        .rev()
        .take(240)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let end = line.trim_end_matches(|c: char| c.is_whitespace() || "\"*_)）】`".contains(c));
    end.ends_with(['?', '？'])
        || [
            "请确认",
            "请选择",
            "请告诉我",
            "要不要",
            "你想",
            "你希望",
            "哪个",
            "哪种",
            "哪项",
            "哪一个",
            "哪一种",
            "哪一项",
        ]
        .iter()
        .any(|phrase| line.contains(phrase))
}

pub(crate) fn thread_title(thread: &Value) -> String {
    ["name", "preview"]
        .into_iter()
        .filter_map(|field| thread[field].as_str())
        .flat_map(str::lines)
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("未命名会话")
        .chars()
        .take(120)
        .collect()
}

pub fn session(thread: &Value, turn: Option<&Value>, tty: &str, project: &str) -> Value {
    session_with_items(thread, turn, None, tty, project)
}

fn summarize_codex_confirm(
    thread: &Value,
    turn: &Value,
    extra_items: Option<&[Value]>,
    tty: &str,
) -> Value {
    let flags: Vec<&str> = thread["status"]["activeFlags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let is_user_input = flags.iter().any(|f| *f == "waitingOnUserInput");
    let turn_id = turn["id"].as_str().unwrap_or("new");
    let items_slice = extra_items
        .filter(|a| !a.is_empty())
        .or_else(|| turn["items"].as_array().map(Vec::as_slice))
        .unwrap_or(&[]);

    // 优先定位正在进行中的审批/提问条目（commandExecution / fileChange / mcpToolCall / dynamicToolCall / agentMessage.questions）。
    let target = items_slice
        .iter()
        .rev()
        .find(|i| {
            matches!(
                i["type"].as_str(),
                Some("commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall")
            ) && i["status"].as_str() == Some("inProgress")
        })
        .or_else(|| {
            items_slice.iter().rev().find(|i| {
                i["type"] == "agentMessage"
                    && i["questions"].as_array().is_some_and(|q| !q.is_empty())
            })
        })
        .or_else(|| {
            items_slice.iter().rev().find(|i| {
                matches!(
                    i["type"].as_str(),
                    Some("commandExecution" | "fileChange" | "mcpToolCall" | "dynamicToolCall")
                )
            })
        });

    let (item_id, title, body) = match target.and_then(|i| i["type"].as_str().map(|t| (t, i))) {
        Some(("commandExecution", item)) => {
            let cmd = item["command"].as_str().unwrap_or("").trim();
            let cwd = item["cwd"].as_str().unwrap_or("").trim();
            let body = if !cmd.is_empty() && !cwd.is_empty() {
                format!("{cmd}\n目录：{cwd}")
            } else if !cmd.is_empty() {
                cmd.to_owned()
            } else {
                "等待确认执行命令".to_owned()
            };
            (
                item["id"].as_str().unwrap_or("cmd"),
                "执行命令".to_owned(),
                body,
            )
        }
        Some(("fileChange", item)) => {
            let paths: Vec<&str> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["path"].as_str())
                .take(5)
                .collect();
            let body = if paths.is_empty() {
                "等待确认修改文件".to_owned()
            } else {
                paths.join("\n")
            };
            (
                item["id"].as_str().unwrap_or("patch"),
                "修改文件".to_owned(),
                body,
            )
        }
        Some(("mcpToolCall", item)) => {
            let server = item["server"].as_str().unwrap_or("MCP");
            let tool = item["tool"].as_str().unwrap_or("工具");
            let args = if item["arguments"].is_null() {
                String::new()
            } else {
                item["arguments"].to_string()
            };
            let body = if args.is_empty() {
                format!("{server}.{tool}")
            } else {
                format!("{server}.{tool}\n{args}")
            };
            (
                item["id"].as_str().unwrap_or("mcp"),
                format!("工具调用 · {tool}"),
                body,
            )
        }
        Some(("dynamicToolCall", item)) => {
            let tool = item["tool"].as_str().unwrap_or("工具");
            let args = if item["arguments"].is_null() {
                String::new()
            } else {
                item["arguments"].to_string()
            };
            let body = if args.is_empty() {
                tool.to_owned()
            } else {
                format!("{tool}\n{args}")
            };
            (
                item["id"].as_str().unwrap_or("tool"),
                format!("工具调用 · {tool}"),
                body,
            )
        }
        Some(("agentMessage", item)) => {
            let qs: Vec<String> = item["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|q| {
                    let prompt = q["question"].as_str().or_else(|| q["prompt"].as_str())?;
                    let opts: Vec<&str> = q["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|o| o["label"].as_str().or_else(|| o.as_str()))
                        .take(4)
                        .collect();
                    if opts.is_empty() {
                        Some(prompt.to_owned())
                    } else {
                        Some(format!("{prompt}\n{}", opts.join(" / ")))
                    }
                })
                .collect();
            let body = if qs.is_empty() {
                item["text"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("等待用户输入")
                    .to_owned()
            } else {
                qs.join("\n")
            };
            (
                item["id"].as_str().unwrap_or("ask"),
                "需要回答问题".to_owned(),
                body,
            )
        }
        _ => (
            "wait",
            if is_user_input {
                "需要回答问题".to_owned()
            } else {
                "权限审批".to_owned()
            },
            if is_user_input {
                "Codex 正在等待你的输入，请切回终端查看".to_owned()
            } else {
                "Codex 正在等待你的审批，请切回终端查看".to_owned()
            },
        ),
    };

    json!({
        "id": format!("codex-{turn_id}-{item_id}"),
        "kind": "focus",
        "title": title,
        "body": body,
        "can_focus": !tty.is_empty(),
    })
}

pub fn session_with_items(
    thread: &Value,
    turn: Option<&Value>,
    extra_items: Option<&[Value]>,
    tty: &str,
    project: &str,
) -> Value {
    let Some(id) = thread["id"].as_str().filter(|id| is_thread_id(id)) else {
        return Value::Null;
    };
    if !thread["parentThreadId"].is_null() || thread["source"].is_object() {
        return Value::Null;
    }
    let empty = Value::Null;
    let reader_has_turn = turn.is_some();
    let turn = turn.unwrap_or(&empty);
    let text = turn["items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .rev()
                .find(|i| i["type"] == "agentMessage" && i["phase"] != "commentary")
        })
        .and_then(|i| i["text"].as_str())
        .unwrap_or("");
    let state = match thread["status"]["type"].as_str() {
        Some("active") => {
            if thread["status"]["activeFlags"]
                .as_array()
                .is_some_and(|flags| {
                    flags
                        .iter()
                        .any(|f| f == "waitingOnApproval" || f == "waitingOnUserInput")
                })
            {
                "awaiting"
            } else {
                "running"
            }
        }
        Some("systemError") => "aborted",
        Some("idle") => match turn["status"].as_str() {
            Some("failed") => "aborted",
            Some("completed") if is_question(text) => "your_turn",
            Some("completed") => "completed",
            _ => "idle",
        },
        _ => return Value::Null,
    };
    let detail = if state == "aborted" {
        turn["error"]["message"].as_str().unwrap_or(text)
    } else {
        text
    };
    let detail: String = if state == "your_turn" {
        detail
            .chars()
            .rev()
            .take(300)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    } else {
        detail.chars().take(300).collect()
    };
    let mut out = json!({"session_id":format!("codex-{id}"), "source":"codex", "state":state,
        "cwd":thread["cwd"], "project":project, "title":thread_title(thread), "tty":tty, "detail":detail,
        "since":format!("{}:{state}:{}",turn["id"].as_str().unwrap_or("new"),turn["completedAt"]),
        "event":"app-server","reader_has_turn":reader_has_turn});
    if state == "awaiting" {
        out["confirm"] = summarize_codex_confirm(thread, turn, extra_items, tty);
    }
    out
}

pub fn usage(raw: &Value, now: u64) -> Value {
    let account = raw["accountId"].as_str().unwrap_or("current");
    let fallback;
    let buckets = if let Some(map) = raw["rateLimitsByLimitId"].as_object() {
        map
    } else {
        fallback = serde_json::Map::from_iter([("codex".into(), raw["rateLimits"].clone())]);
        &fallback
    };
    let mut groups = Vec::new();
    for (id, bucket) in buckets {
        if !bucket.is_object() {
            continue;
        }
        let mut windows = Vec::new();
        for key in ["primary", "secondary"] {
            let w = &bucket[key];
            // 首窗口保留占位；第二窗口未提供时不虚构一个窗口。
            if key == "secondary" && w.is_null() {
                continue;
            }
            let pct = w["usedPercent"]
                .as_f64()
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v));
            windows.push(json!({"key":key,"used_percentage":pct,
                "duration_minutes":w["windowDurationMins"].as_u64(), "resets_at":w["resetsAt"].as_u64()}));
        }
        if !windows.is_empty() {
            groups.push(json!({"id":format!("codex:{account}:{id}"), "source":"codex", "account_id":account,
                "label":if id == "codex" { "Codex" } else { bucket["limitName"].as_str().unwrap_or(id) },
                "windows":windows}));
        }
    }
    groups.sort_by_key(|g| {
        (
            !g["id"].as_str().unwrap_or("").ends_with(":codex"),
            g["id"].as_str().unwrap_or("").to_owned(),
        )
    });
    json!({"groups":groups,"updated_at":now})
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "019a1234-1234-7123-8123-123456789abc";

    #[test]
    fn binds_only_a_complete_unambiguous_thread_id() {
        assert_eq!(
            title_hint(&format!("{ID} | Working | repo")),
            Some(ID.into())
        );
        assert_eq!(title_hint("repo | Working"), None);
        assert_eq!(title_hint(&format!("{ID}0")), None);
        assert_eq!(
            title_hint(&format!("{ID} 019a1234-1234-7123-8123-123456789abd")),
            None
        );
    }

    #[test]
    fn native_short_title_requires_one_loaded_id_and_rejects_collisions() {
        let short = format!("{}...", &ID[..29]);
        assert_eq!(title_hint(&short), Some(ID[..29].into()));
        assert_eq!(resolve_id(&ID[..29], &[ID.into()]), Some(ID.into()));
        let collision = "019a1234-1234-7123-8123-123456789abd";
        assert_eq!(resolve_id(&ID[..29], &[ID.into(), collision.into()]), None);
        assert_eq!(resolve_id(&ID[..29], &[]), None);
        assert_eq!(title_hint("019a1234..."), None);
    }

    #[test]
    fn short_id_and_unnamed_thread_title_bind_the_same_session() {
        // 0.165.0 的 thread-title 在未命名会话中回退为完整 ID。
        let title =
            "01a18245-da4e-7490-b133-364a0... | red-green | 01a18245-da4e-7490-b133-364a0597d263";
        assert_eq!(
            title_hint(title),
            Some("01a18245-da4e-7490-b133-364a0597d263".into())
        );
        assert_eq!(
            title_hint("01a18245-da4e-7490-b133-364a0597d263 | 01A18245-DA4E-7490-B133-364A0..."),
            Some("01a18245-da4e-7490-b133-364a0597d263".into())
        );
    }

    #[test]
    fn compatible_prefix_does_not_hide_conflicting_full_ids() {
        assert_eq!(
            title_hint("01a18245-da4e-7490-b133-364a0... | 01a18245-da4e-7490-b133-364a0597d263 | 01a18245-da4e-7490-b133-364a0597d264"),
            None
        );
        assert_eq!(
            title_hint("01a18245-da4e-7490-b133-364a1... | 01a18245-da4e-7490-b133-364a0597d263"),
            None
        );
    }

    #[test]
    fn bindings_drop_dead_processes_and_keep_same_directory_sessions_distinct() {
        let other = "019a1234-1234-7123-8123-123456789abd";
        let rows = vec![
            ("/dev/ttys001".into(), format!("{ID} | repo")),
            ("/dev/ttys002".into(), format!("{other} | repo")),
            ("/dev/ttys003".into(), format!("{ID} | stale")),
        ];
        let live = std::collections::HashSet::from(["/dev/ttys001".into(), "/dev/ttys002".into()]);
        let found = bindings(&rows, &live);
        assert_eq!(found.len(), 2);
        assert_eq!(found[ID], "/dev/ttys001");
        assert_eq!(found[other], "/dev/ttys002");
        assert!(bindings(&rows, &Default::default()).is_empty());
    }

    fn thread(status: serde_json::Value) -> serde_json::Value {
        json!({"id": ID, "cwd":"/tmp/project/subdir", "status":status, "source":"cli"})
    }

    #[test]
    fn snapshot_title_uses_the_thread_name_then_the_first_preview_line() {
        let mut t = thread(json!({"type":"idle"}));
        assert_eq!(session(&t, None, "", "project")["title"], "未命名会话");
        t["name"] = json!("  ");
        t["preview"] = json!("\n  初始问题  \n不应出现在标题中");
        assert_eq!(session(&t, None, "", "project")["title"], "初始问题");
        t["name"] = json!("显示名称");
        assert_eq!(session(&t, None, "", "project")["title"], "显示名称");
    }

    #[test]
    fn active_waits_are_awaiting_and_do_not_use_old_completed_turn() {
        let old = json!({"id":"old", "status":"completed", "items":[]});
        for flag in ["waitingOnApproval", "waitingOnUserInput"] {
            let t = thread(json!({"type":"active", "activeFlags":[flag]}));
            assert_eq!(
                session(&t, Some(&old), "/dev/ttys001", "project")["state"],
                "awaiting"
            );
        }
        let t = thread(json!({"type":"active", "activeFlags":[]}));
        assert_eq!(
            session(&t, Some(&old), "/dev/ttys001", "project")["state"],
            "running"
        );
    }

    #[test]
    fn terminal_turn_status_and_final_line_drive_state() {
        let t = thread(json!({"type":"idle"}));
        for (status, text, want) in [
            ("completed", "正文有问题？\n已经完成。", "completed"),
            ("completed", "已经检查。\n要继续吗？**", "your_turn"),
            ("completed", "请确认下一步。", "your_turn"),
            ("failed", "", "aborted"),
            ("interrupted", "", "idle"),
        ] {
            let turn = json!({"id":"turn-1","status":status,"completedAt":12,"items":[{"type":"agentMessage","text":text}]});
            let s = session(&t, Some(&turn), "/dev/ttys001", "project");
            assert_eq!(s["state"], want, "{status}: {text}");
            assert_eq!(s["session_id"], format!("codex-{ID}"));
            assert_eq!(s["project"], "project");
            assert_eq!(s["tty"], "/dev/ttys001");
            assert_eq!(
                s["since"],
                session(&t, Some(&turn), "/dev/ttys001", "project")["since"]
            );
        }
    }

    #[test]
    fn new_session_idle_and_subagents_or_unloaded_are_absent() {
        assert_eq!(
            session(
                &thread(json!({"type":"idle"})),
                None,
                "/dev/ttys001",
                "project"
            )["state"],
            "idle"
        );
        assert!(session(
            &thread(json!({"type":"notLoaded"})),
            None,
            "/dev/ttys001",
            "project"
        )
        .is_null());
        let mut t = thread(json!({"type":"active","activeFlags":[]}));
        t["parentThreadId"] = json!(ID);
        assert!(session(&t, None, "/dev/ttys001", "project").is_null());
    }

    #[test]
    fn quota_keeps_account_and_buckets_with_actual_window_lengths() {
        let raw = json!({"accountId":"acct-a","rateLimits":{"primary":{"usedPercent":99}},"rateLimitsByLimitId":{
            "codex":{"primary":{"usedPercent":23,"windowDurationMins":300,"resetsAt":200},"secondary":{"usedPercent":41,"windowDurationMins":10080,"resetsAt":300}},
            "other":{"limitName":"Other","primary":{"usedPercent":7,"windowDurationMins":60,"resetsAt":210}}
        }});
        let u = usage(&raw, 100);
        assert_eq!(u["groups"].as_array().unwrap().len(), 2);
        assert_eq!(u["groups"][0]["account_id"], "acct-a");
        assert_eq!(
            u["groups"][0]["windows"][0]["used_percentage"].as_f64(),
            Some(23.0)
        );
        assert_eq!(u["groups"][1]["windows"][0]["duration_minutes"], 60);
        assert_eq!(u["updated_at"], 100);
    }

    #[test]
    fn missing_or_invalid_quota_stays_unknown() {
        let raw = json!({"rateLimits":{"primary":{"usedPercent":-2},"secondary":null}});
        let data = usage(&raw, 100);
        assert_eq!(data["groups"].as_array().unwrap().len(), 1);
        assert!(data["groups"][0]["windows"][0]["used_percentage"].is_null());
        assert!(usage(&json!({}), 100)["groups"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn missing_primary_does_not_move_secondary_into_primary_ring() {
        let raw = json!({"rateLimits":{"secondary":{"usedPercent":45,"windowDurationMins":10080,"resetsAt":1200}}});
        let data = usage(&raw, 1000);
        assert!(data["groups"][0]["windows"][0]["used_percentage"].is_null());
        assert_eq!(data["groups"][0]["windows"][1]["key"], "secondary");
    }

    #[test]
    fn awaiting_session_summarizes_in_progress_command_and_file_change() {
        let thread = json!({
            "id": ID,
            "cwd": "/tmp/repo",
            "status": {"type": "active", "activeFlags": ["waitingOnApproval"]}
        });
        let turn = json!({"id": "turn-1", "status": "inProgress", "items": []});
        let items = vec![json!({
            "id": "item-cmd-1",
            "type": "commandExecution",
            "status": "inProgress",
            "command": "rm -rf target/tmp",
            "cwd": "/tmp/repo"
        })];
        let s = session_with_items(&thread, Some(&turn), Some(&items), "/dev/ttys009", "repo");
        assert_eq!(s["state"], "awaiting");
        assert_eq!(s["confirm"]["kind"], "focus");
        assert_eq!(s["confirm"]["title"], "执行命令");
        assert!(s["confirm"]["body"]
            .as_str()
            .unwrap()
            .contains("rm -rf target/tmp"));
        assert_eq!(s["confirm"]["can_focus"], true);

        let patch_items = vec![json!({
            "id": "item-patch-1",
            "type": "fileChange",
            "status": "inProgress",
            "changes": [{"path": "src/main.rs"}, {"path": "Cargo.toml"}]
        })];
        let s2 = session_with_items(
            &thread,
            Some(&turn),
            Some(&patch_items),
            "/dev/ttys009",
            "repo",
        );
        assert_eq!(s2["confirm"]["title"], "修改文件");
        assert_eq!(s2["confirm"]["body"], "src/main.rs\nCargo.toml");
    }
}
