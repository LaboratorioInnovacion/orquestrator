FROM node:24.16.0-bookworm-slim AS engram
ARG TARGETARCH
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && case "$TARGETARCH" in \
      amd64) digest=e2150199005ebb5b8177eae293497f5e9e798891b31e1a10d1ac5c68e0a57738 ;; \
      arm64) digest=adb1ddc2d89e02d15df55618f40f44cc1d919614ce9b06f0db2194afbff6230a ;; \
      *) exit 2 ;; \
    esac \
    && curl --fail --silent --show-error --location "https://github.com/Gentleman-Programming/engram/releases/download/v3.8.0/engram_3.8.0_linux_${TARGETARCH}.tar.gz" -o /tmp/engram.tgz \
    && printf '%s  %s\n' "$digest" /tmp/engram.tgz | sha256sum -c - \
    && tar -xzf /tmp/engram.tgz -C /usr/local/bin engram

FROM node:24.16.0-bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends espeak-ng \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --chown=node:node package.json package-lock.json ./
RUN npm ci --omit=dev --cache /tmp/npm-cache && rm -rf /tmp/npm-cache
COPY --chown=node:node packages ./packages
COPY --chown=node:node services ./services
COPY --chown=node:node integrations ./integrations
COPY --from=engram /usr/local/bin/engram /usr/local/bin/engram
COPY deploy/licenses/engram.txt /usr/local/share/licenses/engram/LICENSE
RUN install -d -o node -g node -m 0700 /app/data
USER node
ENV NODE_ENV=production HOST=0.0.0.0 PORT=3000 SQLITE_PATH=/app/data/orquestrator.sqlite ENGRAM_BINARY=/usr/local/bin/engram ENGRAM_DATA_DIR=/app/data/engram
EXPOSE 3000
CMD ["node", "--import", "tsx", "services/orchestrator/server.ts"]
