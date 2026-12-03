use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_REQ_BYTES: usize = 16_384;
const SOCKET_NAME: &str = ".confirm.sock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmReply {
    Allow,
    Deny,
    Select(usize),
    Passthrough,
}

impl ConfirmReply {
    fn as_json(&self) -> Value {
        match self {
            ConfirmReply::Allow => json!({ "action": "allow" }),
            ConfirmReply::Deny => json!({ "action": "deny" }),
            ConfirmReply::Select(idx) => json!({ "action": "select", "option_index": idx }),
            ConfirmReply::Passthrough => json!({ "action": "passthrough" }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveOutcome {
    Resolved,
    NotFound,
}

struct LiveConfirm {
    confirm_id: String,
    session_id: String,
    source: String,
    project: String,
    tty: String,
    cwd: String,
    title: String,
    body: String,
    allow_label: String,
    deny_label: String,
    since: String,
    was_foreground: bool,
    responder: mpsc::Sender<ConfirmReply>,
}

impl LiveConfirm {
    fn confirm_value(&self) -> Value {
        json!({
            "id": self.confirm_id,
            "kind": "binary",
            "title": self.title,
            "body": self.body,
            "allow_label": self.allow_label,
            "deny_label": self.deny_label,
            "can_focus": !self.tty.is_empty(),
        })
    }
}

struct Inner {
    device_active: AtomicBool,
    frontmost_tty: Mutex<Option<String>>,
    pending: Mutex<HashMap<String, LiveConfirm>>, // keyed by full sid ("claude-<session_id>")
    seq: AtomicU64,
    on_change: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub struct ConfirmHub {
    inner: Arc<Inner>,
}

impl ConfirmHub {
    pub fn new(on_change: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Inner {
                device_active: AtomicBool::new(false),
                frontmost_tty: Mutex::new(None),
                pending: Mutex::new(HashMap::new()),
                seq: AtomicU64::new(1),
                on_change: Box::new(on_change),
            }),
        }
    }

    pub fn socket_path(status_dir: &Path) -> PathBuf {
        status_dir.join(SOCKET_NAME)
    }

    pub fn start_listener(&self, status_dir: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(status_dir).map_err(|e| e.to_string())?;
        let sock = Self::socket_path(status_dir);
        if sock.exists() {
            let _ = std::fs::remove_file(&sock);
        }
        let listener = UnixListener::bind(&sock).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| e.to_string())?;
        let hub = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let hub = hub.clone();
                std::thread::spawn(move || hub.handle_client(stream));
            }
        });
        Ok(sock)
    }

    #[cfg(test)]
    pub(crate) fn serve_stream(&self, stream: UnixStream) {
        let hub = self.clone();
        std::thread::spawn(move || hub.handle_client(stream));
    }

    pub fn is_device_active(&self) -> bool {
        self.inner.device_active.load(Ordering::Acquire)
    }

    pub fn set_device_active(&self, active: bool) {
        let prev = self.inner.device_active.swap(active, Ordering::AcqRel);
        if prev && !active {
            let drained: Vec<LiveConfirm> = {
                let mut map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
                map.drain().map(|(_, v)| v).collect()
            };
            if !drained.is_empty() {
                for item in drained {
                    let _ = item.responder.send(ConfirmReply::Passthrough);
                }
                (self.inner.on_change)();
            }
        }
    }

    /// 当用户手动切回某会话所在终端（从未在前台变为前台）时，立即放行等待中的 hook，
    /// 让终端原生确认框立刻出现，不阻塞用户。
    pub fn on_foreground_tty(&self, tty: Option<&str>) {
        {
            let mut cur = self
                .inner
                .frontmost_tty
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *cur = tty.map(str::to_owned);
        }
        let Some(front) = tty.filter(|t| !t.is_empty()) else {
            return;
        };
        let released: Vec<LiveConfirm> = {
            let mut map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            let mut keys = Vec::new();
            for (k, v) in map.iter_mut() {
                if !v.tty.is_empty() && v.tty == front {
                    if !v.was_foreground {
                        keys.push(k.clone());
                    }
                } else {
                    v.was_foreground = false;
                }
            }
            keys.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        if !released.is_empty() {
            for item in released {
                let _ = item.responder.send(ConfirmReply::Passthrough);
            }
            (self.inner.on_change)();
        }
    }

    pub fn resolve(&self, sid: &str, confirm_id: &str, reply: ConfirmReply) -> ResolveOutcome {
        let removed = {
            let mut map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            let matches = map
                .get(sid)
                .is_some_and(|item| item.confirm_id == confirm_id);
            if matches {
                map.remove(sid)
            } else {
                None
            }
        };
        let Some(item) = removed else {
            return ResolveOutcome::NotFound;
        };
        let _ = item.responder.send(reply);
        (self.inner.on_change)();
        ResolveOutcome::Resolved
    }

    pub fn tty_for(&self, sid: &str) -> Option<String> {
        let map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
        map.get(sid)
            .map(|item| item.tty.clone())
            .filter(|t| !t.is_empty())
    }

    /// 将当前活跃的远程待确认叠加到会话列表中：
    /// 已有同会话条目时覆盖为 `awaiting` 并附加结构化 `confirm`；缺失时补充条目。
    pub fn overlay_sessions(&self, sessions: &mut Vec<Value>) {
        let map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
        if map.is_empty() {
            return;
        }
        for (full_sid, item) in map.iter() {
            let confirm = item.confirm_value();
            let mut matched = false;
            for s in sessions.iter_mut() {
                let src = s["source"].as_str().unwrap_or("claude");
                let raw_id = s["session_id"].as_str().unwrap_or("");
                if format!("{src}-{raw_id}") == *full_sid {
                    if let Some(obj) = s.as_object_mut() {
                        obj.insert("state".into(), json!("awaiting"));
                        obj.insert("since".into(), json!(item.since));
                        obj.insert("confirm".into(), confirm.clone());
                        if obj
                            .get("tty")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .is_empty()
                            && !item.tty.is_empty()
                        {
                            obj.insert("tty".into(), json!(item.tty));
                        }
                    }
                    matched = true;
                    break;
                }
            }
            if !matched {
                sessions.push(json!({
                    "session_id": item.session_id,
                    "source": item.source,
                    "state": "awaiting",
                    "cwd": item.cwd,
                    "project": item.project,
                    "tty": item.tty,
                    "since": item.since,
                    "event": "PermissionRequest",
                    "confirm": confirm,
                }));
            }
        }
    }

    fn handle_client(&self, mut stream: UnixStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let mut line = String::new();
        {
            let mut reader = BufReader::new(&stream);
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            loop {
                match std::io::Read::read(&mut reader, &mut byte) {
                    Ok(0) => break,
                    Ok(_) => {
                        if byte[0] == b'\n' {
                            break;
                        }
                        if buf.len() < MAX_REQ_BYTES {
                            buf.push(byte[0]);
                        } else {
                            let _ = send_reply(&mut stream, &ConfirmReply::Passthrough);
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = send_reply(&mut stream, &ConfirmReply::Passthrough);
                        return;
                    }
                }
            }
            if let Ok(s) = String::from_utf8(buf) {
                line = s;
            }
        }
        if !self.is_device_active() {
            let _ = send_reply(&mut stream, &ConfirmReply::Passthrough);
            return;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            let _ = send_reply(&mut stream, &ConfirmReply::Passthrough);
            return;
        };
        let session_id = req["session_id"].as_str().unwrap_or("").trim();
        let source = req["source"].as_str().unwrap_or("claude");
        if session_id.is_empty()
            || !["claude", "codex", "antigravity"].contains(&source)
            || !session_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            let _ = send_reply(&mut stream, &ConfirmReply::Passthrough);
            return;
        }
        let full_sid = format!("{source}-{session_id}");
        let seq = self.inner.seq.fetch_add(1, Ordering::Relaxed);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or_default();
        let confirm_id = format!("c{seq:x}-{:x}", now_ms & 0xffff_ffff);
        let tty = req["tty"].as_str().unwrap_or("").to_owned();
        let was_foreground = {
            let front = self
                .inner
                .frontmost_tty
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            !tty.is_empty() && front.as_deref() == Some(tty.as_str())
        };
        let (tx, rx) = mpsc::channel();
        let entry = LiveConfirm {
            confirm_id: confirm_id.clone(),
            session_id: session_id.to_owned(),
            source: source.to_owned(),
            project: req["project"].as_str().unwrap_or("?").to_owned(),
            tty,
            cwd: req["cwd"].as_str().unwrap_or("").to_owned(),
            title: req["title"].as_str().unwrap_or("权限确认").to_owned(),
            body: req["body"].as_str().unwrap_or("需要确认操作").to_owned(),
            allow_label: req["allow_label"].as_str().unwrap_or("允许").to_owned(),
            deny_label: req["deny_label"].as_str().unwrap_or("拒绝").to_owned(),
            since: format!("confirm:{confirm_id}"),
            was_foreground,
            responder: tx,
        };
        let replaced = {
            let mut map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            if !self.is_device_active() {
                None
            } else {
                map.insert(full_sid.clone(), entry)
            }
        };
        if !self.is_device_active() {
            let _ = send_reply(&mut stream, &ConfirmReply::Passthrough);
            return;
        }
        if let Some(old) = replaced {
            let _ = old.responder.send(ConfirmReply::Passthrough);
        }
        (self.inner.on_change)();

        // 等待设备决策，同时定期探测对端（hook 被 Ctrl+C 或超时退出时立即清理）。
        let reply = loop {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(r) => break r,
                Err(mpsc::RecvTimeoutError::Disconnected) => break ConfirmReply::Passthrough,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !self.is_device_active() || peer_closed(&stream) {
                        break ConfirmReply::Passthrough;
                    }
                }
            }
        };

        let removed_self = {
            let mut map = self.inner.pending.lock().unwrap_or_else(|e| e.into_inner());
            if map
                .get(&full_sid)
                .is_some_and(|item| item.confirm_id == confirm_id)
            {
                map.remove(&full_sid);
                true
            } else {
                false
            }
        };
        if removed_self {
            (self.inner.on_change)();
        }
        let _ = send_reply(&mut stream, &reply);
    }
}

