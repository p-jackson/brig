#!/bin/bash
# Print the last answer of the newest Session in the Sandbox, read from its transcript,
# with the Operator's email and every id taken out. With "tools", print the tool calls it made instead.
SBX=${SBX:-brig-reach-trial}
red() { sed -E 's/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[a-z]{2,}/<operator email>/g; s/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/<uuid>/g'; }
if [ "$1" = tools ]; then
  sbx exec "$SBX" sh -c 'f=$(ls -t ~/.claude/projects/*/*.jsonl | head -1); jq -r "select(.type==\"assistant\") | .message.content[]? | select(.type==\"tool_use\") | \"\(.name) \(.input | tostring | .[0:300])\"" "$f"' | red
else
  sbx exec "$SBX" sh -c 'f=$(ls -t ~/.claude/projects/*/*.jsonl | head -1); jq -rs "[.[] | select(.type==\"assistant\") | .message.content[]? | select(.type==\"text\") | .text] | last" "$f"' | red
fi
