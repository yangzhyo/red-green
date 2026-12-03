#!/usr/bin/env node
// red-green: Claude Code PermissionRequest 钩子，将权限确认实时桥接到 ESP-Mosaico。
// Mosaico 未接管、应用未运行或用户切回终端时立即无输出退出 0，回退 Claude 原生终端确认框。

import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const CONNECT_TIMEOUT_MS = 250;
const WAIT_TIMEOUT_MS = 290_000;

export function statusDir() {
  return process.env.RED_GREEN_STATUS_DIR || path.join(os.homedir(), ".claude", "session-status");
}

function clip(text, maxChars) {
  if (typeof text !== "string") return "";
  const clean = text.replace(/\r/g, "").trim();
  const chars = Array.from(clean);
  if (chars.length <= maxChars) return clean;
  return `${chars.slice(0, Math.max(0, maxChars - 3)).join("")}...`;
}

export function summarizePermissionRequest(payload) {
  const tool = typeof payload?.tool_name === "string" && payload.tool_name.trim()
    ? payload.tool_name.trim()
    : "工具权限";
  const input = payload?.tool_input && typeof payload.tool_input === "object"
    ? payload.tool_input
    : {};

  if (tool === "Bash") {
    const cmd = typeof input.command === "string" ? input.command.trim() : "";
    const desc = typeof input.description === "string" ? input.description.trim() : "";
    const body = cmd && desc ? `${cmd}\n${desc}` : cmd || desc || "等待确认执行命令";
    return { title: "Bash", body: clip(body, 400) };
  }
  if (["Edit", "Write", "MultiEdit", "NotebookEdit", "Read"].includes(tool)) {
    const file = input.file_path || input.notebook_path || input.path || "";
    const body = typeof file === "string" && file.trim() ? file.trim() : `等待确认 ${tool}`;
    return { title: tool, body: clip(body, 400) };
  }
  if (tool === "WebFetch" || tool === "WebSearch") {
    const target = input.url || input.query || "";
    const body = typeof target === "string" && target.trim() ? target.trim() : `等待确认 ${tool}`;
    return { title: tool, body: clip(body, 400) };
  }

  const parts = [];
  for (const [k, v] of Object.entries(input)) {
    if (v == null || v === "") continue;
    const rendered = typeof v === "string" ? v : JSON.stringify(v);
    if (!rendered) continue;
    parts.push(`${k}: ${clip(rendered, 120)}`);
    if (parts.length >= 4) break;
  }
  return {
    title: clip(tool, 64),
    body: clip(parts.join("\n") || `等待确认 ${tool}`, 400),
  };
}

export function formatHookOutput(action) {
  if (action === "allow") {
    return JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PermissionRequest",
        decision: { behavior: "allow" },
      },
    });
  }
  if (action === "deny") {
    return JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PermissionRequest",
        decision: {
          behavior: "deny",
          message: "已在 ESP-Mosaico 上拒绝该操作。",
        },
      },
    });
  }
  return "";
}

function resolveProject(dir, sid, cwd) {
  if (sid) {
    try {
      const existing = JSON.parse(fs.readFileSync(path.join(dir, `${sid}.json`), "utf8"));
      if (existing?.project && existing.project !== "?") return existing.project;
    } catch {
      // ignore
    }
  }
  if (cwd) {
    try {
      const root = execFileSync("git", ["-C", cwd, "rev-parse", "--show-toplevel"], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
        timeout: 500,
      }).trim();
      if (root) return path.basename(root);
    } catch {
      // ignore
    }
    return path.basename(cwd) || "?";
  }
  return "?";
}

function resolveTty(dir, sid) {
  if (process.env.RED_GREEN_TTY && process.env.RED_GREEN_TTY.startsWith("/dev/tty")) {
    return process.env.RED_GREEN_TTY;
  }
  let pid = process.ppid;
  for (let i = 0; i < 8 && pid > 1; i++) {
    try {
      const out = execFileSync("ps", ["-o", "ppid=,tty=", "-p", String(pid)], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
        timeout: 300,
      }).trim();
      const [ppidStr, ttyStr] = out.split(/\s+/);
      if (ttyStr && ttyStr !== "??" && ttyStr !== "?") {
        return ttyStr.startsWith("/dev/") ? ttyStr : `/dev/${ttyStr}`;
      }
      pid = Number(ppidStr) || 0;
    } catch {
      break;
    }
  }
  if (sid) {
    try {
      const existing = JSON.parse(fs.readFileSync(path.join(dir, `${sid}.json`), "utf8"));
      if (typeof existing?.tty === "string") return existing.tty;
    } catch {
      // ignore
    }
  }
  return "";
}

export function requestDecision(sockPath, req, { connectTimeoutMs = CONNECT_TIMEOUT_MS, waitTimeoutMs = WAIT_TIMEOUT_MS } = {}) {
  return new Promise((resolve) => {
    let settled = false;
    const finish = (val) => {
      if (settled) return;
      settled = true;
      clearTimeout(connectTimer);
      clearTimeout(waitTimer);
      socket.destroy();
      resolve(val);
    };

    const socket = net.createConnection(sockPath);
    const connectTimer = setTimeout(() => finish("passthrough"), connectTimeoutMs);
    const waitTimer = setTimeout(() => finish("passthrough"), waitTimeoutMs);

    let buf = "";
    socket.on("connect", () => {
      clearTimeout(connectTimer);
      try {
        socket.write(`${JSON.stringify(req)}\n`);
      } catch {
        finish("passthrough");
      }
    });
    socket.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      const nl = buf.indexOf("\n");
      if (nl >= 0) {
        const line = buf.slice(0, nl).trim();
        try {
          const parsed = JSON.parse(line);
          finish(typeof parsed?.action === "string" ? parsed.action : "passthrough");
        } catch {
          finish("passthrough");
        }
      }
    });
    socket.on("error", () => finish("passthrough"));
    socket.on("end", () => finish("passthrough"));
    socket.on("close", () => finish("passthrough"));
  });
}

async function main() {
  let raw = "";
  try {
    raw = fs.readFileSync(0, "utf8");
  } catch {
    return;
  }
  let payload;
  try {
    payload = JSON.parse(raw);
  } catch {
    return;
  }
  const sid = typeof payload?.session_id === "string" ? payload.session_id.trim() : "";
  if (!sid || !/^[A-Za-z0-9_-]+$/.test(sid)) return;

  const dir = statusDir();
  const sockPath = path.join(dir, ".confirm.sock");
  if (!fs.existsSync(sockPath)) return;

  const cwd = typeof payload?.cwd === "string" ? payload.cwd : "";
  const { title, body } = summarizePermissionRequest(payload);
  const req = {
    session_id: sid,
    source: "claude",
    project: resolveProject(dir, sid, cwd),
    tty: resolveTty(dir, sid),
    cwd,
    title,
    body,
    allow_label: "允许",
    deny_label: "拒绝",
  };
  const action = await requestDecision(sockPath, req);
  const output = formatHookOutput(action);
  if (output) {
    process.stdout.write(`${output}\n`);
  }
}

const isMain = (() => {
  if (!process.argv[1]) return false;
  try {
    return fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
})();

if (isMain) {
  main().catch(() => {});
}
