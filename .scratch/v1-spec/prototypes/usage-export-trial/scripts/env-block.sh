#!/bin/bash
# Replace the telemetry keys in the `env` block of the Sandbox's user-level Claude settings file.
#   env-block.sh KEY=VALUE [KEY=VALUE...]   the block's OTEL_* and CLAUDE_CODE_ENABLE_TELEMETRY keys become exactly these
#   env-block.sh                            removes them
# Every other key in the file, and in the block, is left as it is.
set -e
SBX=${SBX:-brig-export-trial}
tmp=$(mktemp)
jq -n '$ARGS.positional | map(capture("^(?<key>[^=]+)=(?<value>.*)$")) | from_entries' --args "$@" > "$tmp"
sbx cp "$tmp" "$SBX:/tmp/brig-env.json"
rm -f "$tmp"
sbx exec "$SBX" sh -c '
  jq --slurpfile add /tmp/brig-env.json \
    ".env = (((.env // {}) | with_entries(select(.key | test(\"^(OTEL_|CLAUDE_CODE_ENABLE_TELEMETRY\$)\") | not))) + \$add[0])" \
    ~/.claude/settings.json > /tmp/brig-settings.json &&
  cp /tmp/brig-settings.json ~/.claude/settings.json &&
  jq -c .env ~/.claude/settings.json'
