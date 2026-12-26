# Sellable's feed on Solana

Per-token risk settings in accounts any Solana program can read in a transaction, without
calling an API: max loan-to-value, initial and maintenance margin, liquidation fee, max price
move per slot and the open-interest cap they are priced for, with how much of the token can be
sold at 5% loss. Written every hour, from the live board, by a keeper.

| | devnet |
|---|---|
| Program | `8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox` |
| Keeper | `BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF` |
| A token's account | PDA `["feed", keeper, mint]` under the program |

## Reading it

- **No account means no market**, and so does a verdict other than 0 (1 no pool over $100K,
  2 under $10K sellable, 3 mint authority live, 4 freeze authority live, 5 top 10 holders over
  half; every setting is then 0).
- Check the owner (the program), the address (from the keeper's key and the mint), and how old
  `updated_slot` is. The keeper rewrites a token every hour while the board shows it; a token that
  leaves the board, or a board that stops refreshing, leaves the entry to go stale. Treat a stale
  entry as no growth, not as permission.
- `read_account` in `src/lib.rs` does those checks for a Rust program.

Layout (152 bytes, little-endian; an entry written before the LTV table is 128 bytes and is
lengthened the first time the keeper writes a table to it):

| Offset | Field |
|---|---|
| 0 | `SELLFEED` |
| 8 | version (1) |
| 9 | bump |
| 10 | verdict (0 = market) |
| 16 | keeper |
| 48 | mint |
| 80 | updated slot (u64) |
| 88 | updated unix time (i64) |
| 96 | open-interest cap, USD e6 (u64): $50K a side, as the board prices it |
| 104 | sellable at 5% loss, USD e6 (u64) |
| 112 | max LTV, bps (u16) |
| 114 | initial margin, bps |
| 116 | maintenance margin, bps |
| 118 | liquidation fee, bps |
| 120 | max price move per slot, bps |
| 122 | 1 when the LTV table holds the keeper's numbers (u8) |
| 128 | LTV table: the max LTV, bps, if the exit were 95, 90, 85, 80, 70, 60, 50, 40, 30 and 20% of what was measured (10 × u16; never rising as the share falls, none above the max LTV) |

The table is for a lender that measures the exit itself (Sellable lend counts its pools in each
borrow): it takes the row of the largest share at or below the one it measures, and 0 under 20%
(`ltv_at_share` in `src/lib.rs`). The keeper writes it once `FEED_LTV_TABLE=1`.

## Read by

Sellable's matcher for Percolator (`percolator/matcher`, tag 9; devnet
`5gnPet2Xn4t5HCyqpdEcmx98AZaW5bNXE781ACaQETZH`) holds a maker's position to the entry's
open-interest cap on every fill, and lets nothing grow when the entry is missing, fake, stale or
gives no market. On devnet, a Percolator market's maker is held to USELESS's $50K entry:
`percolator/devnet/useless_feed_record.json`.

Sellable's screen reads each token's entry under its settings (`GET /api/feed?mint=<mint>` in
`app/server.ts`, with the same checks as `read`: owner, magic, version, keeper and mint) and says
when it has not been rewritten for over 2 hours.
## Build, test, deploy

```bash
cargo build-sbf --tools-version v1.53 --arch v3   # devnet takes SBPF v3, not v0
cargo test                                         # unit tests and LiteSVM tests on the .so
solana program deploy target/deploy/sellable_feed.so   # solana-cli 4.x; 2.2 refuses v3
```

13 tests: 4 unit tests and 9 in LiteSVM on the compiled program (`tests/svm.rs`), among them
the keeper alone writing and closing its own address (and only with its signature), every kind of
bad setting refused, malformed writes, a stranger's lamports at the address, and accounts the
program never writes planted straight into the ledger, each passing every check but one. Each of 27
checks (here and in `read_account`, which the lending program's tests plant entries for) was removed
in turn, and a test failed every time; built with a clean `target/sbpfv3-solana-solana` (one left by
older platform-tools built a program that failed the tests).

The keeper is `scripts/feed-keeper.mjs` (Node, no packages), run twice an hour by
the recorder on AWS Lambda (`recorder/lambda.mjs`) with a devnet-only key.
