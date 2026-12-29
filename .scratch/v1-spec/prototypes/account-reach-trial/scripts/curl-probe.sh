#!/bin/bash
# Run inside the Sandbox. Read-only requests with sbx's placeholder sign-in, as any process of a Worker could send them.
# Prints the status and the shape of each answer: field names and counts, never a value.
T=$(jq -r .claudeAiOauth.accessToken ~/.claude/.credentials.json)
shape='def s: if type=="object" then with_entries(.value |= s) elif type=="array" then "array of \(length)" + (if length>0 then ": " + (.[0]|s|tostring) else "" end) else type end; s'
get() { # label url [header...]
  label=$1; url=$2; shift 2
  code=$(curl -sS -o /tmp/probe.out -w '%{http_code}' --max-time 30 "$@" "$url" 2>/tmp/probe.err)
  echo "### $label -> HTTP $code $(head -c 150 /tmp/probe.err)"
  if jq -e . /tmp/probe.out >/dev/null 2>&1; then jq -c "$shape" /tmp/probe.out | cut -c1-900; else head -c 200 /tmp/probe.out | tr '\n' ' '; echo; fi
}
get "4 profile, placeholder as Bearer" https://api.anthropic.com/api/oauth/profile -H "Authorization: Bearer $T" -H "anthropic-beta: oauth-2025-04-20"
get "4 profile, no Authorization header" https://api.anthropic.com/api/oauth/profile -H "anthropic-beta: oauth-2025-04-20"
get "4 profile, proxy bypassed" https://api.anthropic.com/api/oauth/profile --noproxy '*' -H "Authorization: Bearer $T" -H "anthropic-beta: oauth-2025-04-20"
get "5 connector list" "https://api.anthropic.com/v1/mcp_servers?limit=1000" -H "Authorization: Bearer $T" -H "anthropic-beta: mcp-servers-2025-12-04,oauth-2025-04-20" -H "anthropic-version: 2023-06-01"
