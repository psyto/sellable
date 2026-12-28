# NEXT

## Now (2026-12-28)
- `/lend` and `/api/lend` are live on Fly (05:00 UTC), `min_machines_running = 1` (Hiro's OK). The keeper wrote again at 05:19 UTC; CLAUDIA $13,825 on $20K, TROLL $14,615, NEET $14,011, USELESS $0.
- The CoinGecko Analyst key ends 12-31: the board, the keeper and so /lend's limit depend on it. /lend's pool count and price do not (chain only).

## Next
- `borrow_limit` MCP tool in exit-hub, calling `GET https://sellable-perps.fly.dev/api/lend` (the public entry). On hold: exit-hub changes wait for the data.fabrknt.com move (memory project_recompose_hold_1228).
- Exit count on 01-04: devnet borrows from keys not his (getSignaturesForAddress on 2pDLPA…), /api/lend lookups (no counter yet: add one with the deploy).

## Found, for the program
- Prices are micro-dollars per whole token: under $0.001 the step is coarser than 0.1% (BONK posts as $0.000001). A price unit per atom would fix it (needs a program change and a migration).
- P* takes a DLMM pair's active bin price even when its y side is empty: one stale pair registered stops all lending. /lend avoids it by choice of pools; the program could skip empty bins for P*.
