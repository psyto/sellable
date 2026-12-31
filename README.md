# Sellable

**Volume is not exit. What any Solana token can actually be sold for, and the leverage and the loan it can carry: for perp markets and lenders, by API and on-chain.**

[![tests](https://github.com/psyto/sellable/actions/workflows/tests.yml/badge.svg)](https://github.com/psyto/sellable/actions/workflows/tests.yml)

**Try it: https://sellable-perps.fly.dev** · **Videos**: [pitch and demo, 2:48](https://youtu.be/-OAKLYoJXX4) · [how it works, 2 min](https://youtu.be/HEfOUOhIL14) · [the Percolator pitch, 3 min](https://youtu.be/XiDYtsDNepM) (Perps and Prediction Markets)

![Two trending tokens in December 2026, their price over the 72 hours after Sellable's verdict, on the same scale. SATINU: $3.0M traded, $3.7K sellable, no market; it fell to almost nothing within a day and ended 100% down. FARTCOIN: $1.5M traded, $135K sellable, a market at 4.6x; it stayed level, its lowest 1% below the verdict](docs/img/case.png)

On 7 Dec 2026, **SATINU** traded $3.0M in a day through a pool holding $147K. It looked liquid.
Sellable measured what could actually be sold for at most 5% loss, **$3.7K**, and gave it no
market. Within 72 hours its price fell **99.96%**. On the same board, **FARTCOIN** traded half as
much, but **$135K** could be sold: a market at 4.6x and a 78.6% loan-to-value. Its lowest in 72
hours: **−1%**. Both rows are on the live screen's track record, with the day's trading, the pool
and the sellable amount the board saw when it first judged them.

<img src="docs/img/every-token.png" width="760" alt="Not one lucky call: every token Sellable judged since 6 Dec 2026, 72 hours after the verdict. No market: median lowest price −55%, 44 of 81 lost half or more (one dot per token). A market: −4%, 0 of 11 lost half. Loans at its LTV: 0 of 11 underwater">

**Not one lucky call.** Every token Sellable has judged since 6 Dec, 72 hours on (92 measured,
12 Dec 22:48 UTC): given no market, a median low of −55%, 44 of 81 at half their price or less;
given a market, −4% and none, and no loan at its max loan-to-value would have gone underwater.
[By reason, and 24 hours on](#the-long-tail-right-now).

<sub>Trading, pools and hourly prices: on-chain data provided by [GeckoTerminal](https://www.geckoterminal.com?utm_source=sellable&utm_medium=referral), powered by [CoinGecko API](https://www.coingecko.com/en/api/?utm_source=sellable&utm_medium=referral). Sellable amounts: Jupiter quotes.</sub>

### At a glance

| | |
|---|---|
| **Live** | https://sellable-perps.fly.dev: paste any Solana mint for its settings (about 15 s); the long-tail board, refreshed hourly; the track record; the USELESS crash replayed; the devnet runs, every transaction linked |
| **API** | `GET /api/settings?mint=<mint>&oi=250000` (perp settings, lending LTV, each with its reason) · `/api/board` · `/api/track` · `/api/feed?mint=<mint>` |
| **On Solana** (devnet) | feed, one account per token, written hourly [`8FGT4A…`](https://explorer.solana.com/address/8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox?cluster=devnet) · lending that reads it on every borrow [`2pDLPA…`](https://explorer.solana.com/address/2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h?cluster=devnet) · Percolator matcher that reads it on every fill [`5gnPet…`](https://explorer.solana.com/address/5gnPet2Xn4t5HCyqpdEcmx98AZaW5bNXE781ACaQETZH?cluster=devnet) |
| **CoinGecko API** | trending pools for the board; pools, trades and holders for each token; hourly price bars for the track record ([how](#how-coingeckos-api-is-used)). Its paid key ends on 31 Dec 2026 and is not renewed: without it the site reads the chain alone ([after CoinGecko](#after-coingecko-the-chain-alone)) |
| **Checked against** | what every verdict's token did next ([every board kept](https://sellable-board-log-abd4e6.s3.ap-northeast-1.amazonaws.com/boards/index.json)); real crashes replayed through Percolator's compiled program ([USELESS](#what-it-showed-the-useless-crash-on-percolator)) |
| **For** | perp venues and launchpads listing long-tail tokens, lenders taking them as collateral, traders sizing a position |

![How Sellable fits together. Data: CoinGecko API (trending pools; pools, trades, holders, authorities; hourly price bars) and Jupiter's router (sell quotes at 5% loss). Off-chain: the board every hour, the model (fee, margins, open-interest cap, price cap, max LTV, each with its reason) and the track record every 6 hours. Out: the API and screen, the feed program on Solana written hourly by the keeper, and perp venues, lenders and traders. On Solana, reading the feed: the lending program on every borrow, and Sellable's matcher, which Percolator calls on every fill; a replay harness runs Percolator's compiled program in LiteSVM on real crashes](docs/img/architecture.png)

## The problem

Anyone can now open a perp market on a long-tail token: [Percolator](https://github.com/aeyakovenko/percolator-prog)
takes a margin, a liquidation fee and a price cap per slot, and runs the market. What it cannot
tell you is which numbers to give it. A token can show $50K of liquidity and still fetch $8K when a
liquidated position has to be sold. Set 20x on it, and when it crashes the liquidations come too
late, the insurance fund pays for bankrupt longs, and the liquidation fees do not cover what
unwinding costs.

**Who it is for**: a perp venue or launchpad that wants to list long-tail tokens, whoever
opens a market on [Percolator](https://github.com/aeyakovenko/percolator-prog), and a lender
that wants to take such tokens as collateral. One API call gives
the listing settings for a token (initial and maintenance margin, liquidation fee, open-interest cap,
price cap) and the reasons behind them; for Percolator, the same comes as `InitMarket` arguments.
The same exit gives a lending market its loan-to-value, and shows a trader what a position
costs to unwind before taking it. A Solana program can read the same settings without an API:
every hour they are written on-chain, one account per token, and Sellable's matcher for
Percolator reads them on every fill. Each token's first verdict on the board is checked against
what its price did next.

Sellable sets those numbers token by token, from data:

1. **Exit width**: how much of the token can be sold right now for at most 5% average loss,
   measured on Jupiter's router (and estimated from every pool's reserves and trading, from
   CoinGecko's onchain API). The cost of selling more than that is estimated from this one point
   as a constant-product curve, not measured.
2. **Crash base rate**: the 1-in-100 daily fall of 33 listed Solana tokens, scaled by the square
   root of time to the time Percolator takes to liquidate (assumed 12 hours) and to the oracle
   delay (1 hour).
3. **Hard stops**: no market while the mint or freeze authority is live, while the top 10 holders
   own more than half, or while less than $10K can be sold within the loss limit.

| Percolator setting | Sellable sets it to |
|---|---|
| liquidation fee | the cost of selling the whole open-interest cap through the exit, plus 0.25% for liquidators |
| maintenance margin | the crash over the liquidation time, plus the fee |
| initial margin | maintenance plus the crash over the oracle delay (max leverage = 1 / initial) |
| price cap per slot, crank interval | the largest pair that Percolator's solvency envelope accepts |

<img src="docs/img/hero.png" width="760" alt="The live screen's first view: 'Volume is not exit.' and what happened next, 72 hours after each token first appeared on the board. Two tokens on the same board, SATINU and FARTCOIN, over the 72 hours after the verdict; then, given no market: median −55% at the lowest, 44 of 81 fell to half or less, 0 not measurable. Given a market: median −4%, 0 of 11 fell to half or less, 0 not measurable">

**Try it: https://sellable-perps.fly.dev** — paste any Solana mint for its settings today (about
15 s), play the USELESS crash, see the devnet run with every transaction, and check what the board's verdicts were worth
24 and 72 hours later. The same settings as
JSON: `https://sellable-perps.fly.dev/api/settings?mint=<mint>&oi=250000`. (Opening new devnet
markets runs only locally; a copy without a server: https://psyto.github.io/sellable/.)

> Built for the Solana Foundation **Perps and Prediction Markets** hackathon (Dec 2026), and
> submitted on 13 Dec to **Long Tail**, a CoinGecko API hackathon on Solana with Superteam
> (Trading & Financial Markets track; results 22 Dec), where the long-tail board, the lending
> loan-to-value and the position check are the focus
> ([post on X](https://x.com/psyto/status/2131945350844006524)). Everything in this repository was
> written from 2 Dec 2026 (the first commit), inside Long Tail's 1–15 Dec window. Unaudited.
> Devnet only.

## The long tail right now

![The long-tail board: Solana's 30 trending tokens on CoinGecko; 21 of them get no market (no pool over $100K, mint authority live, top 10 holders over half, or under $10K sellable); for the rest, how much can be sold at 5% loss, the max leverage and the max loan-to-value](docs/img/board.png)

**The long-tail board** (top of the live screen, `GET /api/board`): every hour Sellable takes
Solana's trending pools from CoinGecko and measures each token like a lookup, priced for $50K a
side: how much can be sold through Jupiter for at most 5% loss, the perp leverage and the
loan-to-value that survive it, or why there is no market. On 6 Dec 2026, 21 of the 30 trending
tokens got no market at all; 10 of those have no pool deeper than $100K, yet one of them
traded $2.4M in a day through the pool it has. Trading volume is not exit. A measured token on
the board opens in one click from the same cache, without a new lookup, while the board shows it.

**What happened next** (under the board, `GET /api/track`): every board is kept
([the list](https://sellable-board-log-abd4e6.s3.ap-northeast-1.amazonaws.com/boards/index.json); a recorder on AWS Lambda, `recorder/lambda.mjs`, reads the
board every 10 minutes), and every 6 hours
`scripts/track-record.mjs` takes each token at its first appearance and, from the hourly bars of
its trending pool on CoinGecko, finds its lowest price in the next 24 and 72 hours. Tokens whose
bars cannot be had (a pool that died, no trades) are counted as not measurable beside each
median, not dropped. As of 12 Dec 22:48 UTC (129 boards from 6 Dec 08:42 UTC on), every token
first seen at least 72 hours earlier, 92 in all:

| 72 hours on | measured | not measurable | median deepest fall | at half their price or less |
|---|---|---|---|---|
| **given a market** | 11 | 0 | −4% | **0** |
| **given no market** | 81 | 0 | −55% | **44** |
| · no pool over $100K | 49 | 0 | −80% | 40 |
| · under $10K sellable | 14 | 0 | −29% | 4 |
| · mint authority live | 8 | 0 | −14% | 0 |
| · top 10 hold over half | 10 | 0 | −10% | 0 |

24 hours on, every token first seen at least 24 hours earlier (119): given a market, 11 measured, median −1%, none
at half; given no market, 106 measured and 2 not measurable (no trades), median −50%, 54 at half
or less. In neither window did a token given a market fall past the price at which a loan at its
max loan-to-value would be underwater. An early sample, prices only, and the market side is small:
the board gives few trending tokens a market. The screen has the current numbers, whichever way
they go.

The same, one dot per token, as the live screen shows it: [screenshot](docs/screenshots.md#the-track-record).

<img src="docs/img/token.png" width="640" alt="WIF's settings for $50K a side: 4.4x (shown rounded down), maintenance margin 17.96%, liquidation fee 3.06%, lending max LTV 78.5%, each with its reason; and 'Before you take a position': unwinding $10,000 in one go costs about 0.6% of price impact, a long at 3x reaches liquidation after roughly a 15.4% fall, up to $7,850 can be borrowed against it">

**For lenders and traders, from the same exit**: next to the perp settings, the max
loan-to-value for a lending market that takes up to the cap as collateral (the 1-in-100 fall over
the days it takes to sell the cap through the exit, and a volatility bound in the SmartLTV form,
less the 5% loss of selling). And **before you take a position**: what selling it through the
exit costs right now, the fall that starts liquidation at your leverage, and what it would borrow.

**How it fits together**: the model runs off-chain and hands Percolator its `InitMarket` arguments; on-chain, Sellable's matcher (a Solana program Percolator calls on every fill against the maker) holds the maker to the open-interest cap, and the keeper moves that cap as the exit changes, either by signing it as the maker or through Sellable's feed. Every number is checked by replaying real crashes through Percolator's compiled program in LiteSVM.

**The settings as an onchain feed.** Every hour, a keeper writes each token the board gives a
market to Sellable's feed program on Solana, and marks one that loses it ([`feed/`](feed/), devnet
[`8FGT4A…`](https://explorer.solana.com/address/8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox?cluster=devnet)):
one 128-byte account per token, at an address anyone can derive from the keeper and the mint,
with the verdict (a market, or why it lost one), the open-interest cap, the exit, the margins, the
liquidation fee and the lending max loan-to-value. A program reads it without calling an API: no
account means no market, a stale one means no growth. Sellable's matcher reads it on every fill:
on devnet a Percolator maker is held to the feed's $50K cap for USELESS
([below](#what-it-showed-the-useless-crash-on-percolator)). The screen shows each token's entry
under its settings, read from the chain (`GET /api/feed?mint=<mint>`: the entry's address, how
old it is, and its fields, or that there is none), and the devnet panel shows the matcher's run
on it, every transaction linked.

**Lending against the feed, on Solana.** Sellable's lending program ([`lend/`](lend/), devnet
[`2pDLPA…`](https://explorer.solana.com/address/2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h?cluster=devnet))
reads the token's feed entry on every borrow: a position owes at most its collateral's value times
the entry's max loan-to-value, nothing more is lent while the market holds more of the token than
the entry's cap, and no day lends more than the entry's exit. No genuine, fresh entry giving the
token a market, no loan. The collateral's price, posted by the market's authority, goes through a
jump latch: a price that jumps is refused, goes stale, and stops lending. On devnet against
USELESS's entry (LTV 81.39%, cap $50K), $10,000 of collateral borrows $8,138, and $8,140 is
refused, as are a forged entry, a 50% price jump and a borrow once the market holds $60K. A position
past its liquidation threshold (the higher of the LTV and 1 − the entry's maintenance margin) can be
repaid by anyone for collateral worth the repayment plus the entry's liquidation fee: on devnet,
after a 5% dip, $4,069 repaid for $4,147.94 of collateral
([`lend/devnet/useless_lend_record.json`](lend/devnet/useless_lend_record.json), every signature).
No interest yet.

Since 26 Dec a market can also register the token's pools (pumpswap, Meteora DLMM, Raydium CLMM, up
to six), and then every borrow counts, from their accounts in the same transaction, what they take
now at 5% loss: the day's lending never passes it, and where it is less than the feed's exit the
loan's LTV comes from the feed's table at that share (78-93% of Jupiter's all-route exit for the
tokens measured; CLAUDIA's five pools in about 219,000 compute units). The posted price must be
within 10% of the pools' own (SOL from Pyth). The collateral may be a Token-2022 mint shaped like
pump's. On devnet: a borrow held to the table's 40% row, and a price 15% off the pool's refused
([`lend/devnet/live_ltv_record.json`](lend/devnet/live_ltv_record.json)); a Token-2022 collateral
deposited, borrowed against and withdrawn
([`lend/devnet/t22_lend_record.json`](lend/devnet/t22_lend_record.json)). Details in
[`lend/README.md`](lend/README.md).

**The limit for any token, now** ([`/lend`](https://sellable-perps.fly.dev/lend);
`GET /api/lend?mint=<mint>&collateral=20000`): the lending program as deployed on devnet, run in
LiteSVM over the token's mainnet pools read at one slot and its feed entry, gives the most it
lends against the collateral and the error a dollar millionth more gets. How it chooses the pools
and the price: [`lend/README.md`](lend/README.md#the-limit-for-any-token-now).

The run as the live screen shows it, every transaction linked: [screenshot](docs/screenshots.md#the-lending-run-on-devnet).

## What it showed: the USELESS crash on Percolator

![The USELESS crash replayed through Percolator's program: at 20x the insurance fund paid $6,443 and fees fell $77,780 short of the cost of selling; with Sellable's settings (3.7x) the fund paid $0 and fees covered the exit with $30,507 left](docs/img/replay.png)

USELESS fell 45% between 5 Sep 17:00 and 6 Sep 09:00 UTC (2026). At its peak, with a $250K
open-interest cap, Sellable gives it maintenance margin 22.70%, initial margin 26.91% (3.7x),
liquidation fee 8.14%.

The crash was replayed through **Percolator's own compiled program** in LiteSVM
([`percolator/`](percolator/)): a $100K long opened every hour for a day, each in its own market
against a maker that posts $100K of backing, followed for 24 hours, with a keeper cranking.

| market | longs liquidated | insurance fund paid | maker's cost of selling through the exit (modelled) | liquidation fees | fees − cost |
|---|---|---|---|---|---|
| 20x | 20 of 23 | $6,443 (5 longs bankrupt) | $84,034 | $6,254 | **−$77,780** |
| Sellable's settings (3.7x) | 19 of 23 | $0 | $43,707 | $74,214 | **+$30,507** |

Percolator already refuses a price cap that lets the price move past the maintenance margin
between cranks, and it liquidates only after its price has caught up with the oracle. What it
does not see is the exit: the maker on the other side unwinds through thin DEX pools. At 20x the
fund pays for five bankrupt longs and the fees come to less than a tenth of the exit's cost; with
Sellable's settings nothing reaches the fund and the fees exceed it. This is a comparison:
Percolator pays liquidation fees into the insurance fund, and nothing here passes them to the
party that unwinds (how a venue shares them with its maker is its own choice). All runs, including
the ones without backing and an earlier model: [`percolator/README.md`](percolator/README.md).

**A second case, VINE's spike (15 Nov 2026)**: the model's own exit estimate gives VINE no market
at all; with the more generous pool estimate it gives 2.4x. Replayed the same way: at 20x the
insurance fund paid $7,287 for 10 bankrupt longs and fees fell $201,470 short of the exit;
with Sellable's settings, $0 and +$141,612 ([`percolator/README.md`](percolator/README.md)).

**On devnet.** Percolator at `121d73ae` is deployed on devnet as
`6UaTUmG5krhPrBpNDKbkEXQvqAcMmuW9UPQ8pyAHFCbC`. A market opened with USELESS's peak settings
([`AACmSe…`](https://explorer.solana.com/address/AACmSe7kW7Wn6njWbGhaHdjHRHEdKAVHbpia6kpm3NAV?cluster=devnet))
takes a $10,000 long on a $2,791 deposit (3.7x) and refuses a 20x long with `EngineInvalidConfig`,
the code for a trade beyond initial margin.

**The open-interest cap, held on-chain for the maker.** The settings are priced for an
open-interest cap ($250K a side here), and Percolator has no per-market cap. Sellable's matcher
([`percolator/matcher/`](percolator/matcher/), devnet
[`GVvCvE…`](https://explorer.solana.com/address/GVvCvEfKMQ1ioX4thTwAPPgXFNwFMv2ng9ycVEUjCr71?cluster=devnet))
is the program Percolator calls to fill against the maker: it refuses any fill that would take the
maker's net position past the cap, and lets fills that shrink it through (a fill that flips it to
the other side counts as a new position). It caps the maker's net exposure, the position whose
unwind the fee is priced for, not the market's gross open interest on each side. Once the maker is bound to
it, no taker can trade against the maker without it; only the maker's owner can (by signing a
direct trade, or rewriting the cap), and a price rise can lift an existing position past the cap. On the same devnet market: longs to $200K fill,
a $100K long that would make $300K is refused by the matcher (`0x5e11`), $49,999 more to the cap
fills. In LiteSVM against Percolator's program: `percolator/sellable_matcher_cap.rs`.

**The keeper: the cap follows the token's exit.** A market's liquidation fee is set at listing to
cover selling the whole cap through the exit. Sellable's keeper ([`engine/keeper.ts`](engine/keeper.ts))
re-measures the exit on a schedule and moves the matcher's cap to what that fee still covers
(`cap = f·R/(1−f)`, f the fee less the liquidators' share, R = E·(1−L)/L), never above the
listing cap. When the exit has gone, or the model would not list the token today (a hard stop),
the cap is 0 and nothing may grow. Each cap lasts a set number of slots: if the keeper stops, the
matcher refuses every fill that would grow the position or flip it to the other side until it is
back, and fills that shrink it still pass. On the same
devnet market: USELESS's exit today is $126K against $154K at the peak, so the keeper takes the
cap from $250K to $205K; a $1,000 long is refused (`0x5e11`), a $60,000 close fills; 25 slots
without the keeper, a $1,000 long that would fit the new cap is refused as stale (`0x5e12`), a
close fills. Every signature (the refusals were rejected in simulation, so they have none):
[`percolator/devnet/useless_peak_record.json`](percolator/devnet/useless_peak_record.json).

The run as the live screen shows it: [screenshot](docs/screenshots.md#the-percolator-market-on-devnet).

**The cap read from the feed (tag 9).** In the build above, the keeper signs each cap as the
maker. A second build of the matcher (devnet
[`5gnPet…`](https://explorer.solana.com/address/5gnPet2Xn4t5HCyqpdEcmx98AZaW5bNXE781ACaQETZH?cluster=devnet))
reads it from the token's entry in Sellable's feed instead: the taker passes the entry after the
matcher's accounts, and the matcher checks that the feed program owns it, that it sits at the
keeper's address for the mint, that it gives the token a market and that it is fresh. On devnet
(market [`5Xrjvw…`](https://explorer.solana.com/address/5Xrjvw5MRhTh94BgvBu9hczMrRjJDUGz5QW6uARgnK2X?cluster=devnet),
the settings from the feed's USELESS entry, MM 16.50%, IM 20.63%, fee 2.17%), with the feed's $50K
cap: a $30K long fills (total $40K), a $20K long is refused (`0x5e11`), $9,999 more fills to the
cap, a $1,000 long without the entry is refused (`0x5e13`), and a $10,000 close without it fills
([`useless_feed_record.json`](percolator/devnet/useless_feed_record.json)). In LiteSVM against
Percolator's program, with a forged entry, another token's entry, a stale entry (`0x5e12`) and a
token losing its market: [`percolator/sellable_matcher_feed.rs`](percolator/sellable_matcher_feed.rs).

**What the keeper cannot move yet: the margins.** Percolator (121d73ae) takes margins only at
`InitMarket`. The keeper recomputes them every run and records them (today USELESS would get MM
24.03%, IM 28.16%, 3.55x, against 22.70%, 26.91%, 3.7x at the peak). If Percolator took a
margin update from the market's admin, the same keeper could apply them; raising a live market's
margins would need care (the initial margin for new positions first, the maintenance margin in
steps, so that existing positions are not liquidated at once). Proposed upstream, with a per-asset open-interest
cap: [percolator-prog#488](https://github.com/aeyakovenko/percolator-prog/issues/488).

## Run it

Node 23.6 or later (runs TypeScript directly). No npm dependencies.

```bash
npm test                                                 # model, board, keeper, track-record and API tests
cp .env.example .env                                     # add a CoinGecko API key (Analyst plan or above), then:
node --env-file=.env scripts/fetch-free-data.mjs useless # USELESS pools and bars -> data/raw (git-ignored)
node --env-file=.env scripts/fetch-cohort.mjs            # the comparison tokens' daily bars (about 1 min)
node --env-file=.env scripts/fetch-trades.mjs useless    # trades, to rebuild past pool depth (5 to 25 min)
node --env-file=.env app/server.ts                       # the screen: http://localhost:8787
```

With the key, the first two fetches use CoinGecko's paid onchain API; without one (`node
scripts/...`) they use the free GeckoTerminal API, the same data at 30 calls a minute (the cohort
then took 40 min on 6 Dec, mostly waiting out the free API's rate limit). `fetch-trades` needs the key. The fetches retry dropped connections, and
`fetch-trades` skips pools it has already written, so a rerun picks up where it stopped. The screen
runs after the first two fetches; the trades rebuild USELESS's past pool depth for the recorded case
and the replays (without them its peak exit falls back to the pools' reserves, $131K, and the peak
reads 3.6x). Checked from a fresh clone on 13 Dec 2026 (the fetches took 10 s, 34 s and 5.6 min):
27 tests pass, the USELESS peak comes out at 3.71x against the 3.72x recorded here (the cohort
moves with the date, see below), and a lookup of WIF takes 12 s.

The Solana programs (Rust, `cargo-build-sbf`) build and test on their own: the feed in
[`feed/README.md`](feed/README.md), the lending program in [`lend/README.md`](lend/README.md)
(build the feed first; its tests load the feed's program).

Every push runs all of it in CI ([`tests.yml`](.github/workflows/tests.yml)): `npm test` (30 tests,
among them the track record run end to end on hand-made boards and price bars, so each figure can
be worked out by hand: [`scripts/track-record.test.mjs`](scripts/track-record.test.mjs); and the
HTTP API: [`app/server.test.mjs`](app/server.test.mjs)), and the
feed and lending programs built for SBF and tested in LiteSVM (17 and 52 tests, unit tests
included). Every check in the feed and lending programs as of 12 Dec was removed in turn to see a
test fail (the feed's 27, the lending program's 44 bar eight that another check covers), and the
API's tests were checked the same way.

**For market creators**: the screen shows the `InitMarket` arguments for the token as JSON (copy
button), and the same comes from the API:

```bash
curl 'http://localhost:8787/api/settings?mint=EKpQGSJtjMFqKZ9KQanSqYXRcF8fBopzLHYxdM65zcjm&oi=250000'
# {"token":{"symbol":"WIF",...},"max_leverage":3.12,
#  "listing":{"initial_margin":0.3207,"maintenance_margin":0.2777,"liquidation_fee":0.1288,
#             "max_open_interest_usd_per_side":250000,...},
#  "percolator_init_market":{"set_by_sellable":{"maintenance_margin_bps":2777,...}}}
```

`oi` is the open-interest cap per side the settings are priced for: 50000, 100000, 250000 or
1000000.

The screen plays the crash, shows any token's settings today (paste a mint address; about 15 s:
CoinGecko for pools, bars and holders, Jupiter for the exit) and opens a Percolator market with
them on devnet. Opening markets needs a percolator-prog checkout at `121d73ae` with
`percolator/devnet/sellable_devnet.rs` built as an example, and a funded devnet key (see
[`app/server.ts`](app/server.ts)); each market costs about 0.16 devnet SOL.

**Public copy** (the [`Dockerfile`](Dockerfile), for example on Fly.io with
[`fly.toml`](fly.toml)): lookups for any token, cached for 15 minutes and limited per visitor, the
recorded USELESS case and devnet run, no devnet access. The image copies the comparison cohort
from `data/raw/`, so run `node scripts/fetch-cohort.mjs` first; then
`fly secrets set COINGECKO_API_KEY=...` and `fly deploy`.

The free API serves only the last 180 days, so a fetch on another day gives a slightly different
cohort; the numbers here use the data fetched on 3 Dec 2026. The Percolator replays and how to
rerun them: [`percolator/README.md`](percolator/README.md).

## Parts

| part | |
|---|---|
| model: exit width, crash base rate, perp settings, lending LTV, pool depth from trades | [`engine/model.ts`](engine/model.ts), 14 tests |
| today's inputs for any token: CoinGecko onchain API and Jupiter quotes; the token's name, symbol, decimals and authorities from its mint | [`engine/live.ts`](engine/live.ts), [`engine/jupiter.ts`](engine/jupiter.ts), [`engine/chain-token.ts`](engine/chain-token.ts) (2 tests) |
| the same without CoinGecko: exit data's Solana reading, the recorder's prices, the mint | [`engine/chain-live.ts`](engine/chain-live.ts) |
| pump AMM, Meteora DLMM and Raydium CLMM pools read from mainnet, and their spot prices | [`scripts/pools.mjs`](scripts/pools.mjs) (2 tests, with the recorder) |
| the USELESS case at any past moment, no look-ahead | [`engine/useless-case.ts`](engine/useless-case.ts) |
| replay through Percolator in LiteSVM, and the cost report | [`percolator/`](percolator/), [`engine/percolator-costs.ts`](engine/percolator-costs.ts) |
| devnet: open a market with the settings and trade on it | [`percolator/devnet/`](percolator/devnet/) |
| matcher: holds the maker to the open-interest cap on-chain | [`percolator/matcher/`](percolator/matcher/), [`percolator/sellable_matcher_cap.rs`](percolator/sellable_matcher_cap.rs) |
| keeper: moves the cap as the exit changes | [`engine/keeper.ts`](engine/keeper.ts): `node --env-file=.env engine/keeper.ts <devnet state dir> <mint> --every 60` |
| feed: each token's settings as a Solana account, and the keeper that writes them | [`feed/`](feed/) (pinocchio, LiteSVM tests), [`scripts/feed-keeper.mjs`](scripts/feed-keeper.mjs) |
| matcher reading the feed (tag 9) | [`percolator/matcher/`](percolator/matcher/), [`percolator/sellable_matcher_feed.rs`](percolator/sellable_matcher_feed.rs) |
| lending program: loans within the feed's LTV, cap and daily exit; a jump latch on the price; the registered pools counted in each borrow, the LTV from their share of the exit, the price checked against theirs | [`lend/`](lend/) (pinocchio, LiteSVM tests), [`scripts/lend-devnet.mjs`](scripts/lend-devnet.mjs), [`scripts/lend-live-devnet.mjs`](scripts/lend-live-devnet.mjs), [`scripts/lend-t22-devnet.mjs`](scripts/lend-t22-devnet.mjs) |
| recorder: every board kept, the track record every 6 hours, the feed keeper, each followed token's price every 5 minutes | [`recorder/lambda.mjs`](recorder/lambda.mjs) (AWS Lambda), [`scripts/track-record.mjs`](scripts/track-record.mjs) (3 tests, end to end), [`scripts/price-sample.mjs`](scripts/price-sample.mjs) |
| the long-tail board: trending tokens measured every hour | [`engine/board.ts`](engine/board.ts), `GET /api/board` in [`app/server.ts`](app/server.ts) |
| a token's feed entry, read from devnet with the reader's checks | `GET /api/feed?mint=<mint>` in [`app/server.ts`](app/server.ts) |
| a token's borrow limit now: the devnet lend program run over its mainnet pools | `GET /lend`, `GET /api/lend?mint=<mint>&collateral=20000` in [`app/server.ts`](app/server.ts), [`app/lend.ts`](app/lend.ts), [`lend/examples/borrow_limit.rs`](lend/examples/borrow_limit.rs) (2 tests) |
| screen | [`app/`](app/) |

## How CoinGecko's API is used

| need | endpoint |
|---|---|
| every pool of a token, with reserves | `/onchain/networks/solana/tokens/{address}/pools` |
| 5-minute bars for volatility and the replay's oracle | `/onchain/networks/solana/pools/{pool}/ohlcv/minute` |
| past pool depth (liquidity events are not tracked for Solana) | `/onchain/networks/solana/pools/{pool}/trades/range` (Analyst), rebuilt into depth by `impliedTokenSideUsd` |
| top-10 holders' share (mint and freeze authority since 28 Dec from the mint itself) | `/onchain/networks/solana/tokens/{address}/info` |
| the comparison cohort | pool daily bars, free GeckoTerminal API |
| the long-tail board: what is trending | `/onchain/networks/solana/trending_pools` (2 pages, every hour), then each token as above |

**Past pool depth.** CoinGecko has no liquidity-event history for Solana pools, so Sellable
rebuilds a constant-product pool's depth from its trades: between two consecutive trades in the
same direction, the log of the average price moves by `-(tokens added) / B`, which gives the
pool's token side `B`. Checked against the main USELESS pool on Raydium: $2.566M rebuilt from 15
minutes of trades, $2.569M published. Through the 45% fall that pool stayed between $4.7M and
$5.2M: its LPs did not leave; the price fell through a pool of about the same depth.

## After CoinGecko: the chain alone

CoinGecko's paid key ends on 31 Dec 2026 and is not renewed. When the key is missing or refused,
the board and every lookup switch to [`engine/chain-live.ts`](engine/chain-live.ts):

| input | from |
|---|---|
| the board's tokens, each token's pools and the exit at 5% loss | exit data's hourly Solana reading ([`/api/v1/solana/sells`](https://exit.fabrknt.com/api/v1/solana/sells)), computed from the pools on mainnet |
| 5-minute prices, for volatility | the recorder: each followed token's deepest pool every 5 minutes since 28 Dec 2026 ([prices](https://sellable-board-log-abd4e6.s3.ap-northeast-1.amazonaws.com/prices/state.json), one `prices/<UTC day>.jsonl` a day) |
| name, symbol, decimals, mint and freeze authority | the mint on mainnet |
| top-10 holders' share | `getTokenLargestAccounts`, which the public RPC refuses: it needs a keyed RPC set in `HOLDERS_RPC`, used for this call alone (a keyed RPC such as Helius refuses the pool search's large `getProgramAccounts`, so `MAINNET_RPC` stays on the public RPC). Without it the share is unknown and the holder stop applies to every token |

What changes: only exit data's 30 tokens can be measured, and of those, 18 had no pool over $100K
on 28 Dec; prices are a close only, so the trades estimate goes; a token needs an hour of
recorded prices to be measured, and a full 7 days from about 4 Jan 2027.

## How Solana is used

- **Solana's onchain data is the input.** The market data all comes from Solana: the token's pools,
  trades and bars on Solana DEXes (CoinGecko's onchain API, network `solana`), its mint and freeze
  authority and holders, and the exit measured with Jupiter's router quotes on Solana mainnet.
- **The output is a Solana program's arguments.** The settings come as Percolator's `InitMarket`
  arguments. Percolator at `121d73ae` runs on devnet as `6UaTUmG5krhPrBpNDKbkEXQvqAcMmuW9UPQ8pyAHFCbC`,
  and a market opened with USELESS's peak settings takes a 3.7x long and refuses a 20x one.
- **Sellable's own program enforces the cap.** The matcher ([`percolator/matcher/`](percolator/matcher/),
  devnet `GVvCvEfKMQ1ioX4thTwAPPgXFNwFMv2ng9ycVEUjCr71`) is called by Percolator on every fill against
  the maker, and refuses fills past the open-interest cap (`0x5e11`) or on a stale cap (`0x5e12`).
- **The keeper writes to it on-chain.** [`engine/keeper.ts`](engine/keeper.ts) re-measures the exit
  and sends the new cap as a transaction. Every devnet signature:
  [`percolator/devnet/useless_peak_record.json`](percolator/devnet/useless_peak_record.json).
- **Sellable's settings are published on Solana.** The feed program ([`feed/`](feed/), devnet
  `8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox`, keeper `BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF`)
  keeps one account per token given a market at the address `["feed", keeper, mint]`; the keeper
  rewrites it from the live board every hour, and marks a token that loses its market. A second build of the matcher (devnet
  `5gnPet2Xn4t5HCyqpdEcmx98AZaW5bNXE781ACaQETZH`, tag 9) takes the maker's cap from that account,
  checking its owner, address, verdict and age, and refuses a growing fill without it (`0x5e13`).
  Every devnet signature: [`percolator/devnet/useless_feed_record.json`](percolator/devnet/useless_feed_record.json).
- **Sellable lends against the feed.** The lending program ([`lend/`](lend/), devnet
  `2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h`) reads the token's feed entry on every borrow and
  refuses a loan past its LTV (`0x5e33`), past its collateral cap (`0x5e34`), past the day's exit
  (`0x5e35`), or without a genuine, fresh entry (`0x5e31`); SPL token transfers in and out of
  vaults owned by the market's address. Every devnet signature:
  [`lend/devnet/useless_lend_record.json`](lend/devnet/useless_lend_record.json). Over registered
  pools it also refuses past what they take now (`0x5e3a`) and a posted price more than 10% off
  theirs (`0x5e3b`): [`lend/devnet/live_ltv_record.json`](lend/devnet/live_ltv_record.json).
- **The replays run Percolator's compiled program** (the same commit as on devnet) in LiteSVM.

## Known limits

- The comparison cohort is 33 listed tokens with no dead pools yet, so the crash quantiles are
  likely too mild.
- CoinGecko's top-10 share counts pools and locks as holders, so the holder stop can refuse a
  token that is in fact spread out.
- One long per market in the replay: after the first liquidation Percolator takes no new
  positions on the asset until the opposite side has drained (auto-deleveraging).
- Funding and the maker's own margin are not modelled.
- The board shows each token's trending pool (its volume and depth), not all of its pools; the
  exit and the settings use all of them. Lending LTV assumes the exit refills once a day while a
  lender sells the cap.
- The matcher holds one maker's net position to the cap, not the whole market: two traders can
  still trade each other directly, another maker can bind a looser matcher, and takers on both
  sides can grow each side's open interest while the maker stays near flat. Liquidation and auto-deleveraging
  change the maker's position outside the matcher; Percolator then unbinds the maker, who sets
  the matcher's position again (instruction 6) before rebinding.
- The settings are computed off-chain and passed to `InitMarket`; nothing on-chain checks them.
  The feed publishes them signed by one keeper key, which its readers trust; it runs on devnet only.
- The devnet market is a test: its collateral is a test mint and its price is pushed by the
  example (an admin-fed mark), not an oracle; no crank service runs it continuously.
- The track record is young: boards from 6 Dec, prices only (the lowest hourly low and the last
  close), from each token's trending pool. Its 72-hour window so far holds only the first board's 30
  tokens, and only about one trending token in eight is given a market.
- The crash horizons (12 h to liquidate, 1 h oracle delay) are assumptions, and the quantiles are
  daily ones scaled by the square root of time.
- The lending program has no interest yet, and a position that falls below its debt before it is
  liquidated keeps the rest as bad debt. Its collateral price is posted by the market's authority (on devnet, USELESS's
  price for a test mint) and checked against its own last price (the jump latch); only a market
  with registered pools also checks it against theirs, and that check catches a stale or mistaken
  price, not a pool pushed in the same transaction. Pools it does not count: DLMM pairs with the
  token as y, CLMM ticks outside the default bitmap, prop AMMs (nothing to read).
- The keeper signs as the maker and is trusted by it; nobody else can move the cap. With the feed
  (tag 9), the feed's keeper key sets it, and the maker trusts that key instead.

The model in full, with its derivation and an earlier version: [`docs/ltv-model.md`](docs/ltv-model.md).
The lending side (loan-to-value from the same exit and crash numbers) is in the same model and
doc.

## Our own parts it uses

Taken the way an outside project would, from a public tag:
- [hl-price-guard](https://github.com/fabrknt/hl-price-guard)'s Rust crate `price-guard`
  (`tag = "v0.5.0"`): the lending program's jump latch on the price, its
  rolling daily limit, and `check_ref` for the posted price against the pools'. The crate was written for this (fabrknt/hl-price-guard#4).
- [solinv](https://github.com/psyto/solinv): its MCP server and skill check the feed, matcher and
  lending programs' account checks on every change (`.mcp.json`, `.claude/skills/solinv`).

## License

Apache-2.0 ([`LICENSE`](LICENSE)). `percolator/matcher` is derived from percolator-prog's
`tests/fixtures/auth_matcher` (Apache-2.0); the replay and probe tests run inside a percolator-prog
checkout and use its test harness.

## How this was made

Written with Claude Code (AI). Design choices, the model and the data checks are reviewed by the
author; what has and has not been verified is stated above and in the docs.

## Who built it

[psyto](https://github.com/psyto) ([@psyto](https://x.com/psyto)), founder of fabrknt ([@fabrknt](https://x.com/fabrknt)): 15 years
in core banking, among them a housing-loan system from the loan through repayment, delinquency,
subrogation and the sale of the collateral. A mortgage is protected first by the borrower's ability
to repay; the house is the last resort, and what its sale does not cover stays as debt. A loan on
Solana has no borrower to look to, only the collateral, so what it can be sold for, and how fast, is
the whole of the risk. Sellable answers that token by token. Now building on-chain market
infrastructure on Solana, Hyperliquid, Reth and Uniswap.

Prizes: ETHGlobal Agentic Markets: Uniswap Foundation "Build with Uniswap" prize, 2nd place
(Dec 2026). ETHGlobal Tokyo 2026: Uniswap Foundation "Best Uniswap Stack Contribution" prize, 3rd
place (Sep 2026). Superteam Japan Cypherpunk Hackathon, a side track of Colosseum Cypherpunk: NTT
DOCOMO R&D Side Track, 3rd place (Nov 2025).
