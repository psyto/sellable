# Replaying a crash through Percolator

Two LiteSVM tests that run inside [percolator-prog](https://github.com/aeyakovenko/percolator-prog)
at commit `121d73ae` (engine `percolator` at `7a712baa`). They drive the program's compiled SBF
with its own test harness (`tests/support/v16_svm.rs`) and public instructions only. Nothing in
percolator-prog is changed.

- `sellable_envelope.rs`: which margin, liquidation-fee and price-cap settings `InitMarket`
  accepts.
- `sellable_replay.rs`: USELESS's 5-minute closes as the oracle; one $100K long per hour, each in
  its own market against one maker; a keeper cranking every `max_accrual_dt_slots` slots. Records
  every liquidation with the market and oracle price at that moment.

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
# Sellable's settings: SELLABLE_MARKET="sellable,3026,3451,525,2,4"

# back here
node engine/percolator-report.ts percolator/results/useless_20x.json percolator/results/useless_sellable.json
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
  time, and new trades on that side wait (`EngineLockActive`). In a falling market the closes fall
  behind: 20x longs were finally closed at a median of −10%, with a 2.5% maintenance margin.
- The liquidation fee goes to the insurance fund, not to the maker.

## Result (USELESS, longs opened hourly from 09-05 05:00 to 09-06 04:00 UTC, followed 24 h)

```
market    max lev  longs  liquidated      closed   shortfall  lagged closes  DEX impact     fees  fees − impact
20x         20.0x     23          20  $1,809,229  $6,222 (5)       0 of 253     $77,238   $6,044       -$71,194
sellable     2.9x     23          23    $686,383      $0 (0)       0 of 369     $14,726  $36,035        $21,310
```

- **shortfall**: loss beyond the trader's margin, at the oracle prices the closes happened at.
  Who pays it inside Percolator (insurance or the opposite side) is not yet traced.
- **DEX impact**: what the maker loses unwinding its hedge through the exit as the longs are
  closed (`engine/percolator-report.ts`). Percolator does not see this cost.
- **fees − impact**: whether the market's liquidation fees cover what the exit actually costs.

Not yet modelled: several longs sharing one market (here each has its own, because after the
first closes a shared market refused new longs and that was not traced), funding, and the
maker's own margin.
