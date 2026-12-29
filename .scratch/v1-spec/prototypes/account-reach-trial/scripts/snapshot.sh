#!/bin/bash
# Print what a Sandbox holds of Claude Code's state and of the Operator's account, with every
# value that names the Operator left out: field names, counts and shapes only.
#   snapshot.sh > data/snapshot-<label>.txt
SBX=${SBX:-brig-reach-trial}
sbx exec "$SBX" bash -c '
  cd ~
  echo "## files under ~/.claude (depth 4, transcripts and caches left out)"
  find .claude -maxdepth 4 \( -name projects -o -name cache -o -name shell-snapshots -o -name telemetry \) -prune -o -print 2>/dev/null | sort
  echo "## skills"
  ls -la .claude/skills 2>/dev/null; ls .claude/skills/synced/*/ 2>/dev/null
  echo "## plugins"
  ls -la .claude/plugins .claude/plugins/synced 2>/dev/null
  echo "## ~/.claude.json: top-level keys"
  jq -r "keys[]" .claude.json 2>/dev/null | tr "\n" " "; echo
  echo "## ~/.claude.json: oauthAccount fields (names only)"
  jq -r "(.oauthAccount // {}) | to_entries[] | \"\(.key): \(.value | type)\"" .claude.json 2>/dev/null
  echo "## ~/.claude.json: connectors and artifacts"
  jq -c "{claudeAiMcpEverConnected, mcpServers: ((.mcpServers // {}) | keys), artifactRosterFields: ((.cachedArtifactRoster // {}) | keys)}" .claude.json 2>/dev/null
  echo "## credentials file: shape only"
  if [ -f .claude/.credentials.json ]; then
    stat -c "%a %U %s bytes" .claude/.credentials.json
    jq -r "paths(scalars) as \$p | \"\(\$p | map(tostring) | join(\".\")): \(getpath(\$p) | tostring | .[0:12] | gsub(\"[A-Za-z0-9]\"; \"x\")) (\(getpath(\$p) | tostring | length) chars)\"" .claude/.credentials.json
  else echo "none"; fi
  echo "## managed settings"
  ls -la /etc/claude-code 2>/dev/null || echo "none"
  echo "## variable names"
  env | grep -o -E "^(CLAUDE|ANTHROPIC|ENABLE_|DISABLE_|MCP|SANDBOX)[A-Z0-9_]*" | sort | tr "\n" " "; echo
  echo "## sudo"
  sudo -n true 2>&1 && echo "agent has sudo without a password" || echo "no sudo"
  echo "## user-level settings"
  jq -c "del(.hooks, .statusLine)" .claude/settings.json 2>/dev/null
  echo "
'
