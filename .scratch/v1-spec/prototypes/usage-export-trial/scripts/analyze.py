#!/usr/bin/env python3
"""What the listener received. analyze.py <out-dir> <what> [since_ms [until_ms]]

  sizes     exports by size and number of records
  kinds     each kind of event: how many, and the attributes it carries with a sample value
  markers   (then the strings, not times) which marker strings appear anywhere in the received data
  labels    the values of the label fields on request events, against the allowed characters
  fields    which attributes every request event carries, and what the ones without effort are
  latency   from an event's own time to its arrival
  rows      one line per request event that arrived (accepted exports only)
"""
import collections
import json
import re
import sys

out, what = sys.argv[1], sys.argv[2]
times = [] if what == "markers" else sys.argv[3:]
since = int(times[0]) if times else 0
until = int(times[1]) if len(times) > 1 else 1 << 62
PRIVATE = {"user.email", "organization.id", "user.account_uuid", "user.account_id", "user.id"}
LABEL = re.compile(r"^[A-Za-z0-9\-_.:/\[\]]{1,64}$")
REFUSED = {"resource-exhausted", "unavailable", "internal"}


def exports():
    for line in open(f"{out}/exports.jsonl"):
        e = json.loads(line)
        if since <= e["recv_unix_ms"] < until:
            yield e


def records(e):
    for resource in e["resources"]:
        for scope in resource["scopes"]:
            yield from scope["records"]


def shown(key, value):
    if key in PRIVATE:
        return "<private>"
    text = json.dumps(value)
    return text if len(text) <= 70 else text[:67] + "..."


if what == "sizes":
    rows = [(e["encoded_len"], e["records"], e["recv_unix_ms"], e["mode"], e["kinds"]) for e in exports()]
    print(f"{len(rows)} exports, {sum(r[1] for r in rows)} records, {sum(r[0] for r in rows)} bytes")
    sizes = sorted(r[0] for r in rows)
    print("bytes: median", sizes[len(sizes) // 2], "p90", sizes[len(sizes) * 9 // 10], "max", sizes[-1])
    counts = sorted(r[1] for r in rows)
    print("records: median", counts[len(counts) // 2], "p90", counts[len(counts) * 9 // 10], "max", counts[-1])
    per = sorted(r["encoded_len"] for e in exports() for r in records(e))
    print("one record: median", per[len(per) // 2], "max", per[-1], "bytes")
    print("largest five:")
    for size, count, recv, mode, kinds in sorted(rows, reverse=True)[:5]:
        print(f"  {size} bytes, {count} records, at {recv}, mode {mode}, {kinds}")

elif what == "kinds":
    seen = collections.defaultdict(lambda: [0, {}, 0])
    resource = {}
    scopes = collections.Counter()
    for e in exports():
        for res in e["resources"]:
            resource.update(res["resource"] or {})
            for scope in res["scopes"]:
                scopes[json.dumps(scope["scope"])] += 1
        for r in records(e):
            entry = seen[r["name"]]
            entry[0] += 1
            entry[2] = max(entry[2], r["encoded_len"])
            for key, value in r["attributes"].items():
                entry[1].setdefault(key, [0, value])[0] += 1
    print("resource attributes:", {k: shown(k, v) for k, v in resource.items()})
    print("scopes:", dict(scopes))
    for name, (count, attrs, largest) in sorted(seen.items()):
        print(f"\n{name}: {count} records, largest {largest} bytes")
        for key, (n, value) in attrs.items():
            print(f"  {key} ({n}/{count}): {shown(key, value)}")

elif what == "markers":
    text = open(f"{out}/exports.jsonl").read()
    for marker in sys.argv[3:]:
        places = collections.Counter()
        for e in map(json.loads, text.splitlines()):
            for r in records(e):
                for key, value in r["attributes"].items():
                    if marker in json.dumps(value):
                        places[f'{r["name"]} / {key}'] += 1
                if marker in json.dumps(r["body"]):
                    places[f'{r["name"]} / body'] += 1
        print(marker, "raw hits:", text.count(marker), dict(places))

elif what == "labels":
    for key in ["model", "effort", "speed", "query_source", "skill.name", "agent.name", "request_id", "session.id"]:
        values = collections.Counter()
        for e in exports():
            for r in records(e):
                if r["name"] == "claude_code.api_request" and key in r["attributes"]:
                    values[r["attributes"][key]] += 1
        bad = [v for v in values if not (isinstance(v, str) and LABEL.match(v))]
        longest = max((len(str(v)) for v in values), default=0)
        if key in ("request_id", "session.id"):
            print(f"{key}: {len(values)} values, longest {longest}, outside the rule: {len(bad)}")
        else:
            print(f"{key}: longest {longest}, outside the rule: {bad}\n   {dict(values)}")

elif what == "fields":
    total = 0
    present = collections.Counter()
    kinds = collections.Counter()
    no_effort = collections.Counter()
    for e in exports():
        for r in records(e):
            if r["name"] != "claude_code.api_request":
                continue
            total += 1
            for key, value in r["attributes"].items():
                present[key] += 1
                kinds[(key, type(value).__name__)] += 1
            if "effort" not in r["attributes"]:
                no_effort[(r["attributes"].get("query_source"), r["attributes"].get("model"))] += 1
    print(total, "request events")
    for key, n in present.most_common():
        types = [t for (k, t) in kinds if k == key]
        print(f"  {key}: {n}/{total} {types}")
    print("without effort:", dict(no_effort))

elif what == "latency":
    gaps = []
    for e in exports():
        for r in records(e):
            if r["name"] == "claude_code.api_request":
                gaps.append(e["recv_unix_ms"] - int(r["time_unix_nano"]) // 1_000_000)
    gaps.sort()
    print(f"{len(gaps)} request events; ms from the event's time to arrival: min {gaps[0]}, median {gaps[len(gaps) // 2]}, p90 {gaps[len(gaps) * 9 // 10]}, max {gaps[-1]}")

elif what == "rows":
    for line in open(f"{out}/rows.jsonl"):
        r = json.loads(line)
        if not since <= r["recv_unix_ms"] < until:
            continue
        if "dropped" in r:
            print(r["recv_unix_ms"], "DROPPED", r["dropped"])
            continue
        state = "refused" if r["mode"] in REFUSED else "taken"
        print(r["recv_unix_ms"], r["time_unix_ms"], state, r["mode"], r["request_id"], r["model"], r["effort"],
              r["query_source"], r["skill_name"], r["agent_name"], r["input_tokens"], r["output_tokens"],
              r["cache_read_tokens"], r["cache_creation_tokens"], "AGAIN" if r["seen_before"] else "")
