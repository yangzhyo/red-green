#!/bin/bash
# 一次性配置 Antigravity CLI（statusLine）与 Antigravity CLI / App 共享 hooks.json。
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
has_cli=0
has_app=0
command -v agy >/dev/null && has_cli=1
[ -d "/Applications/Antigravity.app" ] && has_app=1
if [ "$has_cli" -eq 0 ] && [ "$has_app" -eq 0 ]; then
  echo '请先安装 Antigravity CLI（agy）或 Antigravity App（/Applications/Antigravity.app）。' >&2
  exit 1
fi
command -v node >/dev/null || { echo '请先安装 Node.js。' >&2; exit 1; }

if [ "$has_cli" -eq 1 ]; then
  echo "Antigravity CLI: $(agy --version)"
else
  echo "未检测到 agy CLI：Antigravity App 会话与电纸书阅读可正常工作，但用量表将显示未知（需安装并登录 agy）。"
fi
if [ "$has_app" -eq 1 ]; then
  app_ver=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" /Applications/Antigravity.app/Contents/Info.plist 2>/dev/null || echo "unknown")
  echo "Antigravity App: $app_ver"
fi

mkdir -p "$HOME/.gemini/antigravity-cli" "$HOME/.gemini/config" "$HOME/.claude/session-status"
chmod +x "$repo/hooks/antigravity.sh" "$repo/hooks/antigravity-state.mjs"
ln -sf "$repo/hooks/antigravity.sh" "$HOME/.gemini/antigravity-cli/red-green-status.sh"

node "$repo/scripts/merge-antigravity-settings.mjs"

echo "配置完成。新启动的 Antigravity CLI 与 Antigravity App 会话会自动接入 red-green。"
