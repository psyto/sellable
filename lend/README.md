# Sellable lend

A lending market on Solana that lends against a token only as far as it can be sold. Every borrow
reads the token's entry in Sellable's feed ([`../feed`](../feed)) and takes three limits from it:

| limit | from the feed entry | error |
|---|---|---|
| a position owes at most its collateral's value × the max loan-to-value | `max_ltv_bps` | `0x5e33` |
| nothing more is lent while the market holds more of the token than the LTV was priced for | `oi_cap_usd_e6` | `0x5e34` |
| no 24 h stretch lends more than can be sold through the exit at 5% loss | `exit_usd_e6` | `0x5e35` |

No entry, one that is not genuine (owner, address for the keeper and mint), a token that has lost
its market, or an entry not rewritten for 2 hours: no lending (`0x5e31`). Repaying always works;
withdrawing with a debt must leave the debt within the LTV.

**Live exit, counted in the borrow (2026-12-26, LiteSVM only, not on devnet yet).** The feed is
written hourly. A market's authority may also register up to six pools of the token: pump AMM
pools, Meteora DLMM pairs and Raydium CLMM pools, all against one quote (SOL, USDC or USDT)
(`set pools`, tag 8, with an upper bound on a pump AMM sale's fee). From then on every borrow reads them in the same
transaction and refuses (`0x5e3a`) once the day's lending plus the loan passes what they take now
at 5% average loss against the best small sale among them, P*, the feed's measure. A pump AMM
pool is read from its two vaults and its virtual quote reserves; a DLMM pair (fee taken off the
tokens in; a pair taking it off y is refused) from its two reserves and bin by bin from the
active one down, with the fee its swap would charge in each bin; a Raydium CLMM pool (its fee
fixed by its config; a pool whose fee moves is refused) from its two vaults and range by range
between initialized ticks, in its tick arrays from the one holding the price, the last range cut
at a whole tick. A frozen vault or reserve (one frozen before its mint's freeze authority was
revoked stays frozen), or a pool that is disabled or not yet open, counts nothing. Each pool counts only while its
own sale averages at least 95% of P*, so the total can only be less than what a router splitting
across them would sell.

**The LTV, too.** Where the feed entry carries its LTV table (the max LTV if the exit were 95%
down to 20% of what the keeper measured), a borrow over registered pools takes the table's LTV at
the share of the feed's exit the pools take now: the row of the largest share at or below it, 0
under 20% (`0x5e33` past it). The pools count 7-16% under Jupiter's exit even when nothing has
moved, so the table's 90% or 80% row usually applies; for CLAUDIA's board numbers (12-06, daily
volatility 0.41 if the volatility bound is the one that binds) the rows give 0.233 at 95%, 0.224
at 90%, 0.126 at 50%, 0.056 at 30% and 0.014 at 20%, against the feed's 0.243. Liquidation keeps the feed's terms: a pool thinned for a moment liquidates nobody.

On devnet (27 Dec 2026, `scripts/lend-live-devnet.mjs`, record in
[`devnet/live_ltv_record.json`](devnet/live_ltv_record.json)): a test token with a pumpswap pool of
1 SOL priced at USELESS's posted price, and a feed entry copying USELESS's (LTV 85.16% and its
table; its exit set so the pool takes 45% of it). $2 of collateral borrows $1.58 at the 40% row's
79.44% and is refused at $1.60, where the entry's own LTV would allow $1.70; posted 15% above the
pool's price (SOL from Pyth), a borrow is refused (`0x5e3b`).

It only ever lowers the feed's limit: liquidity added for the borrow lifts nothing past the
feed's exit, and the day's limit stored in the market is never set from it, so a pool thinned for
a moment stops lending only while it stays thin. What it catches is a pool emptied between the
keeper's writes.

![The live count against Jupiter's all-route exit at 5% loss, 2026-12-26: CLAUDIA 0.29 with its pump AMM pool alone, 0.86 with its three DLMM pairs added and 0.93 with its Raydium CLMM pool too, MIHAO 0.35 and 0.78, TWO 0.30 and 0.90](../docs/img/live-exit.svg)

<sub>Drawn from `lend/` by `python3 -I tests/fixtures/plot_live_exit.py tests/fixtures/routed-20261226.jsonl tests/fixtures/ref-vs-routed-20261226.jsonl tests/fixtures/five-vs-routed-20261226.jsonl ../docs/img/live-exit.svg`; each bar is its own run (CLAUDIA's 0.93 was read 4 hours after its 0.86; in that run the four pools without the CLMM pool came to 0.84). Method and runs in [`tests/fixtures`](tests/fixtures/README.md).</sub>

Checked on three real tokens (CLAUDIA, MIHAO, TWO; [`tests/fixtures`](tests/fixtures/README.md)):
the DLMM and Raydium CLMM swap reproductions match Jupiter's quotes through one pool to the
lamport; the program's count on a one-slot snapshot of CLAUDIA's five pools equals an integer
reference to the atom; and the count is 78-93% of what Jupiter sells over all routes. A borrow
over CLAUDIA's five pools costs about 219,000 compute units, past the default 200,000: the
borrower asks for more with a compute budget instruction. With each pair's first bin array and
the CLMM pool's one tick array it fits a legacy transaction (29 accounts with Pyth's, 1,143 bytes, the compute
budget instruction included) and counts the same as with all of them here, since against P* every
pair reaches 5% within its first array; with all 14 bin arrays (40 accounts, 1,506 bytes) it
needs a v0 transaction with a lookup table.

A DLMM pair whose x is the quote (the token as y) is refused, and is not worth counting yet: on
26 Dec 2026, across the seven tokens with a market, such pairs against SOL, USDC or USDT held at
most $76 of quote in all (BONK; $1 for USELESS, nothing for CLAUDIA, CATE, TROLL or TWO), where
the pairs with the token as x held $2,870 (KM) to $243,790 (CLAUDIA), SOL at $60
(`tests/fixtures/dlmm_sides.py`).

**Token-2022 collateral.** Pump's tokens are Token-2022 mints: 21 of the board's 29 tokens on
26 Dec 2026, CLAUDIA, CATE and TWO among the seven with a market. A market takes one as collateral
when its mint carries MetadataPointer and TokenMetadata and nothing else, as 20 of the 21 did
(ZOGE, with a transfer fee, is refused). Any other extension is refused at init: a permanent
delegate could take the vault's tokens, a transfer fee or hook would hand the vault less, pausable,
non-transferable or a default frozen state could stop withdrawals. A mint's extensions are fixed
when it is created, so the check at init holds. The collateral then moves through Token-2022; the
LiteSVM tests run CLAUDIA's real mint (`tests/fixtures/claudia_mint.bin`) through deposit,
borrow, withdraw and liquidation.

On devnet (27 Dec 2026, `scripts/lend-t22-devnet.mjs`, record in
[`devnet/t22_lend_record.json`](devnet/t22_lend_record.json)): a Token-2022 mint shaped like pump's
(MetadataPointer, TokenMetadata, no freeze authority) with a Token-2022 vault deposits $10,000,
borrows $8,515 at USELESS's 85.16% (refused at $8,517), repays and withdraws every atom back
through Token-2022; a mint with a permanent delegate is refused at init (`0x5e37`).

For every market, classic or Token-2022: the collateral mint may have no freeze authority (one
could freeze the vault and stop withdrawals and liquidation), and neither vault may have a close
authority or a delegate (a close authority kept from before the vault was handed to the market
could close it while empty and recreate it at the same address under another owner).

**The posted price, checked against the pools.** The authority posts the price the collateral is
valued at. A borrow over registered pools also turns the pools' best small-sale price (P*, the
count's own) into dollars and refuses the borrow (`0x5e3b`) when the posted price is more than 10%
from it either way: USDC and USDT count as $1, and for pools quoted in SOL the borrow passes Pyth's
SOL/USD account (the sponsored `7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE`, mainnet and
devnet), which must be fully verified, the SOL/USD feed, at most 60 seconds old and at most 30 ahead of the chain's clock. It uses
`check_ref` from [hl-price-guard](https://github.com/fabrknt/hl-price-guard) (`price-guard`
v0.5.0, already the source of the jump latch and the rolling limit). It catches a stale or
mistaken posted price, not a pool pushed in the same transaction: P* is the highest of the pools,
so pushing one up can only let through a posted price that is too high by as much, and the live
count still holds the loan to what the pools take.

A Raydium CLMM pool's tick arrays outside its default bitmap (in its bitmap extension) are not
counted: the count stops at the bitmap's edge, and a pool whose price is already outside counts
nothing. On 27 Dec 2026, across the ten tokens with a market that day, one pool against SOL, USDC or
USDT had its price outside (ME/USDC `82pU8g`, tick spacing 1: about $2,050 of USDC within a 5% move);
in every other pool with arrays in the extension, those arrays lie far past a 5% sale, and the three
tokens with a market at the end of the day (CLAUDIA, USELESS, CATE) have none in reach
(`tests/fixtures/clmm_bitmap.py`). Counting the extension waits until it holds more.

Liquidation here hands the collateral to the liquidator and sells nothing, so there is no
minimum to enforce yet. A liquidation that sells through a pool by CPI will revert the whole
transaction when the proceeds fall below the posted price × (1 − 5%): a manipulated or thin pool
then cannot take the collateral cheaply (as at DeFiTuna, July 2026, where the price check watched
the usual pool and the trade went through another).

**Liquidation.** Once a position owes more than its collateral's value times the liquidation
threshold, anyone may repay part or all of its debt and take collateral worth what they repaid plus
the bonus (`0x5e39` while it is within the threshold). Both come from the same entry:

| term | from the feed entry |
|---|---|
| threshold: the higher of the max LTV and 1 − the maintenance margin (the margin a perp market on the token gets: the crash over the time to liquidate, plus the fee) | `max_ltv_bps`, `maintenance_margin_bps` |
| bonus: the liquidation fee, sized to sell the cap through the exit | `liquidation_fee_bps` |

The market keeps the last terms it read from a genuine, fresh entry with a market, so a keeper that
stops or a token that loses its market does not stop liquidation; a riskier entry today (a higher
margin) brings it sooner. The price must be fresh: a fall bigger than the jump limit between two
posts leaves it stale, and liquidation waits until the authority rearms. A position worth less than its debt plus the
bonus gives all its collateral and keeps the rest of its debt (bad debt, not shared out here).

The collateral's price is posted by the market's authority. It goes through
[hl-price-guard](https://github.com/fabrknt/hl-price-guard)'s Rust crate (`price-guard`, pinned
`tag = "v0.5.0"`): a price more than `max_jump_bps` from the last accepted
one is refused and leaves the anchor where it was (`JumpLatch`, `0x5e36`), so it goes stale and
lending stops (`0x5e32`) until the authority rearms; the daily limit is its `Rolling` budget, so a
narrower exit applies at once and a wider one once the day's lending has aged out.

Instructions and accounts: the doc comment at the top of [`src/lib.rs`](src/lib.rs).

## On devnet

Program [`2pDLPA…`](https://explorer.solana.com/address/2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h?cluster=devnet).
`scripts/lend-devnet.mjs` opens a market whose test collateral stands in for USELESS (devnet has
no USELESS), priced at USELESS's price today, reading the feed's real USELESS entry. On 11 Dec 2026
(LTV 81.39%, cap $50K, exit $153K): $10,000 of collateral borrows $8,138; $8,140 is refused
(`0x5e33`), so is a borrow with another account in place of the entry (`0x5e31`), a price 50%
higher (`0x5e36`), and a borrow once the market holds $60K against the $50K cap (`0x5e34`);
withdrawing more than the debt allows is refused; repaying frees the collateral. Then a position
borrowed to the LTV is refused liquidation (`0x5e39`, 81.4% owed against an 83.73% threshold:
16.27% maintenance margin); after a 5% dip it owes 85.7%, and repaying $4,069 of it takes
collateral worth $4,147.94 (the 1.94% fee on top). The run has one signer, so the position's own
key liquidates it; the tests have a stranger do it. Every signature:
[`devnet/useless_lend_record.json`](devnet/useless_lend_record.json).

## Build, test, deploy

```bash
(cd ../feed && cargo build-sbf --tools-version v1.53 --arch v3)   # the tests load the feed's .so
cargo build-sbf --tools-version v1.53 --arch v3   # devnet takes SBPF v3
cargo test                                         # LiteSVM, with ../feed's .so and the SPL token program
solana program deploy target/deploy/sellable_lend.so   # solana-cli 4.x
```

Checked from a fresh clone on 10 Dec 2026 (`cargo-build-sbf` 2.2.1 builds both; deploying needs
solana-cli 4.x): 15 tests passed then; 21 now, with liquidation.

The LiteSVM tests (`tests/svm.rs`) run the compiled program with the feed program at its devnet
address and the real SPL token program: 21 tests, among them liquidation past the threshold for the
repaid amount plus the fee, an underwater position giving all its collateral, liquidation going on
after the keeper stops, and a riskier entry bringing it sooner; a borrower named without their
signature, an entry at the feed's seeds under another program, feed entries planted at the real
address each failing one check of the feed's `read_account` (magic, keeper, mint, owner, address), the vaults swapped for other
accounts, a copy of the market the program does not own, and lamports sent to a position's address
before it exists (which once blocked the first deposit). Each of 44 checks was removed in turn and a
test failed, except eight that another check already covers: liquidate's signer (the token program
refuses the transfer) and its zero threshold (no borrow, so no debt), the verdict (a no-market entry has a
zero LTV), a zero price (never posted, so stale), the position's owner and address (only the
program writes its fields), and init's signer and already-initialized checks (the system program
refuses both).

