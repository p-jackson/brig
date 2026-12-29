#!/bin/bash
# Drive the Claude Code session in the trial's private tmux server.
#   session.sh say "<prompt>"   type a prompt, press Enter, wait until Claude is idle again, print the screen tail
#   session.sh screen [n]       print the last n non-empty lines of the screen
#   session.sh wait             wait until idle
tm() { tmux -L brig-prov-trial "$@"; }
screen() { tm capture-pane -p -t main | grep -v '^\s*$' | tail -"${1:-25}"; }
busy() { tm capture-pane -p -t main | grep -q -E 'esc to interrupt|ctrl\+c to interrupt'; }
wait_idle() {
  sleep 2
  for _ in $(seq 1 "${MAXWAIT:-150}"); do
    if ! busy; then sleep 2; busy || return 0; fi
    sleep 2
  done
  echo "(still busy after timeout)"
}
case "$1" in
  say) tm send-keys -t main -l "$2"; sleep 0.5; tm send-keys -t main Enter; wait_idle; screen "${3:-18}" ;;
  screen) screen "$2" ;;
  wait) wait_idle; screen "${2:-18}" ;;
esac
