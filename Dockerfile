# The public screen: lookups for any token (CoinGecko + Jupiter), the recorded USELESS case and
# devnet run, no devnet access. Needs COINGECKO_API_KEY as a secret at run time.
# The borrow limit tool (lend/examples/borrow_limit.rs, for /lend): the lend program's crate built
# natively with LiteSVM; it runs the programs' bytes as deployed on devnet, fetched at run time.
FROM rust:1-slim-bookworm AS lend
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY feed feed
COPY lend/Cargo.toml lend/Cargo.lock lend/
COPY lend/src lend/src
COPY lend/examples lend/examples
RUN cd lend && cargo build --release --example borrow_limit

FROM node:24-slim
WORKDIR /app
COPY package.json ./
COPY engine engine
COPY app app
COPY scripts/solana-lite.mjs scripts/pools.mjs scripts/
# The comparison tokens' daily bars as fetched for the docs (node scripts/fetch-cohort.mjs, 3 Dec
# 2026), so that the image builds in seconds and its settings match the docs. Not in git.
COPY data/raw/d_*.json data/raw/
COPY --from=lend /src/lend/target/release/examples/borrow_limit /usr/local/bin/borrow_limit
ENV BORROW_LIMIT_BIN=/usr/local/bin/borrow_limit
ENV SELLABLE_PUBLIC=1 PORT=8080 NODE_NO_WARNINGS=1
EXPOSE 8080
USER node
CMD ["node", "app/server.ts"]
