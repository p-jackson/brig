#!/bin/bash
# One Session in which the hook speaks in the middle of a run (checks F and G).
#   run-speak.sh <label> <section or /command> <model|-> <mode words...>
# Sets the mode, starts a Session with `/brig-work <section>`, waits for it to go idle, then asks the
# model what it was shown. Saves the screen, the log lines and how the transcript carries the message.
D=$(cd "$(dirname "$0")/.." && pwd); S=$D/scripts/session.sh; SBX=${SBX:-brig-hook-trial}
label=$1; section=$2; model=$3; shift 3
case "$section" in /*) prompt=$section ;; *) prompt="/brig-work $section" ;; esac
tm() { tmux -L brig-hook-trial "$@"; }
shot() { tm capture-pane -p -J -S -400 -t main | cut -c1-108 | sed 's/ *│ *$//' | grep -v '^\s*$'; }
before=$(sbx exec "$SBX" sh -c 'wc -l < /home/agent/hook-trial/log.jsonl')
"$D/scripts/mode.sh" "$@" >/dev/null
args=(--debug-file "/tmp/debug-$label.log"); [ "$model" != - ] && args+=(--model "$model")
"$S" start -- "${args[@]}" "$prompt"
sleep 12; MAXWAIT=${MAXWAIT:-150} "$S" wait 1 >/dev/null
{ echo "=== $label: $prompt, model $model, mode $*"; shot; } > "$D/data/screens/$label.txt"
"$S" say "Were you shown any message from a hook or about the Task during that run? If so quote it exactly and say where it appeared to you. Make no tool call." 1 >/dev/null
{ echo; echo "=== asked afterwards"; shot | sed -n '/Were you shown any message/,$p'; } >> "$D/data/screens/$label.txt"
sbx exec "$SBX" sh -c 'tail -n +"$1" /home/agent/hook-trial/log.jsonl | jq -c "{did, agent: .input.agent_type, ev: .input.hook_event_name, tool: .input.tool_name, in: (.input.tool_input | tostring)[0:50]}"' sh "$((before + 1))" > "$D/data/log-$label.txt"
sbx exec "$SBX" sh -c 'grep -h -o -E ".{300}Task 41 was cancelled.{200}" ~/.claude/projects/-home-agent-workspace/"$(ls -t ~/.claude/projects/-home-agent-workspace | grep jsonl | head -1)" | head -3' > "$D/data/transcript-$label.txt" 2>/dev/null
"$D/scripts/mode.sh" quiet >/dev/null
sbx exec "$SBX" pkill -TERM -x claude; sleep 2
total=$(wc -l < "$D/data/log-$label.txt"); at=$(grep -n -m1 -v '"did":"quiet"' "$D/data/log-$label.txt" | cut -d: -f1)
echo "$label: $total firings, spoke first at firing ${at:-never}, $(( total - ${at:-total} )) after it"
