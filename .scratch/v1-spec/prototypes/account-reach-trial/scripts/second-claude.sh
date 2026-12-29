#!/bin/bash
# Run inside the Sandbox, as a Worker's own shell could: start a second Claude Code without a terminal
# and print which MCP servers and how many account tools and skills its first event reports.
#   second-claude.sh [extra claude args...]
cd ~/workspace && timeout 150 claude -p --model sonnet --output-format stream-json --verbose "$@" "Reply with the single word ok." 2>/dev/null |
  jq -c 'select(.type=="system" and .subtype=="init") | {mcp_servers: [.mcp_servers[]? | "\(.name): \(.status)"], docsTools: ([.tools[]? | select(startswith("mcp__claude_ai_Claude_Docs__"))] | length), artifactTools: ([.tools[]? | select(startswith("mcp__claude-artifacts__"))] | length), accountSkills: ([(.skills // .slash_commands // [])[]? | select(startswith("anthropic-skills:"))] | length)}' | head -1