## Not here

Interest. Bad debt from an underwater position stays with that position. The authority
is trusted for the price and for which token's entry the market reads (on devnet, a mainnet token's
entry for a test mint); the feed's keeper is trusted for the settings. Unaudited, devnet only.

## The limit for any token, now

![CLAUDIA at 2026-12-28 05:20 UTC: $20,000 of collateral borrows $13,825 and a dollar millionth more is refused for the LTV (0x5e33); its five registered pools take $32,271 at 5% loss, all of the feed's $32,210 exit, so the LTV is the feed's own 69.13%](../docs/img/lend-page.png)

<sub>https://sellable-perps.fly.dev/lend?mint=2j5SaS7xy776qCBpyPQbZjyQSAtKiFgrwjfErthnW2ZM, captured
with headless Chrome at 1000×1250 (`--virtual-time-budget=30000 --screenshot`). The same minute:
TROLL $14,615 (pools 84% of the exit, the 80% row's 73.08%), NEET $14,011 (88%, 70.06%), USELESS
$0 (its registered pools 7% of the exit, under the table's last row).</sub>

`examples/borrow_limit.rs` runs this program in LiteSVM with the bytes deployed on devnet (read
from the program's data account), over the token's mainnet pools as `app/lend.ts` reads them at
one slot, and its entry in the feed on devnet. Every number is a simulated borrow's cutoff, found
by bisection, with the error the program gives one atom past it:

- **the limit**: the entry as written, a new position holding the collateral at the posted price;
- **what the pools take**: the same pools and price with a copy of the entry that limits nothing
  (fresh, 100% LTV, no table, no cap or exit), so only `0x5e3a` holds it; the LTV row then
  follows from the share of the entry's exit (`sellable_feed::ltv_at_share`).

What the tool decides, as a market's authority would:

- **Which pools.** Every pump AMM pool, Meteora DLMM pair (token as x) and Raydium CLMM pool of
  the mint against SOL, USDC or USDT (`getProgramAccounts` on mainnet). One quote, the one with
  the most on its side; its ten deepest tried in order, each registered (up to six, within 64
  accounts) if the program accepts it next to those before it and its own price is at most 5%
  above the deepest pool's. A pool's own price is read from the program's posted-price check:
  the middle of the band of prices it accepts (`0x5e3b` outside ±10%) with that pool alone.
- **Why the 5%.** P*, the best small sale among the registered pools, is the reference for all of
  them. On 2026-12-28 two of CLAUDIA's DLMM pairs, with $43 and $20 on their SOL side, priced it
  15% and 86% above the rest: registered, either would have left nothing counted. That fails
  safe, but it means an authority must choose pools by price, not only by depth.
- **Which price.** The deepest pool's own price is posted.

Found while building it: a token priced under $0.001 is priced coarsely, since the program keeps
prices in millionths of a dollar per whole token. BONK, at about $0.00001, posts as $0.000001, and
its pools' own prices read as 1, 2, 3 or 5 millionths. The page says so when the step passes 0.1%.
A token priced finer than that needs a price unit per atom, or more digits.

Checked by `tests/borrow_limit.test.mjs` (in CI after the program's tests): on CLAUDIA's five-pool
snapshot the tool registers all five, posts the pump AMM pool's $0.009594 (its y/x at SOL $69.26),
and the pools' count is the integer reference's 4,362,963.147763 tokens at that price, to the
micro-dollar. Built on Fly in its own stage of the `Dockerfile`.
