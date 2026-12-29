#!/bin/bash
# Put the trial's files into the Sandbox and merge into its user-level Claude settings what
# `brig worker add` would: auto-memory off, the attribution block, an `env` block, and the hook.
# The stock settings file is kept beside it and copied to data/.
set -e
SBX=${SBX:-brig-hook-trial}
D=$(cd "$(dirname "$0")/.." && pwd)
sbx exec "$SBX" mkdir -p /home/agent/hook-trial /home/agent/.claude/skills /home/agent/.claude/agents
sbx cp "$D/hook/brig-check-in" "$SBX:/home/agent/hook-trial/brig-check-in"
sbx cp "$D/hook/brig-worker" "$SBX:/home/agent/hook-trial/brig-worker"
for s in brig-work brig-fork-probe brig-review-interface; do
  sbx cp "$D/skills/$s" "$SBX:/home/agent/.claude/skills/$s"
done
sbx cp "$D/agents/brig-scout.md" "$SBX:/home/agent/.claude/agents/brig-scout.md"
sbx cp "$D/scripts/setup-repo.sh" "$SBX:/home/agent/hook-trial/setup-repo.sh"
sbx exec "$SBX" sh -c '
  cd /home/agent/hook-trial && chmod +x brig-check-in brig-worker setup-repo.sh &&
  echo quiet > mode && date +%s > stamp &&
  [ -f settings.stock.json ] || cp ~/.claude/settings.json settings.stock.json
  jq ".autoMemoryEnabled = false
      | .attribution = {commit: \"\", pr: \"\"}
      | .env = ((.env // {}) + {BRIG_TRIAL_MARK: \"from-env-block\"})
      | .hooks.PostToolUse = ((.hooks.PostToolUse // []) + [{hooks: [{type: \"command\", command: \"/home/agent/hook-trial/brig-check-in\"}]}])" \
    settings.stock.json > settings.merged.json &&
  cp settings.merged.json ~/.claude/settings.json'
sbx exec "$SBX" cat /home/agent/hook-trial/settings.stock.json > "$D/data/settings.stock.json"
sbx exec "$SBX" cat /home/agent/.claude/settings.json > "$D/data/settings.merged.json"
echo installed
