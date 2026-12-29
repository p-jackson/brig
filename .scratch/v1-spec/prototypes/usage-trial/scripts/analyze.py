#!/usr/bin/env python3
"""Read the listener's JSON lines and print what arrived.

  analyze.py exports            one line per export
  analyze.py attrs              attribute keys seen per metric and per event, with one example each
  analyze.py tokens [since_ms]  token and cost counters, summed by their labels
  analyze.py events [since_ms] [name...]   events in time order with their main attributes
"""
import json, sys, collections, os, datetime

LOG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "data", "exports.jsonl")


def val(v):
    if not v:
        return None
    for k in ("stringValue", "intValue", "doubleValue", "boolValue"):
        if k in v:
            return v[k]
    if "arrayValue" in v:
        return [val(x) for x in v["arrayValue"].get("values", [])]
    return json.dumps(v)


def attrs(lst):
    return {a["key"]: val(a.get("value")) for a in lst or []}


def clock(ms):
    return datetime.datetime.fromtimestamp(ms / 1000).strftime("%H:%M:%S.%f")[:-3]


def load():
    for line in open(LOG):
        yield json.loads(line)


def points():
    for d in load():
        if d["signal"] != "metrics":
            continue
        for rm in d["payload"].get("resourceMetrics", []):
            res = attrs(rm.get("resource", {}).get("attributes"))
            for sm in rm.get("scopeMetrics", []):
                for m in sm.get("metrics", []):
                    body = m.get("sum") or m.get("gauge") or m.get("histogram") or {}
                    for p in body.get("dataPoints", []):
                        v = p.get("asDouble", p.get("asInt"))
                        yield d, res, m, body, attrs(p.get("attributes")), float(v) if v is not None else None, p


def records():
    for d in load():
        if d["signal"] != "logs":
            continue
        for rl in d["payload"].get("resourceLogs", []):
            res = attrs(rl.get("resource", {}).get("attributes"))
            for sl in rl.get("scopeLogs", []):
                for r in sl.get("logRecords", []):
                    yield d, res, r, attrs(r.get("attributes"))


def cmd_exports():
    for d in load():
        n = 0
        if d["signal"] == "metrics":
            n = sum(1 for x in points() if x[0] is d) if False else sum(
                len((m.get("sum") or m.get("gauge") or {}).get("dataPoints", []))
                for rm in d["payload"].get("resourceMetrics", []) for sm in rm.get("scopeMetrics", []) for m in sm.get("metrics", []))
        elif d["signal"] == "logs":
            n = sum(len(sl.get("logRecords", [])) for rl in d["payload"].get("resourceLogs", []) for sl in rl.get("scopeLogs", []))
        elif d["signal"] == "traces":
            n = sum(len(ss.get("spans", [])) for rs in d["payload"].get("resourceSpans", []) for ss in rs.get("scopeSpans", []))
        ua = (d.get("headers") or {}).get("user-agent", "")
        print(clock(d["recv_unix_ms"]), d["recv_unix_ms"], d["transport"], d["signal"], "items=%d" % n,
              "host=%s" % d.get("host"), d.get("http_version", ""), d.get("content_type", ""), "ua=%s" % ua[:40])


def cmd_attrs():
    seen = collections.OrderedDict()
    for d, res, m, body, a, v, p in points():
        key = "metric " + m["name"] + " [unit=%s temporality=%s]" % (m.get("unit"), body.get("aggregationTemporality"))
        slot = seen.setdefault(key, (collections.OrderedDict(), collections.OrderedDict()))
        for k, x in a.items():
            slot[0].setdefault(k, x)
        for k, x in res.items():
            slot[1].setdefault(k, x)
    for d, res, r, a in records():
        key = "event " + str(a.get("event.name") or val(r.get("body")))
        slot = seen.setdefault(key, (collections.OrderedDict(), collections.OrderedDict()))
        for k, x in a.items():
            slot[0].setdefault(k, x)
        for k, x in res.items():
            slot[1].setdefault(k, x)
    for key, (a, res) in seen.items():
        print(key)
        print("   attributes:", json.dumps(a)[:1500])
        print("   resource:  ", json.dumps(res)[:600])


LABELS = ["session.id", "brig.worker", "skill.name", "agent.name", "query_source", "model", "effort", "type"]


def cmd_tokens(since=0):
    total = collections.OrderedDict()
    for d, res, m, body, a, v, p in points():
        if d["recv_unix_ms"] < since or m["name"] not in ("claude_code.token.usage", "claude_code.cost.usage"):
            continue
        key = (m["name"].split(".")[1],) + tuple(str(a.get(k, res.get(k, "-"))) for k in LABELS)
        total[key] = total.get(key, 0) + v
    print(" | ".join(["metric"] + LABELS + ["sum"]))
    for key, v in total.items():
        print(" | ".join(key[:1] + (key[1][:8],) + key[2:]), "|", round(v, 6))


SHOW = ["session.id", "brig.worker", "prompt.id", "skill.name", "agent.name", "query_source", "model", "input_tokens",
        "output_tokens", "cache_read_tokens", "cache_creation_tokens", "cost_usd", "duration_ms", "invocation_trigger",
        "skill.source", "agent_type", "tool_name", "command_name", "prompt_length", "start_type", "agent_id", "parent_agent_id"]


def cmd_events(since=0, names=()):
    rows = []
    for d, res, r, a in records():
        if d["recv_unix_ms"] < since:
            continue
        name = str(a.get("event.name") or val(r.get("body")))
        if names and not any(n in name for n in names):
            continue
        rows.append((a.get("event.timestamp"), int(a.get("event.sequence", 0)), d["recv_unix_ms"], name, a, res))
    rows.sort(key=lambda x: (x[0] or "", x[1]))
    for ts, seq, recv, name, a, res in rows:
        shown = {k: (a.get(k, res.get(k))) for k in SHOW if k in a or k in res}
        if "session.id" in shown:
            shown["session.id"] = shown["session.id"][:8]
        if "prompt.id" in shown:
            shown["prompt.id"] = shown["prompt.id"][:8]
        print(ts, "seq=%d" % seq, "recv=" + clock(recv), name, json.dumps(shown))


if __name__ == "__main__":
    c = sys.argv[1] if len(sys.argv) > 1 else "exports"
    if c == "exports":
        cmd_exports()
    elif c == "attrs":
        cmd_attrs()
    elif c == "tokens":
        cmd_tokens(int(sys.argv[2]) if len(sys.argv) > 2 else 0)
    elif c == "events":
        cmd_events(int(sys.argv[2]) if len(sys.argv) > 2 else 0, sys.argv[3:])
