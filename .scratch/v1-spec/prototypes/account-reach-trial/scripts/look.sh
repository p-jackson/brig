#!/bin/bash
# Start a Session, look at what it loaded without spending a prompt, and end it.
#   look.sh <label> [sbx-run-flags...] -- [claude-args...]
# Writes data/look-<label>.txt: the /mcp screen, the count on the /skills screen, and the debug file's
# lines on connectors, artifacts and skill sync. START=<command...> starts something other than `sbx run`.
SBX=${SBX:-brig-reach-trial}
D=$(cd "$(dirname "$0")/.." && pwd); S="$D/scripts/session.sh"
label=$1; shift
red() { sed -E 's/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}/<operator email>/g; s/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/<uuid>/g; s/mcpsrv_[A-Za-z0-9]+/mcpsrv_<id>/g'; }
sbx exec "$SBX" rm -f /tmp/debug-look.log
if [ -n "$START" ]; then "$S" raw $START; else "$S" start "$@"; fi
sleep "${SETTLE:-22}"
{
  echo "## settings"; "$D/scripts/settings.sh" show
  echo "## /mcp"
  "$S" keys -l "/mcp"; sleep 1; "$S" keys Enter; sleep 4
  "$S" screen 16 | grep -v -E '^[▔─]+$|Learn more|to navigate|Dream even|notice hidden|▐▛|▝▜|▝▝'
  "$S" keys Escape; sleep 1; "$S" keys Escape; sleep 1
  echo "## /skills"
  "$S" keys -l "/skills"; sleep 1; "$S" keys Enter; sleep 4
  "$S" screen 45 | grep -E '^\s+(Skills|[0-9]+ skills?|No skills|.*claude\.ai sync)' | head -4
  "$S" keys Escape; sleep 1; "$S" keys Escape; sleep 1
  echo "## debug file"
  sbx exec "$SBX" sh -c 'grep -v -E "Failed to (stat|read)|Detected skill change|Watching for changes" | grep -E "claudeai-mcp\]|MCP server \"claude-artifacts\": (Connection|HTTP Connection)|Using claude.ai proxy|Extracted ZIP|skills.?sync|plugins.?sync|disableClaudeAi|ENABLE_CLAUDEAI|[Aa]rtifact.*(disabled|off)" /tmp/debug-look.log 2>/dev/null | sed -E "s/^[0-9TZ:.-]+ //" | cut -c1-230 | awk "/Extracted ZIP/{z++; next} {print} END{if(z) print \"(skills downloaded: \" z \")\"}"'
  echo "## synced skills on disk"; sbx exec "$SBX" sh -c 'ls ~/.claude/skills/synced/*/ 2>/dev/null | grep -v manifest | wc -l'
} 2>&1 | red > "$D/data/look-$label.txt"
[ -n "$KEEP" ] || { sbx exec "$SBX" pkill -TERM -x claude; sleep 2; }
cat "$D/data/look-$label.txt"
