# gRPC trial

The run behind [ticket 28](../../issues/28-grpc-trial.md): the tonic probe's client inside a Sandbox against the probe's server on the host, on the direct path. Run on 2026-12-28 against sbx v0.57.0 on Linux x86_64. Nothing here is product code. The findings are in the ticket's answer.

| Path | What |
| --- | --- |
| `probe.patch` | Three additions to [../tonic-probe/](../tonic-probe/), which is itself unchanged: `ProbeService` on the Worker port (`BRIG_PROBE_ON_WORKER=1`); the peer address, `:authority` and dropped handlers in the server log; `--show-metadata` in the client. |
| `boundary.sh` | Every check. Starts two servers on the host, drives the client through `sbx exec`, stops the servers by pid. |
| `transcript.txt` | Its output from the run. One long certificate line is cut. |
| `logs/server-limits.log`, `logs/server-defaults.log` | The two servers' logs, with wall-clock time added to each line. |
| `logs/policy-log.txt` | `sbx policy log` for the Sandbox, taken before it was removed. |

The two servers:

- **limits** (port 47911): `BRIG_KEEPALIVE_SECS=30 BRIG_MAX_STREAMS=8 BRIG_MAX_LOCAL_RESETS=32 BRIG_WINDOW=65535 BRIG_MAX_CONNS=8 BRIG_CAP=split BRIG_PROBE_ON_WORKER=1`
- **defaults** (port 47912): `BRIG_PROBE_ON_WORKER=1`, so tonic's defaults with the probe's token layer, strict codec and 1.1 MiB cap.

## Rerun

Copy `../tonic-probe/` out of the repo, apply the patch, and build:

```
cp -r ../tonic-probe /some/scratch/grpc-trial && cd /some/scratch/grpc-trial
patch -p1 < <this directory>/probe.patch && cp <this directory>/boundary.sh .
mkdir -p bin
cargo build --release -p probe-server && cp target/release/probe-server bin/server
cargo build --release -p probe-client --target x86_64-unknown-linux-musl && cp target/x86_64-unknown-linux-musl/release/probe-client bin/client-musl
HOLD=20 KA=5 ./boundary.sh                      # loopback rehearsal, no sbx, about a minute
```

Across the boundary (changes sbx state, about 11 minutes):

```
sbx create --name brig-grpc-trial --memory 2g --cpus 2 claude
sbx policy allow network --sandbox brig-grpc-trial localhost:47911
sbx policy allow network --sandbox brig-grpc-trial localhost:47912
sbx cp bin/client-musl brig-grpc-trial:/tmp/probe-client
SBX=brig-grpc-trial ./boundary.sh > out/transcript.txt 2>&1
sbx rm --force brig-grpc-trial
```

Needs `curl`, `nghttp`, `python3`, `bc` and the `x86_64-unknown-linux-musl` target on the host, and `curl` inside the Sandbox.
