# ADR 0008：通过共享 hooks.json 与官方 `agy usage` 接入 Antigravity App

状态：已接受；关联 #60。

Antigravity App（桌面 Electron 应用，`com.google.antigravity`，实测基线 2.39.0）是单进程单窗口多会话架构：没有终端 `tty`，没有 CLI 的 `statusLine`，也没有 `SessionEnd` 钩子或公开的按会话深度链接；同时与 Antigravity CLI 共享全局 `~/.gemini/config/hooks.json`，其 `transcriptPath` 位于 `~/.gemini/antigravity/brain/<cid>/.system_generated/logs/transcript_full.jsonl`（与 CLI 相同的 JSONL 行结构），且官方 `agy usage --json` 子命令可直接返回标准化账号限额分组与重置时刻。

实测 Antigravity App 2.39.0 的关键边界：
- `~/.gemini/antigravity/conversation_summaries.db` 含顶层会话标题、工作区 URI，并通过 `nesting_depth`、`parent_conversation_id` 与 `conversation_parents` 表区分顶层对话与子代理。
- `transcript_full.jsonl` 仅记录已落盘步骤（`DONE`、`ERROR`、`CANCELED` 等），不写入普通命令/文件权限弹窗的待确认中间态；`hooks.json` 亦无独立 `PermissionRequest` / `Notification` 事件，因此仅 `ask_question` 可通过 `PreToolUse` / `PostToolUse` 精确触发 `awaiting`，其余权限/产物评审记为已知盲区。

因此采用以下接入决策：
1. **共用 `antigravity` 来源与共享钩子**：App 会话使用 `source: "antigravity"`、`client: "app"` 与 `session_id: "app-<conversationId>"`，与 CLI 的 `pid-<pid>` 隔离共存；账号用量天然归属同一来源，ESP-Mosaico 复用现有 `antigravity` 协议与固件无需刷机。`hooks.json` 的 `"red-green"` 条目新增 `SessionStart` 与 `PreInvocation`，入口脚本 `hooks/antigravity.sh` 在纯 bash 中按 `/.gemini/antigravity/` 短路分流，对 CLI 的 `SessionStart`/`PreInvocation` 与 Antigravity IDE（`/.gemini/antigravity-ide/`）不拉起 Node.js。
2. **顶层会话生命周期与 20 分钟空闲/已阅超时**：活跃即入场，通过 `conversation_summaries.db` 与 `parentConversationId` 过滤子代理。Rust 侧 1.5 秒心跳复核 `app_pid` 仍为 `/Antigravity.app/Contents/MacOS/Antigravity`，退出 App 即全部离场；原始 `idle` 或经已阅转为显示态空闲的会话连续 20 分钟无新活动后离场（并在内存记住已过期 `(sid, since)` 防复活，直到新回合刷新 `since`），`running`/`awaiting`/`your_turn` 与未已阅的 `completed`/`aborted` 不因超时离场。
3. **App 窗口级聚焦、前台静默与已阅**：App 会话写入虚拟目标 `tty: "app:com.google.antigravity"`；`frontmost_tty_impl` 检测到 `com.google.antigravity` 位于前台时返回同一标识，零改动复用 `manager.js` 的前台静默、已阅与 Mosaico 一键聚焦，点击宠物仅在 App 运行中时激活窗口，不误拉起已关闭应用。
4. **用量表与电纸书首期边界**：当仅有 App 宠物在场（或存活 CLI 尚未生成 `antigravity-usage.json`）时，后台线程每 60 秒调用官方 `agy usage --json`（单次 15 秒超时保护）并在内存中按较新 `updated_at` 合并（保持 app 对状态目录只读；存活 CLI 已维护 `antigravity-usage.json` 时清空内存轮询快照并直接沿用 CLI 权威数据，未装/未登录 `agy` 时在内存中置为空分组以显示未知 `?`）。电纸书（Supernote Nomad 与第 10 代 Kindle Paperwhite）以 `antigravity-app-<cid>` 登记只读可读会话，复用 `reader/antigravity.rs`，展示 `Antigravity App`，拒绝回复（`405`），会话离场后返回 `410`。

代价：单窗口架构下点击宠物无法自动定位侧边栏中某条具体对话，并行多会话的前台静默与已阅按 App 窗口级生效；普通命令/文件权限审批与产物评审期间保持 `running`；账号用量采集依赖本机安装并登录同账号的 `agy` CLI。协议细节见 [protocol.md](../protocol.md)。
