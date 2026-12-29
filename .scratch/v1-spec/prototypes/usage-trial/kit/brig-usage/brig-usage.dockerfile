# syntax=docker/dockerfile:1
FROM scratch
COPY skills/brig-work /usr/share/brig-usage/skills/brig-work
COPY skills/brig-review-interface /usr/share/brig-usage/skills/brig-review-interface
ENV CLAUDE_CODE_ENABLE_TELEMETRY=1
ENV OTEL_METRICS_EXPORTER=otlp
ENV OTEL_LOGS_EXPORTER=otlp
ENV OTEL_EXPORTER_OTLP_PROTOCOL=http/protobuf
ENV OTEL_EXPORTER_OTLP_ENDPOINT=http://host.docker.internal:47921
