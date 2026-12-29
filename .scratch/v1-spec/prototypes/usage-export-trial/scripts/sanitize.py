#!/usr/bin/env python3
"""Copy the listener's output into the repo with the Operator's email, the account ids and the
trial token replaced.   sanitize.py <out-dir> <data-dir>"""
import json
import os
import sys

out, data = sys.argv[1], sys.argv[2]
os.makedirs(data, exist_ok=True)
token = open(f"{out}/token").read().strip()
PRIVATE = {"user.email": "operator@example.invalid", "organization.id": "removed", "user.account_uuid": "removed",
           "user.account_id": "removed", "user.id": "removed"}
found = set()


def clean(value):
    if isinstance(value, dict):
        for key in list(value):
            if key in PRIVATE:
                found.add(str(value[key]))
                value[key] = PRIVATE[key]
            else:
                clean(value[key])
    elif isinstance(value, list):
        for item in value:
            clean(item)


lines = {}
for name in ("exports.jsonl", "rows.jsonl"):
    lines[name] = [json.loads(line) for line in open(f"{out}/{name}")]
    for entry in lines[name]:
        clean(entry)
found.discard("removed")
for name, entries in lines.items():
    text = "".join(json.dumps(e, separators=(",", ":")) + "\n" for e in entries)
    for secret in found | {token}:
        assert secret not in text, f"{name} still holds a private value"
    open(f"{data}/{name}", "w").write(text)
for name in ("server.log", "timeline.txt"):
    text = open(f"{out}/{name}").read().replace(token, "<token>")
    for secret in found:
        assert secret not in text, f"{name} holds a private value"
    open(f"{data}/{name}", "w").write(text)
print("wrote", sorted(os.listdir(data)), "; private values replaced:", len(found))
