# NEXT

## Now (2026-12-28)
- `/lend` and `/api/lend` are on main (056d5d8), not deployed. Fly deploy waits for Hiro's OK; the image now has a Rust stage (litesvm), so the first remote build is slow. After deploy: open `/lend?mint=2j5SaS7xy776qCBpyPQbZjyQSAtKiFgrwjfErthnW2ZM`.
- **The feed has been stale since 12-27 13:19 UTC**: all 28 devnet entries are more than 2 h old, so the lend program lends nothing (0x5e31) and /lend shows $0 for every token. Cause: Fly `min_machines_running = 0`, so the site sleeps and the keeper Lambda (`sellable-recorder-keeper`, every 30 min) wakes a machine whose board is empty ("keeper no complete board yet"). Options: set `min_machines_running = 1` (back to what it was until judging), or turn the `sellable-recorder-board` rule back on (its visits keep the site warm). Hiro's call: it costs money / changes AWS.
- The CoinGecko Analyst key ends 12-31: the board, the keeper and so /lend's limit depend on it. /lend's pool count and price do not (chain only).

## Next
- `borrow_limit` MCP tool in exit-hub, calling `GET https://sellable-perps.fly.dev/api/lend` (the public entry). On hold: exit-hub changes wait for the data.fabrknt.com move (memory project_recompose_hold_1228).
- Retake `docs/img/lend-page.png` once the feed is fresh (the picture now shows $0 / 0x5e31).
- Exit count on 01-04: devnet borrows from keys not his (getSignaturesForAddress on 2pDLPA…), /api/lend lookups (no counter yet: add one with the deploy).

## Found, for the program
- Prices are micro-dollars per whole token: under $0.001 the step is coarser than 0.1% (BONK posts as $0.000001). A price unit per atom would fix it (needs a program change and a migration).
- P* takes a DLMM pair's active bin price even when its y side is empty: one stale pair registered stops all lending. /lend avoids it by choice of pools; the program could skip empty bins for P*.
