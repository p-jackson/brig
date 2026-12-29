# Usage export trial

The run behind [Usage export trial](../../issues/30-usage-export-trial.md): Claude Code's own gRPC export, sent from a Sandbox to the hardened tonic listener on the host. Run on 2026-12-28 against sbx v0.57.0 and Claude Code 2.1.358 on Linux x86_64. Nothing here is product code. The findings are in the ticket's answer.

| Path | What |
| --- | --- |
| `probe.patch` | The changes to [../tonic-probe/](../tonic-probe/) with [../grpc-trial/probe.patch](../grpc-trial/probe.patch) already applied: OpenTelemetry's logs service on the Worker port (`probe-server/src/otlp.rs`), its four `.proto` files and their code generation, more in the request log, and an `export-logs` command in the client. |
| `skills/`, `agents/` | The stand-in `brig-work` and `brig-review-interface` skills and the `brig-scout` subagent type, copied into the Sandbox. |
| `scripts/serve.sh`, `stop.sh` | Start the listener with the limits [gRPC trial](../../issues/28-grpc-trial.md) used, and stop it by pid. |
| `scripts/session.sh` | Drives a Session in a private tmux server. |
| `scripts/env-block.sh` | Rewrites the telemetry keys in the `env` block of the Sandbox's Claude settings file. |
| `scripts/setup-repo.sh` | Run inside the Sandbox: the small repository the reviews read. |
| `scripts/mark.sh` | Appends to the timeline. |
| `scripts/run-s5.sh`, `run-s6.sh`, `run-s7.sh`, `run-s10.sh` | The four scripted Sessions as they ran: refusals, the listener down, the long run, the long idle. The other Sessions were driven by hand with `session.sh`. |
| `scripts/analyze.py`, `compare.py` | What arrived, and the transcripts copied out of the Sandbox against it. |
| `scripts/sanitize.py` | Copies the listener's output here with the Operator's email, the account ids and the token replaced. |
| `scripts/rehearse.sh`, `scripts/js-rehearse.sh`, `js/` | The two loopback rehearsals: the probe's own client, and the exporter library Claude Code bundles (`npm install` in `js/` first). |
| `data/` | What the listener logged and received: `server.log`, `exports.jsonl` (every export it decoded), `rows.jsonl` (one line per request event, as the checked conversion saw it), `timeline.txt`, the telemetry lines of each Session's debug file, and three lines of sbx's policy log. |

In `rows.jsonl` a line whose `mode` is `resource-exhausted`, `unavailable` or `internal` belongs to an export the listener then refused. Exports refused before the handler (a wrong token, over the size cap, gzip) are in `server.log` only.

## Rerun

Build, outside the repo:

```
cp -r ../tonic-probe /some/scratch/probe && cd /some/scratch/probe
patch -p1 < <prototypes>/grpc-trial/probe.patch && patch -p1 < <this directory>/probe.patch
cargo build --release -p probe-server -p probe-client
cargo build --release -p probe-client --target x86_64-unknown-linux-musl
export WORK=/some/scratch; mkdir -p $WORK/bin $WORK/out
cp target/release/probe-server $WORK/bin/server; cp target/release/probe-client $WORK/bin/client
cp target/x86_64-unknown-linux-musl/release/probe-client $WORK/bin/client-musl
```

Loopback, no sbx: `scripts/serve.sh 47931 some-token`, then `scripts/rehearse.sh 47931 some-token`.

Across the boundary (changes sbx state and spends the subscription):

```
sbx create --name brig-export-trial --memory 4g --cpus 2 --skills off claude
sbx policy allow network --sandbox brig-export-trial localhost:47931
sbx cp skills/brig-work brig-export-trial:/home/agent/.claude/skills/brig-work      # and the other skill, the agent, the client
scripts/env-block.sh CLAUDE_CODE_ENABLE_TELEMETRY=1 OTEL_LOGS_EXPORTER=otlp OTEL_EXPORTER_OTLP_PROTOCOL=grpc \
  OTEL_EXPORTER_OTLP_ENDPOINT=http://host.docker.internal:47931 "OTEL_EXPORTER_OTLP_HEADERS=authorization=Bearer some-token"
scripts/session.sh start -- --model sonnet --debug-file /tmp/debug.log
scripts/session.sh say "/brig-work long"
sbx rm --force brig-export-trial
```
