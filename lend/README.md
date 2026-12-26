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
written hourly. A market's authority may also register up to four pump AMM pools of the token
(`set pools`, tag 8). From then on, every borrow reads those pools' token vaults in the same
transaction and refuses (`0x5e3a`) once the day's lending plus the loan passes what they take now
at 5% loss against a small sale. That is the feed's own measure, x·L/(1−L) of each vault. It only
ever lowers the feed's limit: liquidity added for the borrow lifts nothing past the feed's exit,
and the day's limit stored in the market is never set from it, so a pool thinned for a moment
stops lending only while it stays thin. What it catches is a pool emptied between the keeper's
writes. Reading one pool costs 3,766 compute units (11,776 to 15,542 for a borrow).

Checked on three real pools (CLAUDIA, MIHAO, TWO; [`tests/fixtures`](tests/fixtures/README.md)):
the count matches Jupiter's quote through each pool to 0.00002. But it is limited: **one pump AMM
pool is 29-35% of what Jupiter sells over all routes**, and the rest goes through Meteora DLMM.
Two more gaps before mainnet: the pools' tokens are Token-2022 and this program moves only classic
SPL tokens, and the tokens are valued at the authority's posted price, not the pool's own.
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
