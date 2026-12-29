# Account reach trial

The run behind [Account reach trial](../../issues/37-account-reach-trial.md): what of the Operator's Claude account reaches a Claude Code Session in a Sandbox, and what switches it off. Run on 2026-12-29 against sbx v0.57.0 and Claude Code 2.1.358 on Linux x86_64. Nothing here is product code. The findings are in the ticket's answer.

Nothing recorded holds the Operator's email, an account or organization id, a token, a connector's server id, or the title or text of an artifact: those are written as `<operator email>`, `<uuid>`, `mcpsrv_<id>`, "present" or a count.

| Path | What |
| --- | --- |
| `scripts/session.sh` | Drives a Session in a private tmux server (from the Hook trial, renamed). |
| `scripts/snapshot.sh` | Lists what the Sandbox holds of Claude Code's state and of the account: file names, field names, shapes. |
| `scripts/settings.sh` | Changes the Sandbox's user-level Claude settings file from the host, keeping the stock file. |
| `scripts/look.sh` | Starts a Session, reads its `/mcp` and `/skills` screens and its debug file without spending a prompt, and ends it. |
| `scripts/last-answer.sh` | Prints the last answer, or the tool calls, of the newest Session from its transcript. |
| `scripts/curl-probe.sh` | Run inside: the account profile and the connector list fetched with `curl` alone. |
| `scripts/second-claude.sh` | Run inside: a second Claude Code started without a terminal, and which servers, account tools and account skills its first event reports. |
| `data/snapshot-*.txt` | The Sandbox before any Session, with a Session open and no prompt sent, and after the first Session. |
| `data/answer-*.txt`, `data/screen-b-*.txt` | What the first Session said it was shown, and its `/status`, `/skills` and `/plugin` screens. |
| `data/debug-b-excerpt.txt` | The first Session's debug lines on connectors, artifacts, skill sync and account fetches. |
| `data/curl-*.txt` | The shape of what `curl` got back, under the default policy and under the path denies. |
| `data/look-*.txt` | One file for each Session of checks E to I: its settings, its `/mcp` screen, its skill count and its debug lines. `e` one switch at a time, `f` switches written mid-Session, `g` the Worker removing them, `h` switches the Worker does not own, `i` network rules. |
| `data/policy-rules-added.txt` | The Sandbox-scoped rules as `sbx policy ls --wide` listed them at the end. |
| `data/settings.stock.json` | The Sandbox's Claude settings file as sbx wrote it. |

## Rerun

Changes sbx state, spends the subscription and reads from the Operator's Claude account:

```
sbx create --name brig-reach-trial --memory 4g --cpus 2 --skills off claude
scripts/settings.sh stock
scripts/snapshot.sh
scripts/look.sh e0-stock -- --model sonnet --debug-file /tmp/debug-look.log
scripts/settings.sh merge '.disableClaudeAiConnectors = true'
scripts/look.sh e1-connectors-off -- --model sonnet --debug-file /tmp/debug-look.log
sbx policy deny network --sandbox brig-reach-trial mcp-proxy.anthropic.com
sbx rm --force brig-reach-trial; scripts/session.sh kill
```
