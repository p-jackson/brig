# syntax=docker/dockerfile:1
FROM scratch
COPY --chmod=0755 bin/brig-worker /usr/local/bin/brig-worker
COPY skills/brig-work /usr/share/brig-worker/skills/brig-work
COPY skills/brig-review-interface /usr/share/brig-worker/skills/brig-review-interface
