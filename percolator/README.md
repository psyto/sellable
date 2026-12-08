# Replaying a crash through Percolator

Two LiteSVM tests that run inside [percolator-prog](https://github.com/aeyakovenko/percolator-prog)
at commit `121d73ae` (engine `percolator` at `7a712baa`). They drive the program's compiled SBF
with its own test harness (`tests/support/v16_svm.rs`) and public instructions only. Nothing in
percolator-prog is changed.

- `sellable_envelope.rs`: which margin, liquidation-fee and price-cap settings `InitMarket`
  accepts.
- `sellable_replay.rs`: USELESS's 5-minute closes as the oracle; one $100K long per hour, each in
  its own market against one maker; a keeper cranking every `max_accrual_dt_slots` slots. Records
  every liquidation with the market and oracle price at that moment, and the signed change of the
  insurance fund. `SELLABLE_ONLY=<bar index>` runs one entry.
- `sellable_shared_probe.rs`: two longs in one market; shows why the second cannot open after the
  first is liquidated.
  `SELLABLE_BACKING=<atoms>` makes the maker post that much counterparty backing on the short
  side's domain, out of the same $1M as the insurance fund.
- `sellable_backing_probe.rs`: why `TopUpBackingBucket` failed with `InvalidTokenAccount` (11):
  the harness's provider token account holds $1M and the replay had spent it all on insurance;
  Percolator reports a short balance with that code. A long's profit is backed by the short side's
  domain (domain 1 for asset 0), and one backing ledger account serves one domain (a second
  domain on the same ledger is refused with `Unauthorized`, 8).
- `sellable_matcher_cap.rs`: Sellable's matcher (`matcher/`) loaded in place of the harness's
  matcher, with a $250K cap on the maker: longs fill up to the cap, one dollar past it is refused
  (`Custom(0x5e11)`), and closing frees room again. Build the matcher first
  (`cd matcher && cargo build-sbf --tools-version v1.52`) and set
  `SELLABLE_MATCHER_SO=<sellable>/percolator/matcher/target/deploy/sellable_matcher.so`.

## Run

```bash
# in this repo
node engine/export-marks.ts                       # data/raw/useless/marks_e6.json

# in a percolator-prog checkout at 121d73ae
cargo build-sbf --tools-version v1.52
(cd tests/fixtures/auth_matcher && cargo build-sbf --tools-version v1.52)
cp <sellable>/percolator/sellable_*.rs tests/
SELLABLE_MARKS=<sellable>/data/raw/useless/marks_e6.json \
SELLABLE_FROM=1788584400 SELLABLE_TO=1788670740 SELLABLE_ENTRY_EVERY=12 \
SELLABLE_MARKET="20x,250,500,50,40,4" SELLABLE_OUT=useless_20x.json \
  cargo test --release --test sellable_replay -- --nocapture
# Sellable's settings (current model, OI cap $250K at the peak): SELLABLE_MARKET="sellable-12h,2270,2691,814,2,4"
# The first model's settings: SELLABLE_MARKET="sellable,3026,3451,525,2,4"

# back here
node engine/percolator-report.ts percolator/results/useless_20x.json percolator/results/useless_sellable.json
node engine/export-replay.ts                      # app/replay.json: the +backing runs, for the screen
```

The matcher's tests (the cap, and the cap read from Sellable's feed) run the same way, against a
v0 build of the matcher:

```bash
(cd <sellable>/percolator/matcher && cargo build-sbf --tools-version v1.52)   # the harness's LiteSVM takes v0
SELLABLE_MATCHER_SO=<sellable>/percolator/matcher/target/deploy/sellable_matcher.so \
  cargo test --release --test sellable_matcher_cap --test sellable_matcher_feed
```

`SELLABLE_MARKET` is `name,maintenance_bps,initial_bps,liquidation_fee_bps,max_price_move_bps_per_slot,max_accrual_dt_slots`.
The 20x market uses the largest price cap Percolator accepts with those margins (40 bps per slot
at 4 slots). Each run takes 1 to 1.5 hours on a laptop: the keeper cranks every 4 slots.
The results of the runs below are in `results/`.

## What Percolator does that matters here

- **`InitMarket` refuses settings whose price can move past the maintenance margin between two
  cranks.** `validate_exact_solvency_envelope` bounds `max_price_move_bps_per_slot ×
  max_accrual_dt_slots` plus the liquidation fee by the maintenance margin. A 20x market (MM 2.5%)
  passes only with a cap of about 40 bps per slot at 4 slots.
- With any liquidation fee, `min_nonzero_mm_req = 1` is refused for every setting; 10 or more
  passes.
- **The market price follows the oracle in steps**, at most `cap × dt` per crank. In the 20x
  market it lagged the oracle by up to 8.2%, but no liquidation closed at a lagged price: every
  close happened after the price had caught up.
