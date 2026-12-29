#!/bin/bash
# Drive a Claude Code Session in the trial's private tmux server (from the Usage export trial, renamed).
#   session.sh start [sbx-run-flags...] -- [claude-args...]   start `sbx run --name $SBX` in window "main"
#   session.sh host                                           start the host's own `claude` in window "main"
#   session.sh raw <command...>                               start any command in window "main"
#   session.sh say "<prompt>" [n]    type a prompt, press Enter, wait until Claude is idle, print the screen tail
#   session.sh keys <tmux-keys...>   send keys as tmux names (Enter, Escape, ...)
#   session.sh screen [n]            print the last n non-empty lines of the screen
#   session.sh wait [n]              wait until idle, then print the screen tail
#   session.sh alive                 whether the window's process is still running
#   session.sh kill                  stop the tmux server
SBX=${SBX:-brig-hook-trial}
tm() { tmux -L brig-hook-trial "$@"; }
clean() { env $(env | grep -o -E '^(CLAUDE[A-Z_]*|AI_AGENT|HERDR[A-Z_]*)' | sed 's/^/-u /') "$@"; }
screen() { tm capture-pane -p -t main | grep -v '^\s*$' | tail -"${1:-25}"; }
busy() { tm capture-pane -p -t main | grep -q -E 'esc to interrupt|ctrl\+c to interrupt'; }
wait_idle() {
  sleep 3
  for _ in $(seq 1 "${MAXWAIT:-150}"); do
    if ! busy; then sleep 2; busy || return 0; fi
    sleep 2
  done
  echo "(still busy after timeout)"
}
open() { tm kill-session -t main 2>/dev/null; clean tmux -L brig-hook-trial new-session -d -s main -x 200 -y 50 "$@"; tm set-option -t main remain-on-exit on >/dev/null; }
case "$1" in
  start) shift; open sbx run --name "$SBX" "$@" ;;
  host) open claude ;;
  raw) shift; open "$@" ;;
  say) tm send-keys -t main -l "$2"; sleep 0.5; tm send-keys -t main Enter; wait_idle; screen "${3:-18}" ;;
  keys) shift; tm send-keys -t main "$@" ;;
  screen) screen "$2" ;;
  wait) wait_idle; screen "${2:-18}" ;;
  alive) tm list-panes -t main -F '#{pane_dead} #{pane_dead_status}' ;;
  kill) tm kill-server ;;
esac
