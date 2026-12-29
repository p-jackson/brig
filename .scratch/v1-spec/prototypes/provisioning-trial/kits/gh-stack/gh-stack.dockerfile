# syntax=docker/dockerfile:1
FROM scratch
ADD --chmod=0755 --chown=1000:1000 \
    --checksum=sha256:957e822cfa7e435cd84a297cd96c419b58e51e3ac58be249762c24bd9e45099b \
    https://github.com/github/gh-stack/releases/download/v0.3.0/linux-amd64 \
    /home/agent/.local/share/gh/extensions/gh-stack/gh-stack
COPY --chown=1000:1000 manifest.yml /home/agent/.local/share/gh/extensions/gh-stack/manifest.yml
ENV GH_STACK_NO_UPDATE_NOTIFIER=1
