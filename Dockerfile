# The public screen: lookups for any token (CoinGecko + Jupiter), the recorded USELESS case and
# devnet run, no devnet access. Needs COINGECKO_API_KEY as a secret at run time.
FROM node:24-slim
WORKDIR /app
COPY package.json ./
COPY engine engine
COPY app app
COPY scripts/solana-lite.mjs scripts/
# The comparison tokens' daily bars as fetched for the docs (node scripts/fetch-cohort.mjs, 3 Dec
# 2026), so that the image builds in seconds and its settings match the docs. Not in git.
COPY data/raw/d_*.json data/raw/
ENV SELLABLE_PUBLIC=1 PORT=8080 NODE_NO_WARNINGS=1
EXPOSE 8080
USER node
CMD ["node", "app/server.ts"]
