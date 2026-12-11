#!/bin/bash
# red-green: Antigravity CLI / App statusLine 与 hooks 统一入口。
# 必须始终快速且静默返回：statusLine 零输出以保留默认底栏，hook 按契约输出 allow / {}。

exec 2>/dev/null
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

mode="${1:-statusline}"
sub="${2:-}"

fallback() {
  if [ "$mode" = "hook" ]; then
    case "$sub" in
      posttool|sessionstart|preinvocation)
        printf '{}\n'
        ;;
      *)
        printf '{"decision":"allow"}\n'
        ;;
    esac
  fi
  exit 0
}

# 对非目标客户端在纯 bash 中短路，避免为 CLI 的 SessionStart/PreInvocation 或 IDE 额外拉起 Node.js。
payload=""
if [ "$mode" = "hook" ] && [ "${RED_GREEN_AGY_ALLOW_ANY_PATH:-}" != "1" ]; then
  payload=$(cat)
  case "$sub" in
    sessionstart|preinvocation)
      case "$payload" in
        *".gemini/antigravity/"*|*".gemini\\/antigravity\\/"*) ;;
        *) fallback ;;
      esac
      ;;
    pretool|posttool|stop)
      case "$payload" in
        *".gemini/antigravity/"*|*".gemini\\/antigravity\\/"*|*".gemini/antigravity-cli/"*|*".gemini\\/antigravity-cli\\/"*) ;;
        *) fallback ;;
      esac
      ;;
  esac
fi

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
entry="$script_dir/antigravity-state.mjs"

command -v node >/dev/null && [ -f "$entry" ] || fallback
if [ "$mode" = "hook" ] && [ "${RED_GREEN_AGY_ALLOW_ANY_PATH:-}" != "1" ]; then
  printf '%s' "$payload" | node "$entry" "$mode" "$sub" || fallback
else
  node "$entry" "$mode" "$sub" || fallback
fi
exit 0
