#!/bin/bash
# Change the Sandbox's user-level Claude settings file from the host. The stock file is kept beside it.
#   settings.sh stock                    put the stock file back
#   settings.sh merge '<jq expression>'  apply the expression to the current file
#   settings.sh show                     print the file without sbx's own hooks and status line
SBX=${SBX:-brig-reach-trial}
case "$1" in
  stock) sbx exec "$SBX" sh -c '[ -f ~/reach-trial/settings.stock.json ] || { mkdir -p ~/reach-trial && cp ~/.claude/settings.json ~/reach-trial/settings.stock.json; }; cp ~/reach-trial/settings.stock.json ~/.claude/settings.json' ;;
  merge) sbx exec "$SBX" sh -c 'jq "$1" ~/.claude/settings.json > ~/reach-trial/settings.next.json && cp ~/reach-trial/settings.next.json ~/.claude/settings.json' sh "$2" ;;
  show) sbx exec "$SBX" jq -c 'del(.hooks, .statusLine)' /home/agent/.claude/settings.json ;;
esac
