#!/bin/bash
# Set what the stand-in hook does from now on, and start its count again.
#   mode.sh quiet | fast | <exit2|exit1|context|block|stop> [main|sub|any] [once|always] [n]
#   mode.sh message "<text>"    the text the hook speaks
#   mode.sh log [n]             the last n log lines, shortened
SBX=${SBX:-brig-hook-trial}
case "$1" in
  message) sbx exec "$SBX" sh -c 'printf "%s\n" "$1" > /home/agent/hook-trial/message' sh "$2" ;;
  log) sbx exec "$SBX" sh -c 'tail -n "$1" /home/agent/hook-trial/log.jsonl | jq -c "{t, did, ms, s: .input.session_id[0:8], env: .env_session[0:8], agent: .input.agent_type, tool: .input.tool_name, in: (.input.tool_input | tostring)[0:60]}"' sh "${2:-20}" ;;
  *) sbx exec "$SBX" sh -c 'cd /home/agent/hook-trial && rm -f count && printf "%s\n" "$1" > mode.new && mv mode.new mode && cat mode' sh "$*" ;;
esac
