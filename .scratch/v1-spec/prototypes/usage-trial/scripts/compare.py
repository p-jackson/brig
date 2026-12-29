#!/usr/bin/env python3
"""Per Session: token sums from the transcripts copied out of the Sandbox, against the exported
api_request events and the exported token counters.   compare.py <transcripts-dir>"""
import sys, os, json, glob, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import analyze as A

KEYS = ["input", "output", "cacheRead", "cacheCreation"]
root = sys.argv[1]
tr = collections.defaultdict(lambda: collections.Counter())
reqs = collections.defaultdict(set)
fields = set()
for path in glob.glob(os.path.join(root, "*", "**", "*.jsonl"), recursive=True):
    rel = os.path.relpath(path, root).split(os.sep)
    sid = rel[1].replace(".jsonl", "")
    seen = {}
    for line in open(path):
        e = json.loads(line)
        m = e.get("message") or {}
        u = m.get("usage")
        if e.get("type") != "assistant" or not u:
            continue
        fields.update(k for k in e.keys())
        seen[m.get("id") or e.get("uuid")] = (u, e.get("requestId"), m.get("model"), e.get("timestamp"))
    for u, rid, model, ts in seen.values():
        if model == "<synthetic>":
            continue
        tr[sid]["input"] += u.get("input_tokens", 0)
        tr[sid]["output"] += u.get("output_tokens", 0)
        tr[sid]["cacheRead"] += u.get("cache_read_input_tokens", 0)
        tr[sid]["cacheCreation"] += u.get("cache_creation_input_tokens", 0)
        tr[sid]["requests"] += 1
        reqs[sid].add(rid)
ev = collections.defaultdict(lambda: collections.Counter())
ev_aux = collections.defaultdict(lambda: collections.Counter())
ev_req = collections.defaultdict(set)
for d, res, r, a in A.records():
    if a.get("event.name") != "api_request":
        continue
    sid = a["session.id"]
    qs = a.get("query_source", "")
    tgt = ev if (qs == "repl_main_thread" or qs.startswith("agent:")) else ev_aux
    tgt[sid]["input"] += int(a["input_tokens"]); tgt[sid]["output"] += int(a["output_tokens"])
    tgt[sid]["cacheRead"] += int(a["cache_read_tokens"]); tgt[sid]["cacheCreation"] += int(a["cache_creation_tokens"])
    tgt[sid]["requests"] += 1
    if tgt is ev:
        ev_req[sid].add(a.get("request_id"))
ct = collections.defaultdict(lambda: collections.Counter())
ct_aux = collections.defaultdict(lambda: collections.Counter())
for d, res, m, body, a, v, p in A.points():
    if m["name"] != "claude_code.token.usage":
        continue
    (ct if a.get("query_source") in ("main", "subagent") else ct_aux)[a["session.id"]][a["type"]] += v
print("transcript entry fields:", sorted(fields))
print("%-9s %-26s %8s %8s %10s %10s %5s" % ("session", "source", *KEYS, "reqs"))
for sid in sorted(set(tr) | set(ev) | set(ct), key=lambda s: min([x for x in [0]])):
    for name, src in (("transcripts", tr), ("events (main+subagent)", ev), ("counters (main+subagent)", ct), ("events (other)", ev_aux), ("counters (auxiliary)", ct_aux)):
        c = src.get(sid) or {}
        print("%-9s %-26s %8d %8d %10d %10d %5s" % (sid[:8], name, *[int(c.get(k, 0)) for k in KEYS], c.get("requests", "")))
    missing = reqs[sid] - ev_req[sid]
    extra = ev_req[sid] - reqs[sid]
    print("          request ids only in transcripts: %d, only in events: %d" % (len(missing), len(extra)))
