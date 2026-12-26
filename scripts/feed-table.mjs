// The feed's LTV table as the keeper writes it (feed/src/lib.rs LTV_EXIT_SHARES_BPS, check_table).

export const SHARES_BPS = [9500, 9000, 8500, 8000, 7000, 6000, 5000, 4000, 3000, 2000];

/**
 * The screen's LTV at each exit share (lending.max_ltv_when_exit_is), in bps, rounded down and never
 * rising as the share falls nor above the max LTV, as the program requires. Throws when the screen
 * gives none or other shares: in table mode the keeper then writes nothing for the token, rather
 * than a write without the table, which would drop the one stored and with it the lower LTV.
 */
export function ltvTable(lending, ltvBps) {
  const rows = lending?.max_ltv_when_exit_is;
  if (!Array.isArray(rows) || rows.length !== SHARES_BPS.length || rows.some((r, i) => Math.round(r?.exit_share * 10_000) !== SHARES_BPS[i] || !Number.isFinite(r?.max_ltv))) {
    throw new Error("the screen gave no LTV table at the feed's exit shares");
  }
  let prev = ltvBps;
  return rows.map((r) => (prev = Math.min(prev, Math.max(0, Math.floor(r.max_ltv * 10_000 + 1e-6)))));
}
