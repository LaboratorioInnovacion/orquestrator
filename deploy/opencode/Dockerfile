FROM node:24.16.0-bookworm-slim
RUN npm install -g --omit=dev --cache /tmp/opencode-npm opencode-ai@1.19.6 \
    && rm -rf /tmp/opencode-npm \
    && install -d -o node -g node -m 0700 /var/lib/opencode /var/lib/opencode/workspace
USER node
WORKDIR /var/lib/opencode/workspace
ENV XDG_DATA_HOME=/var/lib/opencode/data XDG_CONFIG_HOME=/var/lib/opencode/config \
    XDG_STATE_HOME=/var/lib/opencode/state XDG_CACHE_HOME=/var/lib/opencode/cache
CMD ["opencode", "--pure", "serve", "--hostname", "127.0.0.1", "--port", "4096"]
