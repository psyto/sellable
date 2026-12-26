# Real pump AMM pools and Meteora DLMM pairs, for the live exit

Three mainnet pump AMM (pumpswap) pools of tokens Sellable's board gave a market at
2026-12-22 23:50 UTC (CLAUDIA, MIHAO, TWO), each with its token vault and mint, read at one slot
(486132493, 2026-12-26 08:36 UTC) from the public mainnet RPC:

```bash
python3 -I fetch.py pumpswap_pools.json Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr \
  Ho1aSG6WGH1FfXdEHrK2f4Ggt1Hoxo9s5jcLMDqeyeBz HdngvFTYVLFETcmv5ND3G3upH4yNR5r6NLyFUJtYD5mo
```

`*_pool.bin` and `*_base_vault.bin` are those accounts' bytes, as `tests/svm.rs` loads them. All
three tokens are Token-2022 mints, and so are their vaults. Sellable lend moves only classic SPL
tokens, so the tests put a classic mint at CLAUDIA's address: the pool and vault stay the real
bytes.

## What was checked

**The layout.** `Pool` after the 8-byte discriminator `f19a6d0411b16dbc`: bump, index (u16),
creator, base mint (43), quote mint (75), LP mint, base vault (139), quote vault (171), LP supply
(203), coin creator (211). The base vault is a token account of the base mint owned by the pool.

**The count, against Jupiter through each pool alone** (`check_pool_only.py`, `dexes=Pump.fun
Amm`, 2026-12-26 about 08:37 UTC). Selling dx = x·5/95 tokens, x the base vault's balance:

| pool | average over the vault price y/x | Jupiter's small-sale price over y/x | average over a small sale |
|---|---|---|---|
| CLAUDIA | 0.95167 | 1.00175 | 0.95001 |
| MIHAO | 0.95343 | 1.00360 | 0.95001 |
| TWO | 0.95985 | 1.01035 | 0.95002 |

Against a small sale, the feed's measure (`engine/jupiter.ts`, `routerExitUsd`), the loss is
5.00% in every pool: x is the vault's balance, and the fee comes off the proceeds, so it cancels.
The price itself sits above y/x: the pool adds about 17.58 SOL to its quote side (a u64 at
offset 245), and a pool's fee falls as it grows (about 0.30%, 0.55% and 0.85% here). Neither
changes the count in tokens. Real sells on TWO's pool, from vault balances before and after, paid
1.017 times y·dx/(x + dx): the added quote less the LP's 0.20%.

**The pool alone against every route** (`check_routed.py`, `routed-20261226.jsonl`, 08:42 UTC):
the tokens Jupiter sells at 5% loss over all routes, and the pool's count.

| token | pool's count | Jupiter, all routes | pool / all |
|---|---|---|---|
| CLAUDIA | 1,403,959 | 4,787,427 | 0.293 |
| MIHAO | 1,794,770 | 5,090,910 | 0.353 |
| TWO | 2,345,854 | 7,743,510 | 0.303 |

The rest goes through Meteora DLMM (and, for CLAUDIA, Raydium CLMM). A market that registers
only its pump AMM pool lends about a third of what the feed allows.

**The pump AMM quote side** ([pump-public-docs](https://github.com/pump-fun/pump-public-docs),
`NEGATIVE_VIRTUAL_QUOTE_RESERVES.md`): sales are priced on the quote vault plus
`virtual_quote_reserves`, a signed i128 at offset 245 (17.58 SOL on all three pools here, though
`PUMP_SWAP_README.md` still says it is 0 everywhere). v2 trades keep fees in the vault and take them
off this field, so the raw vault is not liquidity.

## Meteora DLMM

`claudia_all/` holds CLAUDIA's pump AMM pool with both vaults and its three DLMM pairs with their bin
arrays, read at one slot (486141941, 2026-12-26 09:10 UTC) by `fetch_claudia_all.py`. Layout:
`LbPair` is 904 bytes (base factor 8, filter 10, decay 12, reduction 14, variable fee control 16,
max accumulator 20, base fee power 34, accumulator 40, reference 44, index reference 48, last
update 56, active bin 76, bin step 80, status 82, activation type 86, x mint 88, y mint 120,
activation point 816). A `BinArray` is 10,136 bytes: index at 8, pair at 24, then 70 bins of
144 bytes (amount x, amount y, price as Q64.64 y atoms per x atom). The stored prices equal
(1 + bin step)^id in every bin read.

**The swap, against Jupiter through one pair** (`dlmm_sim.py`, `dlmm_vs_jup.py`, 09:02 UTC): the
fee comes off the tokens in, and it rises with each bin crossed (the volatility accumulator).
Where Jupiter routed the whole sale through one pair, the simulation gave the same proceeds to
the lamport: CLAUDIA 4Xtav 30,000 and 80,000 tokens (the second crosses a bin, fee 0.7500% to
0.7525%), TWO cC5k 100,000 and 400,000 tokens (the second crosses a bin, with the references inside the
decay period).

**One reference price.** Counting each pool against its own small sale overcounted: a pool with a
higher fee starts lower, so 5% below its own price is more below the best. Pumpswap plus all DLMM
pairs came to 1.06-1.21 times Jupiter's all-route exit. Counting every pool against the best small
sale among them, P* (`ref_count.py`, `ref_vs_routed.py`, `ref-vs-routed-20261226.jsonl`, 09:09 UTC,
pump fee bound 1%):

| token | counted | Jupiter, all routes | counted / all |
|---|---|---|---|
| CLAUDIA (pump + 3 DLMM; Raydium CLMM not read) | 4,128,338 | 4,784,204 | 0.863 |
| MIHAO (pump + 3 DLMM) | 3,377,251 | 4,310,166 | 0.784 |
| TWO (pump + 3 DLMM) | 7,105,132 | 7,874,743 | 0.902 |

`ref_fixture.py` computes the same count on `claudia_all/` offline, at the tests' unix time
1,800,000,000: 4,128,343.456530 tokens, which `tests/svm.rs` requires of the program to the atom.
