# LTV model (draft, 2 Dec 2026)

How Sellable turns CoinGecko data into a loan-to-value for one long-tail Solana token. The
formulas are coded in `engine/model.ts`; numbers in the worked example are illustrative.

## Inputs

From CoinGecko, per token: every pool and its `reserve_in_usd`, minute OHLCV per pool, top
holders, mint and freeze authority. For the cohort: the same for comparable tokens, including
pools that no longer trade.

Since 28 Dec 2026 the mint and freeze authority come from the mint on mainnet; without CoinGecko
(its key ends on 31 Dec 2026) every input comes from the chain: see the README's "After CoinGecko".

## 0. Hard stops (LTV = 0)

- Mint authority or freeze authority is live. A live freeze authority can block the transfer a
  liquidation needs.
- The top 10 holders, excluding pools and locks, hold more than a threshold.
- Pools paired with SOL, USDC or USDT hold less than a floor in total.

## 1. Exit width E(L)

The USD amount that can be sold while losing at most `L` to price impact.

```
constant-product pool i:  R_i = reserve_in_usd_i / 2   (the token side)
                          average impact of selling x is x / (R_i + x),
                          so x_i(L) = R_i · L / (1 - L)
concentrated pool i:      x_i(L) = h · R_i · L / (1 - L)    (h = haircut, starting at 0.5)

E_res(L) = Σ x_i(L)       over pools paired with SOL, USDC, USDT
E_amh(L) = L / λ          λ = median of |minute return| / minute volume (Amihud)
E(L)     = min( 10th percentile of E_res(L) over 7 days, E_amh(L) )
```

The 10th percentile is there because a liquidation can be forced at the thinnest moment, not the
average one.

**Today, the router is measured instead (4 Dec 2026).** For a token looked up now, `E(L)` is what
Jupiter's router sells: the largest sale into SOL whose average price is within `L` of a $100
sale's, found by bisecting quotes (`engine/jupiter.ts`). `E_res` and `E_amh` stay for the past,
which a router cannot be asked about. Checked against the router on 7 tokens
(`scripts/check-exit-vs-jupiter.ts`, `L` = 5%):

| token | E_res | E_amh (main pool's volume) | E_amh (all pools' volume) | Jupiter |
|---|---|---|---|---|
| WIF | $100,391 | $18,086 | $18,086 | $105,328 |
| BONK | $2,636 | $10,942 | $14,951 | $62,629 |
| POPCAT | $58,678 | $5,053 | $8,990 | $70,552 |
| PENGU | $49,553 | $11,121 | $29,219 | $197,403 |
| FARTCOIN | $126,089 | $12,438 | $20,668 | $175,232 |
| USELESS | $70,734 | $23,609 | $36,578 | $141,105 |
| MOODENG | $46,585 | $6,489 | $6,489 | $46,749 |

The Amihud bound was 3 to 10 times below the router on every token, even with every pool's
volume: a 5-minute return is set by the whole market (other pools, aggregators, exchanges) while
the volume is one venue's. `E_res` matches the router where one constant-product pool holds the
depth (WIF, MOODENG) and falls short where depth is spread over venues it does not count. Both
are conservative; the replay's peak setting (`E_res` rebuilt from trades, $154K) is therefore a
lower bound.

**Past reserves.** CoinGecko keeps no liquidity-event history for Solana pools, only today's
`reserve_in_usd`. For a constant-product pool the reserve at any past time can be rebuilt from its
trades. Adding `dx` tokens to a pool holding `B` moves the log price by about `-2·dx/B`, and a
trade's average price before the fee is the geometric mean of the prices before and after it, so
for two consecutive trades

```
log(avg_{i+1} / avg_i) = -(dx_i + dx_{i+1}) / B
```

Each pair of trades in the same direction gives one `B`; the median over a 15-minute sample is
the estimate. Pairs in opposite directions are left out: a buy then a sell nets to almost no flow,
and any leftover noise reads as a very thin pool. On the main USELESS pool this gives $2.566M
against a published $2.569M. Concentrated pools show their depth near the price this way, not
their reserve.

## 2. Time to sell

`T = D / E(β)` days, where `D` is the largest position the market will accept (SmartLTV's `d`)
and `β` the liquidation discount. This assumes pools refill about once a day, which is not yet
tested for memecoins.

## 3. Two limits, take the smaller

```
LTV_vol   = exp(-c · σ_d · sqrt(T)) - β
            σ_d = daily volatility from minute bars, the larger of the 7-day and 30-day values
            c   = confidence factor
LTV_crash = 1 - Q_α(maxDD over T) - β
            Q_α = the drawdown over T that a share α of similar tokens exceeded,
                  dead pools included
LTV       = max(0, min(LTV_vol, LTV_crash))
```

`LTV_vol` is SmartLTV's formula. `LTV_crash` replaces a fixed crash assumption (Chaos Labs uses
−50% / −35% / −15% by market-cap tier) with what similar tokens actually did. Keeping dead pools
in the cohort puts rugs and abandoned tokens into the tail instead of dropping them as missing
data. The plan is to group the cohort by token age, exit-width band, holder concentration and DEX.
**What the code does today:** one cohort for every token, 33 listed Solana tokens whose pools
held over $100K on 3 Dec 2026 (`scripts/fetch-cohort.mjs`), the token itself left out, no dead
pools yet. Being survivors, they likely understate the tail.

## Worked example

