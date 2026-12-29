# syntax=docker/dockerfile:1
FROM scratch
COPY --chmod=0755 bin/repo-tool /usr/local/bin/repo-tool
COPY skills/repo-skill /usr/share/repo-kit/skills/repo-skill
ENV REPO_KIT_MARK=from-repo-kit
