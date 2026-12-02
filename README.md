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

The loan limit is the smaller of what these allow, and every input behind it is on screen.

> Work in progress for the Coingecko API × Superteam **Long Tail** hackathon (1–15 Dec 2026),
> Trading & Financial Markets track. Everything in this repository was written from 1 Dec 2026.
> Unaudited. Do not use real funds.

## Status

| part | state |
|---|---|
| LTV model | drafted in [`docs/ltv-model.md`](docs/ltv-model.md), not coded |
| crash replay | cases picked in [`docs/demo-cases.md`](docs/demo-cases.md), not built |
| liquidity history check ([`scripts/check-liquidity-history.mjs`](scripts/check-liquidity-history.mjs)) | written, not yet run (needs an API key) |
| keeper (computes and signs each token's LTV) | not started |
| Solana program (deposit, borrow, liquidate) | not started |
| app | not started |

The open question that decides the demo: whether past pool liquidity can be rebuilt from
Coingecko data. The free API only returns today's reserves; the check script tests the paid
endpoints on the main replay case.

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
| liquidity over time for the replay | pool liquidity events and trades (to be confirmed) |
| mint / freeze authority, holder concentration | token info, top holders |
| the comparison cohort, including dead pools | onchain megafilter, pools by creation time |

## How Solana is used (planned)

- A program stores each token's LTV in an account, written by a keeper that signs it. The program
  checks the signature, how fresh the number is, and a hard ceiling before it lends.
- Users connect a wallet, deposit a token and borrow USDC against it.
- Liquidations sell through Jupiter, sized to fit inside the exit width.

## Setup

```bash
cp .env.example .env   # add your Coingecko API key
node scripts/check-liquidity-history.mjs
```

Requires Node 20 or later. No dependencies yet.

## Built with

- [hl-price-guard](https://github.com/fabrknt/hl-price-guard) (planned): freshness, reference and
  jump checks and the rolling exposure cap, applied to the keeper-signed price through a Rust
  crate in that repository.

## How this was made

Written with Claude Code (AI). Design choices, the model and the data checks are reviewed by the
author; what has and has not been verified is stated in the status table and the docs.