Pools paired with SOL/USDC hold $200K in total, `β = 0.10`.

- The token side of those pools is half, $100K, so `E(0.1) = 100K × 0.1 / 0.9 ≈ $11.1K` per day.
- For `D = $50K`, `T ≈ 4.5` days.
- With `σ_d = 0.15` and `c = 2`: `LTV_vol = e^(-0.64) - 0.1 ≈ 0.43`.
- If 1% of similar tokens fell more than 70% over 4.5 days: `LTV_crash = 1 - 0.70 - 0.10 = 0.20`.
- **LTV = 0.20.** The crash side decides.

## Perp settings from the same numbers

For a perp market that allows `OI` USD of open interest on one side (`engine/model.ts`,
`perpSettings`), on a venue that closes liquidated positions at the oracle price, as Percolator
does:

```
impact = OI / (R + OI),  R = E·(1−L)/L     selling the whole OI cap through the exit in one go
liquidation fee = impact + liquidator margin
MM  = Q_α(maxDD over H) + liquidation fee   H = the venue's liquidation time (12 h by default)
IM  = MM + Q_α(maxDD over the price delay)  a new position survives the delay first
max price move per slot = 2 × (99.9th percentile of |5-minute move|) / 750 slots, at least 1 bp
```

Two different costs, paid by two different things:

- **The trader's margin covers the fall while the venue liquidates.** Percolator closes a
  position in several partial steps, after its price has caught up with the oracle. In the USELESS
  replay with 20x settings this took a median of 3.2 hours and up to 23 hours, and the price fell a
  further 14% at worst between the first and the last step. Whatever the margin does not cover,
  the insurance fund pays.
- **The liquidation fee covers the exit.** The program does not sell on a DEX; the maker on the
  other side does, when it unwinds its hedge. The fee is sized from the exit width so that it
  pays for that sale. In Percolator the fee goes to the insurance fund unless
  `liquidation_cranker_share_bps` sends it to the keeper; the maker should run the keeper or be
  paid from it.

An earlier version sized MM from the time to sell the whole OI through the exit (39 hours for
USELESS at a $250K cap), which put MM at 30%. That mixed the two costs and liquidated longs early.

These map to Percolator's `InitMarket` fields `maintenance_margin_bps`, `initial_margin_bps`,
`liquidation_fee_bps` and `max_price_move_bps_per_slot`. Percolator also refuses settings whose
`max_price_move_bps_per_slot × max_accrual_dt_slots` plus the fee could exceed MM, and needs
`min_nonzero_mm_req` of 10 or more once there is a fee. Under one day `Q_α` scales the one-day
value by `sqrt(days)` until intraday cohort data is in; between whole days it interpolates. With
no sample long enough, `Q_α = 1`: no leverage.

**Open profit and high margins.** Percolator counts a position's open profit toward margin only
as far as the losing side has posted backing. Without backing, a rise raises the maintenance
requirement (a share of a larger notional) while the margin stays put, so a long with a high MM is
partly liquidated on the way up. The replays so far post no backing.

## 4. On chain

The keeper writes `{mint, ltv_bps, E, σ_d, Q_α, D, updated_at, hash of inputs}` and signs it. The
program checks the signature, that the update is at most about 15 minutes old (SmartLTV allows a
day, which is too long here), and that `ltv_bps` is under a hard ceiling. `LTV_vol` can be
recomputed on chain from `σ_d`, `E` and `D` in fixed point as a cross-check.

What is built (feed/, lend/): the keeper writes the LTV and, beside it, the same model's LTV at
95% down to 20% of the measured exit (a thinner exit means longer to sell the cap: a deeper crash
and a wider volatility bound). Sellable lend counts its registered pools in each borrow; where
they take less than the feed's exit, the loan gets the table's LTV at that share. It only ever
lowers the LTV, and only for new loans: liquidation keeps the feed's terms.

## Known weaknesses

- **Concentrated liquidity is not reserve.** Liquidity outside the current range sits in one
  asset, and depth near the price can be far thicker or thinner than constant product. `h` can be
  wrong either way; reading ticks over RPC would fix it.
- **Reserves can be pumped.** Liquidity added just before measurement and pulled afterwards
  inflates `E`. The 10th percentile and the Amihud bound help; unlocked liquidity can still vanish
  at liquidation. The cost of inflating `E` should be compared with what it lets someone borrow.
- **Pools are not independent.** The same LPs sit in several pools, all thin out together in a
  crash, and token-to-token pairs fall with the token. `Σ` is an upper bound.
- **σ misses jumps**, which is why `LTV_crash` exists; but `Q_α` moves a lot with how the cohort
  is defined and how small it is, and survivorship in the data source still matters.
- **The price comes from the same thin pools** used to measure the exit, and CoinGecko has its own
  delay and pools it does not track.
- **Liquidators need a margin.** If all of `β` goes to price impact they earn nothing, so `E`
  should be measured at some `L < β`.

## Sources

- RiskDAO / B.Protocol, SmartLTV: <https://github.com/backstop-protocol/smart-ltv>
  (formula in `src/core/SmartLTV.sol`, MIT).
- Chaos Labs, Aave supply and borrow cap methodology:
  <https://governance.aave.com/t/chaos-labs-updated-supply-and-borrow-cap-methodology/11602>,
  later replaced by
  <https://governance.aave.com/t/chaos-labs-supply-cap-methodology/12842>.
