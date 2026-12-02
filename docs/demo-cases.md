# Replay cases (picked 2 Dec 2026)

The demo replays real crashes to show the price falling, the exit narrowing, the LTV dropping
with it, and the liquidation still fitting inside the exit. Prices from GeckoTerminal; times in
UTC; drops are peak to the following low.

## Data window

The free GeckoTerminal API returns price history for the past 180 days only (from about
2026-06-05 as of 2 Dec), and that window moves forward a day at a time. Older collapses such as
LIBRA (Feb 2025) can no longer be fetched without a paid key. Hourly bars are available for every
case below; 5-minute bars were confirmed back to 2026-09-06.

## Cases

| role | token | what happened | drop | main pools |
|---|---|---|---|---|
| main | **USELESS** `Dz9mQ9NzkBcCsuGPFJ3r1bS4wgqKMHBPiVuniW8Mbonk` | fell after a 2.5-day run-up | 0.319 → 0.177, **−45% in 16 h** (09-05 17:00 → 09-06 09:00) | [Raydium](https://www.geckoterminal.com/solana/pools/Q2sPHPdUWFMg7M7wwrQKLrn619cAucfRsmhVJffodSp), [Orca](https://www.geckoterminal.com/solana/pools/HsQGWEh3ib6w59rBh5n1jXmi8VXFBqKEjxozL6PGfcgb), [Meteora](https://www.geckoterminal.com/solana/pools/8ztFxjFPfVUtEf4SLSapcFj8GW2dxyUA9no2bLPq7H7V) |
| slow | **ZEREBRO** `8x5VqbHA8D7NkD52uNuS5nnt3PwA8pLD34ymskeSo2Wn` | three-day slide | 0.0588 → 0.0204, **−65% in 62 h** (10-16 → 10-18) | [Raydium](https://www.geckoterminal.com/solana/pools/3sjNoCnkkhWPVXYGDtem8rCciHSGc9jSFZuUAzKbvRVp) (others small) |
| slow | **VINE** `6AJcP7wuLwmRYLBNbi825wgguaPsWzPBEHcHndpRpump` | tripled, then fell for four days | 0.0149 → **−58% in 90 h** (11-15 → 11-19) | [Raydium](https://www.geckoterminal.com/solana/pools/58fzJMbX5PatnfJPqWWsqkVFPRKptkbb5r2vCw4Qq3z9), [Meteora](https://www.geckoterminal.com/solana/pools/73sWxVfZD5fWcMLgBN7L7ppx197qbGS5Si1fEajzE5AL) |
| spike | **CLOUD** `CLoUDKc4Ane7HeQcPpE3YHnznRxhMimJ4MyaUqyHFzAu` | 3.2× in an hour on thin volume, then gave it back | 0.141 → 0.064, **−54% in ~40 h** (11-13 → 11-14) | [Meteora](https://www.geckoterminal.com/solana/pools/F1KKNyUCsQcZLRjwQ4abX6Ri8gDAQ46nHwSHFKA5sFQv), [Orca](https://www.geckoterminal.com/solana/pools/FDMeG7GkvGixYyevUZ9y33xWsStk3B3Xk8v9X1CdoLcs) |
| control | **TRUMP** `6p6xgHyF7AeE6TZkSmFsko444wqoP15icUSqi2jfGiPN` | fell with the whole market after 08-22 | 3.64 → 2.26, **−41% in 90 h** (08-22 → 08-25) | [Meteora](https://www.geckoterminal.com/solana/pools/3C5YE97HADPDxZehYq9Cis8AXr9aNyrUsczKzE1nDbW9), [Meteora](https://www.geckoterminal.com/solana/pools/9d9mb8kooFfaD3SctgZtkxQypkshx6ezhbKio89ixyy2), [Raydium CLMM](https://www.geckoterminal.com/solana/pools/CRoTdDUM3NJGbuvB7Vr9rhmRxnSswMjnTLC1ANjhwsdq), [Orca](https://www.geckoterminal.com/solana/pools/5WrgXzWiz93g4L5XBmr3ggMybW5gfL7drNAKoQMgpDHc) |

## Why these

- **USELESS** is the main case: three DEXes each with real depth, so "exit width across all pools"
  means something, and the fall took 16 hours, long enough for an LTV to step down on 5-minute
  bars.
- **ZEREBRO and VINE** show an LTV catching up with a slow slide, but almost all their depth is in
  one pool.
- **CLOUD** is the most long-tail shape: a crowd arrives on a thin pool and leaves.
- **TRUMP** is the control: down 41% but still deep across four pools, so the exit stays open and
  the LTV does not collapse.

## Limits

- **Past reserves are not in the free API.** `reserve_in_usd` is today's value only. Rebuilding
  the exit width at the time of each crash needs liquidity events or trades from the paid API
  (checked by `scripts/check-liquidity-history.mjs`), or the pool accounts read back on chain.
- **Meteora DLMM pools with one-sided liquidity report large reserves** that cannot absorb a sale.
- **Nearly every drop found in the window followed a run-up.** A liquidity-pull rug with several
  pools inside the last 180 days was not found.
- The cases are market events used to test a model; naming a token here says nothing about its
  team or project.
