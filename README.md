# exitwidth

**Borrow against a long-tail Solana token, up to what the market can actually absorb.**

A token can be worth $50K on paper and still only $8K if you try to sell it. exitwidth sets each
token's loan-to-value from that second number: how much can be sold across every DEX pool within
a loss bound (the *exit width*), cut further by how often tokens that looked like this one have
crashed before, including pools that have since died. The basis of every number is on screen.

> Work in progress for the Coingecko API × Superteam **Long Tail** hackathon (1–15 Dec 2026),
> Trading & Financial Markets track. Nothing here is audited. Do not use real funds.

## Status

| part | state |
|---|---|
| liquidity history check (`scripts/check-liquidity-history.mjs`) | written, waiting for an API key |
| exit width + LTV model | not started |
| crash replay (USELESS, 2026-09-05→06) | data picked, not started |
| Solana program (deposit / borrow / liquidate) | not started |
| app | not started |

## How the LTV is set (draft)

```
LTV = max(0, min(LTV_vol, LTV_crash))
LTV_vol   = exp(-c · σ · sqrt(T)) - β      T = position / exit width per day
LTV_crash = 1 - Q_α(max drawdown over H, similar tokens incl. dead pools) - β
LTV = 0 if mint or freeze authority is live, or holders are too concentrated
```

`LTV_vol` follows RiskDAO / B.Protocol's [SmartLTV](https://github.com/backstop-protocol/smart-ltv)
(MIT). `LTV_crash` is the long-tail part: a base rate from tokens that already died, which only a
data source that keeps dead pools can give.

## How Coingecko API is used

To be filled in as the build lands: pool liquidity and OHLCV across DEXes, token security and
holders, megafilter for the comparison cohort, history of pools that no longer trade.

## How Solana is used

To be filled in: a program that stores each token's LTV (signed by a keeper, checked for
freshness and jumps), takes deposits, lends USDC and liquidates through Jupiter.

## Setup

```bash
cp .env.example .env   # add your Coingecko API key
node scripts/check-liquidity-history.mjs
```

## Built with

- [hl-price-guard](https://github.com/fabrknt/hl-price-guard): freshness, reference and jump
  checks and the rolling exposure cap, used for the keeper-signed price (Rust crate, planned).
