#!/bin/bash
# 一次性配置 Antigravity CLI（statusLine）与 Antigravity CLI / App 共享 hooks.json。
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
has_cli=0
app_bundle=""
command -v agy >/dev/null && has_cli=1
for candidate in "/Applications/Antigravity.app" "$HOME/Applications/Antigravity.app"; do
  if [ -d "$candidate" ]; then
    app_bundle="$candidate"
    break
  fi
done
if [ "$has_cli" -eq 0 ] && [ -z "$app_bundle" ]; then
  echo '请先安装 Antigravity CLI（agy）或 Antigravity App（/Applications 或 ~/Applications）。' >&2
  exit 1
fi
command -v node >/dev/null || { echo '请先安装 Node.js。' >&2; exit 1; }

if [ "$has_cli" -eq 1 ]; then
  echo "Antigravity CLI: $(agy --version)"
else
  echo "未检测到 agy CLI：Antigravity App 会话与电纸书阅读可正常工作，但用量表将显示未知（需安装并登录 agy）。"
fi
if [ -n "$app_bundle" ]; then
  app_ver=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$app_bundle/Contents/Info.plist" 2>/dev/null || echo "unknown")
  echo "Antigravity App: ${app_ver}（${app_bundle}）"
fi

mkdir -p "$HOME/.gemini/antigravity-cli" "$HOME/.gemini/config" "$HOME/.claude/session-status"
chmod +x "$repo/hooks/antigravity.sh" "$repo/hooks/antigravity-state.mjs"
ln -sf "$repo/hooks/antigravity.sh" "$HOME/.gemini/antigravity-cli/red-green-status.sh"

node "$repo/scripts/merge-antigravity-settings.mjs"

echo "配置完成。新启动的 Antigravity CLI 与 Antigravity App 会话会自动接入 red-green。"