fn send_reply(stream: &mut UnixStream, reply: &ConfirmReply) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(&reply.as_json())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    stream.flush()
}

fn peer_closed(stream: &UnixStream) -> bool {
    let _ = stream.set_nonblocking(true);
    let mut buf = [0u8; 1];
    let closed = match std::io::Read::read(&mut &*stream, &mut buf) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => false,
        Err(_) => true,
    };
    let _ = stream.set_nonblocking(false);
    closed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::sync::atomic::AtomicUsize;

    fn connect_pair(hub: &ConfirmHub, req: Value) -> UnixStream {
        let (mut client, server) = UnixStream::pair().unwrap();
        hub.serve_stream(server);
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        writeln!(client, "{}", req).unwrap();
        client.flush().unwrap();
        client
    }

    fn read_resp(stream: &mut UnixStream) -> Value {
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn passthrough_immediately_when_device_inactive() {
        let hub = ConfirmHub::new(|| {});
        let mut client = connect_pair(
            &hub,
            json!({"session_id":"s1","source":"claude","project":"red-green","title":"Bash","body":"ls"}),
        );
        assert_eq!(read_resp(&mut client)["action"], "passthrough");
    }

    #[test]
    fn resolves_allow_and_overlays_session_while_pending() {
        let changes = Arc::new(AtomicUsize::new(0));
        let c2 = changes.clone();
        let hub = ConfirmHub::new(move || {
            c2.fetch_add(1, Ordering::SeqCst);
        });
        hub.set_device_active(true);

        let mut client = connect_pair(
            &hub,
            json!({"session_id":"s1","source":"claude","project":"red-green","tty":"/dev/ttys001","title":"Bash","body":"git status"}),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let confirm_id = loop {
            let mut sessions = vec![json!({"session_id":"s1","source":"claude","state":"running","project":"red-green","tty":"/dev/ttys001"})];
            hub.overlay_sessions(&mut sessions);
            if let Some(id) = sessions[0]["confirm"]["id"].as_str() {
                assert_eq!(sessions[0]["state"], "awaiting");
                assert_eq!(sessions[0]["confirm"]["kind"], "binary");
                assert_eq!(sessions[0]["confirm"]["title"], "Bash");
                assert_eq!(sessions[0]["confirm"]["body"], "git status");
                break id.to_owned();
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        };

        // 过期/错误的 confirm_id 必须被拒绝
        assert_eq!(
            hub.resolve("claude-s1", "wrong-id", ConfirmReply::Deny),
            ResolveOutcome::NotFound
        );
        assert_eq!(
            hub.resolve("claude-s1", &confirm_id, ConfirmReply::Allow),
            ResolveOutcome::Resolved
        );
        // 重复提交必须被拒绝
        assert_eq!(
            hub.resolve("claude-s1", &confirm_id, ConfirmReply::Deny),
            ResolveOutcome::NotFound
        );
        assert_eq!(read_resp(&mut client)["action"], "allow");
        assert!(changes.load(Ordering::SeqCst) >= 2);
    }

    #[test]
    fn disconnects_and_foreground_switch_release_waiting_hook() {
        let hub = ConfirmHub::new(|| {});
        hub.set_device_active(true);
        hub.on_foreground_tty(Some("/dev/ttys999"));

        // 场景 1：手动切换到该终端前台 → 立即 passthrough
        let mut c1 = connect_pair(
            &hub,
            json!({"session_id":"s1","source":"claude","project":"p","tty":"/dev/ttys001","title":"Bash","body":"echo 1"}),
        );
        std::thread::sleep(Duration::from_millis(80));
        hub.on_foreground_tty(Some("/dev/ttys001"));
        assert_eq!(read_resp(&mut c1)["action"], "passthrough");

        // 场景 2：设备断开 → 立即 passthrough
        hub.on_foreground_tty(Some("/dev/ttys999"));
        let mut c2 = connect_pair(
            &hub,
            json!({"session_id":"s2","source":"claude","project":"p","tty":"/dev/ttys002","title":"Edit","body":"a.rs"}),
        );
        std::thread::sleep(Duration::from_millis(80));
        hub.set_device_active(false);
        assert_eq!(read_resp(&mut c2)["action"], "passthrough");
    }
}
