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

The collateral's price is posted by the market's authority. It goes through
[hl-price-guard](https://github.com/fabrknt/hl-price-guard)'s Rust crate (`price-guard`, pinned
`rev = "e3dd640"`, the commit of `v0.5.0`): a price more than `max_jump_bps` from the last accepted
one is refused and leaves the anchor where it was (`JumpLatch`, `0x5e36`), so it goes stale and
lending stops (`0x5e32`) until the authority rearms; the daily limit is its `Rolling` budget, so a
narrower exit applies at once and a wider one once the day's lending has aged out.

Instructions and accounts: the doc comment at the top of [`src/lib.rs`](src/lib.rs).

## On devnet

Program [`2pDLPA…`](https://explorer.solana.com/address/2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h?cluster=devnet).
`scripts/lend-devnet.mjs` opens a market whose test collateral stands in for USELESS (devnet has
no USELESS), priced at USELESS's price today, reading the feed's real USELESS entry. On 10 Dec 2026
(LTV 80.33%, cap $50K, exit $153K): $10,000 of collateral borrows $8,032; $8,034 is refused
(`0x5e33`), so is a borrow with another account in place of the entry (`0x5e31`), a price 50%
higher (`0x5e36`), and a borrow once the market holds $60K against the $50K cap (`0x5e34`);
withdrawing more than the debt allows is refused; repaying frees the collateral. Every signature:
[`devnet/useless_lend_record.json`](devnet/useless_lend_record.json).

## Build, test, deploy

```bash
(cd ../feed && cargo build-sbf --tools-version v1.53 --arch v3)   # the tests load the feed's .so
cargo build-sbf --tools-version v1.53 --arch v3   # devnet takes SBPF v3
cargo test                                         # LiteSVM, with ../feed's .so and the SPL token program
solana program deploy target/deploy/sellable_lend.so   # solana-cli 4.x
```

Checked from a fresh clone on 10 Dec 2026 (`cargo-build-sbf` 2.2.1 builds both; deploying needs
solana-cli 4.x): 15 tests pass.

The LiteSVM tests (`tests/svm.rs`) run the compiled program with the feed program at its devnet
address and the real SPL token program: 15 tests, among them a borrower named without their
signature, an entry at the feed's seeds under another program, the vaults swapped for other
accounts, a copy of the market the program does not own, and lamports sent to a position's address
before it exists (which once blocked the first deposit). Each of 30 checks was removed in turn and a
test failed, except six that another check already covers: the verdict (a no-market entry has a
zero LTV), a zero price (never posted, so stale), the position's owner and address (only the
program writes its fields), and init's signer and already-initialized checks (the system program
refuses both).

## Not here

Liquidation and interest: a position whose collateral falls stays open with its debt. The authority
is trusted for the price and for which token's entry the market reads (on devnet, a mainnet token's
entry for a test mint); the feed's keeper is trusted for the settings. Unaudited, devnet only.
