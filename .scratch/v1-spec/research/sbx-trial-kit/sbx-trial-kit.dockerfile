# syntax=docker/dockerfile:1
FROM scratch
COPY --chmod=0755 bin/worker /usr/local/bin/worker
COPY skills/trial-skill /usr/share/trial-kit/skills/trial-skill
ENV COORDINATOR_URL=http://host.docker.internal:47771
