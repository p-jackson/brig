# Usage trial

Throwaway programs and data for [Usage trial](../../issues/27-usage-trial.md). Nothing here is production code.

- `listener/`: an OTLP listener. `cargo run --release -- serve 127.0.0.1:47921 127.0.0.1:47922 <log>` takes `http/protobuf` and `http/json` on the first address and gRPC on the second, and writes each export as one JSON line.
- `kit/brig-usage/`: the kit the trial Sandbox was created with. Its Dockerfile `ENV` lines switch the export on, its rules allow the two ports, and its two skills stand in for `brig-work` and `brig-review-interface`.
- `scripts/setup-repo.sh`: run inside the Sandbox, makes the small repository the reviews read.
- `scripts/session.sh`: drives a Session in a private tmux server.
- `scripts/analyze.py`: prints what arrived (`exports`, `attrs`, `tokens`, `events`).
- `scripts/compare.py <dir>`: token sums from transcripts copied out of the Sandbox against the export.
- `data/exports.jsonl`: everything the listener received, with the Operator's email and account ids replaced. `data/timeline.txt` gives the time each Session and step started, in Unix milliseconds, to pass to `analyze.py` as `since`.
