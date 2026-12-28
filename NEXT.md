# NEXT

## Now (2026-12-28)
- `/lend` and `/api/lend` are live on Fly (05:00 UTC), `min_machines_running = 1` (Hiro's OK). The keeper wrote again at 05:19 UTC; CLAUDIA $13,825 on $20K, TROLL $14,615, NEET $14,011, USELESS $0.
- The CoinGecko Analyst key ends 12-31: the board, the keeper and so /lend's limit depend on it. /lend's pool count and price do not (chain only).

## Off CoinGecko, onto the chain (Hiro 12-28: "チェーンから読む形に移して"; the key is NOT renewed, ends 12-31)
Fallback in place (engine/chain-live.ts): with no key or a refused one, board = exit data's list, inputs from the chain. Blockers before 12-31:
- top-10 share: public RPC refuses getTokenLargestAccounts → every token hits the holder stop → lend lends nothing. Needs a keyed RPC in `MAINNET_RPC` on Fly (Hiro: account). 12-28: Hiro's Alchemy key answered 429 "Monthly capacity limit exceeded" even for getMultipleAccounts: not set. Waiting for a new app's or another provider's URL; test it with getTokenLargestAccounts, then `fly secrets set MAINNET_RPC=…`.
- done 12-28: prices/* public in the bucket; the fallback deployed to Fly.
- 18 of exit data's 30 have no pool over $100K: the board gets smaller, by the model's own rule.

| input | now | to |
|---|---|---|
| name, symbol, decimals, mint/freeze authority | chain (engine/chain-token.ts, 12-28; pushed, Fly deploy pending) | done |
| top-10 share | CoinGecko | chain via getTokenLargestAccounts, which the public RPC refuses: needs an RPC with a key in `MAINNET_RPC` (Hiro's call). Without it, after 12-31 every token hits the holder stop |
| 5-minute bars (volatility) | CoinGecko | the recorder's prices (job `prices`, rule `sellable-recorder-prices`, s3 prices/<day>.jsonl, since 12-28 05:40 UTC); 7 days kept by about 01-04. Close only: the trades estimate (volume) goes |
| board's token list | CoinGecko trending pools | exit data's Solana list (chain, public API) |
| pools and their reserves; exit width | CoinGecko pools; Jupiter's router | `depth`: the chain sell computation cut out of exit-hub as a public package (Hiro approved 12-28), once exit-hub's data.fabrknt.com hold lifts. scripts/pools.mjs covers only pump AMM, DLMM, CLMM until then |

## Next
- `borrow_limit` MCP tool in exit-hub, calling `GET https://sellable-perps.fly.dev/api/lend` (the public entry). On hold: exit-hub changes wait for the data.fabrknt.com move (memory project_recompose_hold_1228).
- Exit count on 01-04: devnet borrows from keys not his (getSignaturesForAddress on 2pDLPA…), /api/lend lookups (no counter yet: add one with the deploy).

## Found, for the program
- Prices are micro-dollars per whole token: under $0.001 the step is coarser than 0.1% (BONK posts as $0.000001). A price unit per atom would fix it (needs a program change and a migration).
- P* takes a DLMM pair's active bin price even when its y side is empty: one stale pair registered stops all lending. /lend avoids it by choice of pools; the program could skip empty bins for P*.
