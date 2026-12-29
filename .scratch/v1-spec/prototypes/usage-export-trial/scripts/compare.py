#!/usr/bin/env python3
"""Requests in the transcripts copied out of the Sandbox against what the listener took.

  compare.py <out-dir> <transcripts-dir>            one line per Session: counts and token sums
  compare.py <out-dir> <transcripts-dir> <session>  every request of that Session (id prefix is enough)

A request "arrived" when its event was in an export the listener answered with success.
"refused" means its export got a refusal and it never arrived later. The transcripts
hold the main thread's and the subagents' requests only, so Claude Code's own requests
(titles, quota checks, prompt suggestions) appear on the export side alone.
"""
import collections
import glob
import json
import os
import sys

out, root = sys.argv[1], sys.argv[2]
only = sys.argv[3] if len(sys.argv) > 3 else None
REFUSED = {"resource-exhausted", "unavailable", "internal"}

taken, refused, times_taken = {}, {}, collections.Counter()
for line in open(f"{out}/rows.jsonl"):
    r = json.loads(line)
    if "dropped" in r:
        continue
    if r["mode"] in REFUSED:
        refused[r["request_id"]] = r
    else:
        taken[r["request_id"]] = r
        times_taken[r["request_id"]] += 1

sessions = collections.defaultdict(dict)
for path in glob.glob(os.path.join(root, "**", "*.jsonl"), recursive=True):
    rel = os.path.relpath(path, root).split(os.sep)
    session = rel[1] if len(rel) > 2 else rel[-1].replace(".jsonl", "")
    for line in open(path):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        m = e.get("message") or {}
        u = m.get("usage")
        if e.get("type") != "assistant" or not u or m.get("model") == "<synthetic>":
            continue
        # One request can fill several transcript lines; the last one has the final counts.
        sessions[session][e.get("requestId")] = (e.get("timestamp"), m.get("model"), u, "subagents" in rel)

by_session = collections.defaultdict(list)
for r in taken.values():
    by_session[r["session_id"]].append(r)

KEYS = [("input_tokens", "input_tokens"), ("output_tokens", "output_tokens"),
        ("cache_read_input_tokens", "cache_read_tokens"), ("cache_creation_input_tokens", "cache_creation_tokens")]
for session, requests in sorted(sessions.items(), key=lambda kv: min(v[0] for v in kv[1].values())):
    if only and not session.startswith(only):
        continue
    arrived = [rid for rid in requests if rid in taken]
    lost = [rid for rid in requests if rid not in taken]
    own = [r for r in by_session.get(session, []) if r["request_id"] not in requests]
    print(f"{session[:8]}: transcript requests {len(requests)}, arrived {len(arrived)}, never arrived {len(lost)} "
          f"(of them refused {sum(1 for rid in lost if rid in refused)}), arrived twice "
          f"{sum(1 for rid in arrived if times_taken[rid] > 1)}, Claude Code's own that arrived {len(own)}")
    sums = [(sum(requests[rid][2].get(a, 0) for rid in arrived), sum(taken[rid][b] for rid in arrived)) for a, b in KEYS]
    print("   tokens of the arrived requests, transcript against rows (in, out, cache read, cache write):",
          " ".join(f"{t}/{r}" for t, r in sums), "AGREE" if all(t == r for t, r in sums) else "DIFFER")
    if only:
        for rid, (ts, model, u, sub) in sorted(requests.items(), key=lambda kv: kv[1][0]):
            state = "arrived" if rid in taken else ("refused" if rid in refused else "NEVER ARRIVED")
            late = f' {taken[rid]["recv_unix_ms"] - taken[rid]["time_unix_ms"]} ms after its time' if rid in taken else ""
            print(f"   {ts} {'subagent' if sub else 'main    '} {rid} {state}{late}")
