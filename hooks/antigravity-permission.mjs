#!/usr/bin/env node
// red-green: Antigravity CLI PreToolUse（run_command）权限桥接钩子。
// 仅对已追踪的 Antigravity CLI 交互会话且 BypassSandbox === true 的命令经 .confirm.sock 桥接到 ESP-Mosaico：
// - 设备点「允许」 -> {"decision":"auto_approve"}（跳过终端 4 选项弹窗直接执行本次命令）
// - 设备点「拒绝」 -> {"decision":"deny","reason":"..."}（直接拦截）
// - 设备点「终端」/ 切回终端 / Mosaico 未接管 / 沙箱内命令 / 非 CLI -> {"decision":"allow"}（中性透传回原生流程）

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { requestDecision } from "./claude-permission.mjs";
import {
  discoverProcessContext,
  isCliTranscriptPath,
  sliceStart,
  statusDir,
  validConversationId,
} from "./antigravity-state.mjs";

const PASSTHROUGH_JSON = JSON.stringify({ decision: "allow" });
const WAIT_TIMEOUT_MS = 290_000;

export function shouldBridgeAntigravityTool(payload, { allowAnyPath = false } = {}) {
  if (!payload || typeof payload !== "object") return false;
  if (!allowAnyPath && !isCliTranscriptPath(payload.transcriptPath, payload.artifactDirectoryPath)) {
    return false;
  }
  const tc = payload.toolCall;
  if (!tc || typeof tc !== "object") return false;
  if (String(tc.name ?? "").toLowerCase() !== "run_command") return false;
  const args = tc.args && typeof tc.args === "object" ? tc.args : {};
  return args.BypassSandbox === true;
}

export function summarizeAntigravityCommand(payload) {
  const args =
    payload?.toolCall?.args && typeof payload.toolCall.args === "object"
      ? payload.toolCall.args
      : {};
  const cmd = typeof args.CommandLine === "string" ? args.CommandLine.trim() : "";
  const summary = typeof args.toolSummary === "string" ? args.toolSummary.trim() : "";
  const body = cmd && summary ? `${cmd}\n${summary}` : cmd || summary || "等待确认执行命令";
  return {
    title: "执行命令",
    body: sliceStart(body.replace(/\r/g, ""), 400),
  };
}

export function formatAntigravityPermissionOutput(action) {
  if (action === "allow") {
    return JSON.stringify({ decision: "auto_approve" });
  }
  if (action === "deny") {
    return JSON.stringify({
      decision: "deny",
      reason: "已在 ESP-Mosaico 上拒绝该操作。",
    });
  }
  return PASSTHROUGH_JSON;
}

function defaultIsPidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e?.code !== "ESRCH";
  }
}

function readTrackedFile(file, isPidAlive) {
  let data = null;
  try {
    data = JSON.parse(fs.readFileSync(file, "utf8"));
  } catch {
    return null;
  }
  if (!data || data.source !== "antigravity") return null;
  if (typeof data.pid === "number" && !isPidAlive(data.pid)) {
    return null;
  }
  return data;
}

function findLiveSessionByConversation(dir, cid, isPidAlive) {
  if (!validConversationId(cid)) return null;
  let entries;
  try {
    entries = fs.readdirSync(dir);
  } catch {
    return null;
  }
  for (const name of entries) {
    if (
      !name.startsWith("antigravity-") ||
      !name.endsWith(".json") ||
      name === "antigravity-usage.json"
    ) {
      continue;
    }
    const full = path.join(dir, name);
    const data = readTrackedFile(full, isPidAlive);
    if (data && data.conversation_id === cid) {
      return { data, pid: data.pid ?? null };
    }
  }
  return null;
}

export function resolveTrackedSession(dir, payload, processContext = null, isPidAlive = defaultIsPidAlive) {
  const ctx = processContext ?? discoverProcessContext();
  const cids = [payload?.conversationId, payload?.rootConversationId, payload?.conversation_id]
    .filter((v) => typeof v === "string" && v.trim().length > 0);

  let data = null;
  let pid = ctx?.agyPid ?? null;
  if (pid) {
    // 已知父进程为 agy 时严格按自身 PID 绑定，防止无 statusLine 的 headless `agy -p --resume` 劫持其他会话。
    const candidate = path.join(dir, `antigravity-pid-${pid}.json`);
    if (fs.existsSync(candidate)) {
      data = readTrackedFile(candidate, isPidAlive);
    }
  } else {
    // 仅当 hook 脱离 agy 进程树（如由 language server 派生）时按会话 ID 匹配存活会话，并跳过已退出进程的残留文件。
    for (const cid of cids) {
      const found = findLiveSessionByConversation(dir, cid, isPidAlive);
      if (found) {
        data = found.data;
        pid = found.pid ?? pid;
        break;
      }
    }
  }
  if (!data) return null;

  const sessionId =
    typeof data.session_id === "string" && /^[A-Za-z0-9_-]+$/.test(data.session_id)
      ? data.session_id
      : pid
        ? `pid-${pid}`
        : "";
  if (!sessionId) return null;

  const cwd =
    (typeof payload?.cwd === "string" && payload.cwd) ||
    (Array.isArray(payload?.workspacePaths) && typeof payload.workspacePaths[0] === "string"
      ? payload.workspacePaths[0]
      : "") ||
    (typeof data.cwd === "string" ? data.cwd : "");
  const project =
    typeof data.project === "string" && data.project && data.project !== "?"
      ? data.project
      : cwd
        ? path.basename(cwd) || "?"
        : "?";
  const tty = (typeof data.tty === "string" && data.tty) || ctx?.tty || "";

  return { sessionId, project, tty, cwd };
}

export async function handleAntigravityPermission(payload, opts = {}) {
  const allowAnyPath = opts.allowAnyPath ?? process.env.RED_GREEN_AGY_ALLOW_ANY_PATH === "1";
  if (!shouldBridgeAntigravityTool(payload, { allowAnyPath })) {
    return PASSTHROUGH_JSON;
  }

  const dir = opts.dir ?? statusDir();
  const sockPath = opts.sockPath ?? path.join(dir, ".confirm.sock");
  if (!fs.existsSync(sockPath)) {
    return PASSTHROUGH_JSON;
  }

  const session = resolveTrackedSession(
    dir,
    payload,
    opts.processContext ?? null,
    opts.isPidAlive ?? defaultIsPidAlive
  );
  if (!session) {
    return PASSTHROUGH_JSON;
  }

  const { title, body } = summarizeAntigravityCommand(payload);
  const req = {
    session_id: session.sessionId,
    source: "antigravity",
    project: session.project,
    tty: session.tty,
    cwd: session.cwd,
    title,
    body,
    allow_label: "允许",
    deny_label: "拒绝",
  };
  const action = await requestDecision(sockPath, req, {
    waitTimeoutMs: opts.waitTimeoutMs ?? WAIT_TIMEOUT_MS,
  });
  return formatAntigravityPermissionOutput(action);
}

async function main() {
  let raw = "";
  try {
    raw = fs.readFileSync(0, "utf8");
  } catch {
    process.stdout.write(`${PASSTHROUGH_JSON}\n`);
    return;
  }
  let payload = null;
  try {
    payload = raw.trim() ? JSON.parse(raw) : null;
  } catch {
    process.stdout.write(`${PASSTHROUGH_JSON}\n`);
    return;
  }
  const output = await handleAntigravityPermission(payload);
  process.stdout.write(`${output}\n`);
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
  main().catch(() => {
    process.stdout.write(`${PASSTHROUGH_JSON}\n`);
  });
}
