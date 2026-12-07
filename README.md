# Sellable board log

Every hourly long-tail board from [sellable-perps.fly.dev](https://sellable-perps.fly.dev), as
`GET /api/board` returned it: Solana's trending tokens on CoinGecko, each with how much of it can
be sold at 5% loss (Jupiter), the max leverage and loan-to-value for $50K a side, or why it gets
no market. One JSON line per board in `boards/<UTC day>.jsonl`, appended by
`.github/workflows/board-log.yml` on `main`.

It is kept so that the board's verdicts can be checked against what happened next.
Started 7 Dec 2026. The 6 Dec 08:42 UTC board is the copy kept in `app/static/board.json` on `main`;
the other boards before 7 Dec were not kept.
