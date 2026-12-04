# Sellable

**Borrow against what you can actually sell.**

A long-tail token can be worth $50K on paper and still fetch only $8K if you try to sell it. Most
lenders either refuse such tokens or set their loan-to-value by hand. Sellable sets it from data,
token by token:

1. **Exit width**: how much of the token can be sold across every DEX pool on Solana while losing
   no more than a set amount to price impact.
2. **Crash base rate**: how far tokens that looked like this one have fallen over the time it
   would take to sell, counting the ones whose pools have since died.
3. **Hard stops**: no loan at all while the mint or freeze authority is live, or while a few
   wallets hold most of the supply.

The loan limit is the smaller of what these allow, and every input behind it is on screen. The
same numbers set a perp market: maintenance and initial margin, liquidation fee and how far the
price may move per slot, so that one side's open interest can be liquidated through the exit.

> Work in progress for the Coingecko API × Superteam **Long Tail** hackathon (1–15 Dec 2026),
> Trading & Financial Markets track. Everything in this repository was written from 1 Dec 2026.
> Unaudited. Do not use real funds.

## Status

| part | state |
|---|---|
| shared model: exit width, crash base rate, lending LTV, perp settings, pool depth from trades ([`engine/model.ts`](engine/model.ts)) | first version, 13 tests |
| crash replay ([`engine/replay.ts`](engine/replay.ts)) | runs on USELESS; the main pool's past depth is rebuilt from its trades |
| liquidity history check ([`scripts/check-liquidity-history.mjs`](scripts/check-liquidity-history.mjs)) | run 3 Dec: no liquidity events for Solana pools; trades are available |
| replay on Percolator in LiteSVM ([`percolator/`](percolator/)) | first version: one long per market, USELESS |
| keeper (computes and signs each token's numbers) | not started |
| Solana programs (perp market setup; lending) | not started |
| app ([`app/`](app/)) | first screen, local: the USELESS crash played through both replayed markets (20x and Sellable's settings, `app/replay.json` from `node engine/export-replay.ts`); pick a token, see its perp settings and why, open a Percolator market with them on devnet (`node --env-file=.env app/server.ts`) |

First replay (`npm run replay`): USELESS fell 45% between 09-05 17:00 and 09-06 09:00 UTC.
With $250K of open interest allowed, the model sets maintenance margin at 23%, initial margin at
27% (3.7x) and a liquidation fee of 8.1%. A $100K long opened at the peak:

| market | margin | outcome |
|---|---|---|
| 20x (IM 5%, MM 2.5%) | $5,000 | liquidated at −2.4%, 3.2% impact, **$1,045 shortfall** for the insurance fund |
| Sellable's settings | $27,070 | liquidated at −6.9%, 3.1% impact, trader keeps $9,796, **insurance pays $0** |

**Past pool depth.** Coingecko has no liquidity-event history for Solana pools ("Liquidity events
are not tracked for this network or DEX"), so Sellable rebuilds a constant-product pool's depth
from its trades: between two consecutive trades in the same direction, the log of the average
price moves by `-(tokens added) / B`, which gives the pool's token side `B` (`impliedTokenSideUsd`). Checked
against today's published reserve of the main USELESS pool on Raydium: $2.566M rebuilt from 15
minutes of trades, $2.569M published.

What it showed: through the 45% fall the Raydium pool stayed between $4.7M and $5.2M. Its LPs did
not leave during the crash, so in this case the exit did not narrow; the price fell through a pool
of about the same depth.

Still approximate: the Orca and Meteora pools are concentrated, where trades show depth near the
price rather than reserve; they stay at today's reserve scaled by `sqrt(price then / price now)`.
The comparison cohort is 33 listed tokens with no dead pools yet.

**On Percolator** ([`percolator/`](percolator/)): the same crash, replayed through
percolator-prog's compiled program in LiteSVM. A $100K long opened every hour for a day, each
followed for 24 hours:

| market | longs liquidated | insurance fund paid | maker's DEX impact | liquidation fees | fees − impact |
|---|---|---|---|---|---|
| 20x (max price move 40 bps/slot) | 20 of 23 | $6,222 (5 longs bankrupt) | $77,238 | $6,044 | **−$71,195** |
| Sellable's settings (3.7x) | 23 of 23 | $0 | $28,451 | $79,109 | **+$50,658** |

Percolator refuses at market creation any price cap that lets the price move past the maintenance
margin between cranks, and it liquidates only after its price has caught up with the oracle. What
it does not see is the exit: the maker on the other side unwinds its hedge through thin DEX pools.
With 20x the insurance fund pays for five bankrupt longs and the fees cover less than a tenth of
the exit's cost; with Sellable's settings nothing reaches the fund and the fees cover all of it.
After the first liquidation Percolator takes no new positions on the asset until the opposite side
has drained (auto-deleveraging); the replay gives each long its own market for that reason.

Still open: every Sellable long is partly liquidated at some point, about a fifth of the closed
notional while the price was *above* entry. Percolator counts open profit as margin only as far as
the losing side has posted backing, and these replays post none, so a rise raises the requirement
while the margin stays put. How the settings were derived, and an earlier version that set
maintenance margin at 30%: [`docs/ltv-model.md`](docs/ltv-model.md).

## How the LTV is set

```
LTV       = max(0, min(LTV_vol, LTV_crash))
LTV_vol   = exp(-c · σ_d · sqrt(T)) - β        T = position size / exit width per day
LTV_crash = 1 - Q_α(max drawdown over T, similar tokens incl. dead pools) - β
LTV       = 0 if mint or freeze authority is live, holders are too concentrated,
              or pools against SOL / USDC / USDT are too thin
```

`LTV_vol` follows RiskDAO / B.Protocol's [SmartLTV](https://github.com/backstop-protocol/smart-ltv)
(MIT). `LTV_crash` is the long-tail part. In the worked example in the model doc, volatility alone
allows 54% and the crash base rate cuts it to 20%. For long-tail tokens the crash side usually
decides. Definitions, the example and the known weaknesses are in
[`docs/ltv-model.md`](docs/ltv-model.md).

## How Coingecko API is used (planned)

| need | endpoint |
|---|---|
| every pool a token trades in, with reserves | `/onchain/networks/solana/tokens/{address}/pools`, pool data |
| price history for volatility and drawdowns | pool OHLCV (minute and second bars) |
| pool depth over time for the replay | `/onchain/networks/solana/pools/{pool}/trades/range` (Analyst); liquidity events are not tracked for Solana |
| mint / freeze authority, holder concentration | token info, top holders |
| the comparison cohort, including dead pools | onchain megafilter, pools by creation time |

## How Solana is used (planned)

- A program stores each token's LTV in an account, written by a keeper that signs it. The program
  checks the signature, how fresh the number is, and a hard ceiling before it lends.
- Users connect a wallet, deposit a token and borrow USDC against it.
- Liquidations sell through Jupiter, sized to fit inside the exit width.

## Setup

Node 23.6 or later (runs TypeScript directly). No dependencies.

```bash
npm test                                  # model tests
node scripts/fetch-free-data.mjs useless  # free GeckoTerminal data into data/raw (git-ignored)
npm run replay                            # the USELESS replay above
cp .env.example .env                      # add a Coingecko API key (Analyst plan or above), then:
node --env-file=.env scripts/fetch-trades.mjs useless   # trade samples for the past pool depth
npm run replay                            # now with the rebuilt depth
node engine/percolator-report.ts percolator/results/useless_20x.json percolator/results/useless_sellable.json
node --env-file=.env scripts/check-liquidity-history.mjs
```

The replay also reads daily bars of comparison tokens from `data/raw/d_<SYMBOL>.json`; a script to
fetch them is still to come.

## Built with

- [hl-price-guard](https://github.com/fabrknt/hl-price-guard) (planned): freshness, reference and
  jump checks and the rolling exposure cap, applied to the keeper-signed price through a Rust
  crate in that repository.

## How this was made

Written with Claude Code (AI). Design choices, the model and the data checks are reviewed by the
author; what has and has not been verified is stated in the status table and the docs.
