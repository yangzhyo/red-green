import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";

import {
  formatHookOutput,
  requestDecision,
  summarizePermissionRequest,
} from "../../hooks/claude-permission.mjs";

test("summarizes Bash, Edit and generic tool permission requests", () => {
  const bash = summarizePermissionRequest({
    tool_name: "Bash",
    tool_input: { command: "git push origin main", description: "推送代码" },
  });
  assert.equal(bash.title, "Bash");
  assert.match(bash.body, /git push origin main/);
  assert.match(bash.body, /推送代码/);

  const edit = summarizePermissionRequest({
    tool_name: "Edit",
    tool_input: { file_path: "/tmp/a.rs" },
  });
  assert.equal(edit.title, "Edit");
  assert.equal(edit.body, "/tmp/a.rs");

  const mcp = summarizePermissionRequest({
    tool_name: "mcp__github__create_issue",
    tool_input: { repo: "red-green", title: "bug" },
  });
  assert.equal(mcp.title, "mcp__github__create_issue");
  assert.match(mcp.body, /repo: red-green/);
});

test("formats Claude PermissionRequest hookSpecificOutput JSON", () => {
  const allow = JSON.parse(formatHookOutput("allow"));
  assert.equal(allow.hookSpecificOutput.hookEventName, "PermissionRequest");
  assert.equal(allow.hookSpecificOutput.decision.behavior, "allow");

  const deny = JSON.parse(formatHookOutput("deny"));
  assert.equal(deny.hookSpecificOutput.decision.behavior, "deny");
  assert.ok(deny.hookSpecificOutput.decision.message.length > 0);

  assert.equal(formatHookOutput("passthrough"), "");
});

test("requestDecision talks over unix socket and falls back to passthrough on missing socket", async () => {
  const dir = fs.mkdtempSync(path.join("/tmp", "rg-perm-"));
  const sock = path.join(dir, ".confirm.sock");

  assert.equal(await requestDecision(sock, { session_id: "s1" }), "passthrough");

  const server = net.createServer((conn) => {
    let buf = "";
    conn.on("data", (chunk) => {
      buf += chunk.toString("utf8");
      if (buf.includes("\n")) {
        const req = JSON.parse(buf.trim());
        assert.equal(req.session_id, "s1");
        conn.end(`${JSON.stringify({ action: "allow" })}\n`);
      }
    });
  });
  await new Promise((resolve) => server.listen(sock, resolve));
  try {
    const decision = await requestDecision(sock, { session_id: "s1", title: "Bash", body: "ls" });
    assert.equal(decision, "allow");
  } finally {
    await new Promise((resolve) => server.close(resolve));
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
