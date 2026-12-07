# Sellable's recorder (recorder/recorder.mjs): its own Fly app with a volume at /data.
FROM node:24-slim
WORKDIR /app
COPY scripts/track-record.mjs scripts/feed-keeper.mjs scripts/solana-lite.mjs scripts/
COPY recorder/recorder.mjs recorder/
# The boards kept before the recorder (git archive origin/board-log boards | tar -x -C recorder/seed --strip-components=1).
COPY recorder/seed recorder/seed
ENV DATA=/data PORT=8080 NODE_NO_WARNINGS=1
EXPOSE 8080
CMD ["node", "recorder/recorder.mjs"]