- **Liquidation is partial and serial**: a close takes several cranks, one close per side at a
  time. In a falling market the closes fall
  behind: 20x longs were finally closed at a median of −10%, with a 2.5% maintenance margin.
- The liquidation fee goes to the insurance fund, not to the maker. **A loss beyond the trader's
  margin is paid by the insurance fund**: on 20x entries 216, 228, 276, 312 and 324, run alone, the
  fund fell by exactly the loss beyond margin ($244, $395, $1,008, $1,105, $3,469), the maker was
  paid in full, and those bankrupt longs paid no liquidation fee.
- **After the first liquidation the asset takes no new positions.** Closing a liquidated long
  shrinks the opposite side by auto-deleveraging (`a_short` fell from 1 to 0.946 on the first
  close), and `require_asset_risk_change_allowed` in the engine refuses every risk-increasing
  trade on an asset while either side's ADL index is below 1. The side must drain and reset
  first. This is why each long here gets its own market.

## Result (USELESS, longs opened hourly from 09-05 05:00 to 09-06 04:00 UTC, followed 24 h)

```
market                max lev  longs  liquidated      closed  insurance paid  lagged closes  closed on a rise  DEX impact     fees  fees − impact
20x                     20.0x     23          20  $1,809,229      $6,222 (5)       0 of 253           $75,560     $77,104   $6,044       -$71,061
sellable                 2.9x     23          23    $686,383          $0 (0)       0 of 369          $196,057     $14,744  $36,035        $21,291
sellable-12h             3.7x     23          23    $982,211          $0 (0)       0 of 414          $204,003     $28,801  $79,952        $51,151
20x+backing             20.0x     23          20  $1,858,220      $6,443 (5)        0 of 90                $0     $84,034   $6,254       -$77,780
sellable-12h+backing     3.7x     23          19    $911,722          $0 (0)       0 of 195                $0     $43,707  $74,214        $30,507
```

- **insurance paid**: loss beyond the trader's margin, at the oracle prices the closes happened
  at; Percolator's insurance fund pays it.
- **DEX impact**: what the maker loses unwinding its hedge through the exit as the longs are
  closed (`engine/percolator-costs.ts`). Percolator does not see this cost.
- **closed on a rise**: notional closed while the price was above the long's entry: open profit
  does not count as margin without backing from the losing side (the rows without `+backing`
  post none).
- **fees − impact**: whether the market's liquidation fees cover the modelled cost of the exit (an estimate from the pools' depth at the time, not executed trades).
- `+backing`: the maker posts $100K of counterparty backing per market on the short side's
  domain (`SELLABLE_BACKING=100000000`), so a long's open profit counts as margin. No long is
  closed on a rise any more; with Sellable's settings 4 of the 23 longs are never liquidated, and
  the closes that remain bunch up in the falling bars, which raises the DEX impact of unwinding
  them ($29K → $44K). The liquidation fees still cover it (+$31K); at 20x they do not (−$78K).
