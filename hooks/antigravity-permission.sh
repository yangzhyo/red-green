#!/bin/bash
# red-green: Antigravity CLI PreToolUse(run_command) 权限桥接入口。
# 失败时固定输出 {"decision":"allow"} 中性透传回原生审批，绝不误放行或阻塞 CLI。

exec 2>/dev/null
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

fallback() {
  printf '{"decision":"allow"}\n'
  exit 0
}

src="$0"
while [ -L "$src" ]; do
  dir=$(cd -P "$(dirname "$src")" && pwd)
  target=$(readlink "$src")
  case "$target" in
    /*) src="$target" ;;
    *) src="$dir/$target" ;;
  esac
done
script_dir=$(cd -P "$(dirname "$src")" && pwd)
entry="$script_dir/antigravity-permission.mjs"

shopt -s execfail
command -v node >/dev/null && [ -f "$entry" ] || fallback
exec node "$entry"
fallback
