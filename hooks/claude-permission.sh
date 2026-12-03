#!/bin/bash
# red-green: Claude Code PermissionRequest hook 入口，转发给同目录 claude-permission.mjs。
# 必须快速容错：失败时静默退出 0，回退 Claude 原生终端确认框。

exec 2>/dev/null

script_path="$0"
if [ -L "$script_path" ]; then
  link_target=$(readlink "$script_path")
  case "$link_target" in
    /*) script_path="$link_target" ;;
    *) script_path="$(dirname "$script_path")/$link_target" ;;
  esac
fi
script_dir=$(cd "$(dirname "$script_path")" && pwd)

node_bin=$(command -v node || true)
if [ -z "$node_bin" ]; then
  for cand in /opt/homebrew/bin/node /usr/local/bin/node; do
    if [ -x "$cand" ]; then
      node_bin="$cand"
      break
    fi
  done
fi
[ -z "$node_bin" ] && exit 0

exec "$node_bin" "$script_dir/claude-permission.mjs"