- `sellable` is the first model (MM from the time to sell the whole OI through the exit);
  `sellable-12h` the current one (MM from 12 hours of Percolator's liquidation, fee from the exit).
  Both `sellable-12h` rows use settings from closed bars only; the `sellable` row's settings were
  computed before that fix (with the 5-minute and daily bars that had not closed yet).

## A second case: VINE's spike (15 Nov 2026)

VINE tripled on 15 Nov and gave back more than half over the next three days (0.0141 at the
22:00 UTC peak, 0.0065 at the low). One pool, VINE/SOL on Raydium. At the peak the model's
trading estimate says only $2,757 could be sold within 5% average loss, so **Sellable gives VINE
no market at all**. With the pool estimate instead ($46,607), it gives 2.4x at a $250K cap: MM
37.33%, IM 41.68%, fee 22.27%, price cap 4 bps per slot. Those settings and 20x, replayed the
same way as USELESS (a $100K long every hour around the peak, the maker posting $100K of
backing; `SELLABLE_CASE=vine`, marks from `node engine/export-marks.ts`, report with
`SELLABLE_EXIT=reserves` so the exit cost uses the same estimate as the settings):

```
market                 max lev  longs  liquidated      closed  insurance paid  lagged closes  closed on a rise  DEX impact      fees  fees − impact
vine-20x+backing         20.0x     22          17  $1,574,447     $7,287 (10)        0 of 38                $0    $203,645    $2,175      -$201,470
vine-sellable+backing     2.4x     22          16    $819,890          $0 (0)       0 of 349                $0     $40,978  $182,590       $141,612
```

At 20x, ten longs lose more than their margin and the fees pay for almost nothing of the exit.
With the trading estimate of the exit instead, the 20x shortfall in fees is −$965,750 and
Sellable's −$71,295; under that estimate Sellable would not have listed VINE.

## On devnet (2026-12-04)

Percolator at `121d73ae`, built for SBPF v3 (`cargo build-sbf --tools-version v1.53 --arch v3`;
devnet no longer accepts v0 programs, and solana-cli 2.2 refuses to deploy v3, so the deploy used
4.1.2), is deployed on devnet as `6UaTUmG5krhPrBpNDKbkEXQvqAcMmuW9UPQ8pyAHFCbC` (sha256 of the
`.so`: `b1a1e1a20f8c4abaef960cd78a38db97f82f62f81bc16d014bd80e9a2933a5d1`). `devnet/sellable_devnet.rs` (an example run inside the percolator-prog
checkout) opens a market with Sellable's settings at USELESS's peak and trades on it.
`devnet/useless_peak_record.json` has every signature.

- Market `BSvYgGPwrXEfSUvjnm9LDrqfCCVpwWP6krc2mihSwPZv`: MM 22.70%, IM 26.91%, liquidation fee
  8.14%, price cap 2 bps per slot, `max_accrual_dt_slots` 150. (A first market, `4kGvHD…`, used
  settings computed with 5-minute and daily bars that had not closed yet: MM 22.83%, IM 27.07%.)
- The trader deposits $2,791. A $10,000 long (3.7x) is accepted. A 20x long on the same deposit
  ($55,820) is refused with `EngineInvalidConfig` (14), the code Percolator returns for a trade
  beyond initial margin: `sellable_margin_probe.rs` shows the boundary in LiteSVM ($10,371 accepted,
  $10,400 refused).

The current record (`devnet/useless_peak_record.json`, market `AACmSe…`) also binds the maker to
Sellable's matcher (devnet `GVvCvEfKMQ1ioX4thTwAPPgXFNwFMv2ng9ycVEUjCr71`, built with
`cargo build-sbf --tools-version v1.53 --arch v3`; the record was made with the build whose `.so`
has sha256 `e50936441933781e5fcf921e98ab31395bb8cc8198c18bfd1221d469a2078b35`, and on 6 Dec the
program was upgraded to `4a8e591527dd283ea99f47d844af71a5d2989fea19262daf0a9df67010d61724`, which
also refuses a fill that flips the maker to the other side while the cap is stale or zero, and
dust under a zero cap) with a $250K cap: longs to
$200K fill through it, a $100K long that would make $300K is refused by the matcher, and $49,999
more fills. Then the keeper (`SELLABLE_KEEPER`, `engine/keeper.ts`) measures USELESS's exit today
($126K) and lowers the cap to $205K: a $1,000 long is refused, a $60,000 close fills; after 25
slots without the keeper a $1,000 long is refused as stale (`0x5e12`) and a close fills.
`sellable_matcher_cap.rs` has the same in LiteSVM.

**The cap from Sellable's feed (2026-12-07).** A second build of the matcher (devnet
`5gnPet2Xn4t5HCyqpdEcmx98AZaW5bNXE781ACaQETZH`, sha256
`2163af623d431541f0ffee220fc320502ce773666c8412a7b94fe8b1647d625e`; `GVvC…` above is unchanged)
adds tag 9: the maker's cap comes from the token's entry in Sellable's feed (`feed/`, written every
hour by the keeper from the live board) instead of a number the owner sends. The taker passes the
entry after the matcher's accounts (TradeCpi's matcher tail); the matcher checks that the feed
program owns it, that it is the keeper's address for the mint, that it gives the token a market and
that it is fresh, and converts its USD cap to collateral atoms. `devnet/useless_feed_record.json`
(market `5Xrjvw…`, settings from the feed's USELESS entry: MM 16.50%, IM 20.63%, fee 2.17%): with
the feed's $50K cap, a $30K long fills (total $40K), a $20K long is refused (`0x5e11`), $9,999
fills to the cap, a $1,000 long without the entry is refused (`0x5e13`) and a $10,000 close
without it fills. `sellable_matcher_feed.rs` has the same in LiteSVM and more: an entry not owned
by the feed program at the right address, another token's entry, the entry passed second, the
keeper lowering the cap, a stale entry (`0x5e12`), a token losing its market, and the owner's own
cap still binding and still expiring.

Two things the replay did not show:

- **A market goes stale after `max_accrual_dt_slots` slots without a crank.** The replay used 4
  slots, which on a live cluster means a crank every 1.6 seconds. The envelope allows Sellable's
  settings up to `cap × dt ≤ MM − fee` = 1,471 bps, so the devnet market uses 150 slots (about a
  minute). A 20x market (MM 2.5%, fee 0.5%) has only 200 bps to share between the price cap and the
  crank interval: at 150 slots its price could move at most 1.3 bps per slot.
- **Admin instructions carry the market's current `authority_epoch`** (0 on a new market); a wrong
  value is refused with `EngineStale` (19), the same code as a stale market.

Not yet modelled: several longs sharing one market (Percolator refuses new positions after the
first liquidation, see above), funding, and the maker's own margin.

The first 20x run recorded the insurance change clipped at zero per entry; the five entries with
a loss beyond margin were rerun alone and `results/useless_20x.json` holds the signed total
(see its `note`).
