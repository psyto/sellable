# The public screen: lookups for any token (CoinGecko + Jupiter), the recorded USELESS case and
# devnet run, no devnet access. Needs COINGECKO_API_KEY as a secret at run time.
FROM node:24-slim
WORKDIR /app
COPY package.json ./
COPY engine engine
COPY app app
COPY scripts/fetch-cohort.mjs scripts/
# The comparison tokens' daily bars, from the free GeckoTerminal API (about 3 minutes).
RUN node scripts/fetch-cohort.mjs
ENV SELLABLE_PUBLIC=1 PORT=8080 NODE_NO_WARNINGS=1
EXPOSE 8080
USER node
CMD ["node", "app/server.ts"]
