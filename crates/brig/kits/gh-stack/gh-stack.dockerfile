# syntax=docker/dockerfile:1
FROM scratch AS amd64
ADD --chmod=0755 --chown=1000:1000 \
    --checksum=sha256:957e822cfa7e435cd84a297cd96c419b58e51e3ac58be249762c24bd9e45099b \
    https://github.com/github/gh-stack/releases/download/v0.3.0/linux-amd64 \
    /home/agent/.local/share/gh/extensions/gh-stack/gh-stack

FROM scratch AS arm64
ADD --chmod=0755 --chown=1000:1000 \
    --checksum=sha256:803ec91eeba9b2ac38827e299a79830fe75ca7284f0c28d60e6a2704bb34ed13 \
    https://github.com/github/gh-stack/releases/download/v0.3.0/linux-arm64 \
    /home/agent/.local/share/gh/extensions/gh-stack/gh-stack

FROM ${TARGETARCH}
COPY --chown=1000:1000 manifest.yml /home/agent/.local/share/gh/extensions/gh-stack/manifest.yml
