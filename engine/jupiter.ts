// The exit width measured on Jupiter's router: the largest sale into SOL whose average price is
// within `loss` of a $100 sale's. Jupiter routes across the Solana venues it knows, so this is what
// can be sold now, not an estimate. Quotes are free and need no key (lite-api).

const JUP = "https://lite-api.jup.ag/swap/v1/quote";
const SOL = "So11111111111111111111111111111111111111112";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function quote(mint: string, atoms: bigint): Promise<number> {
  for (let i = 0; i < 4; i++) {
    const r = await fetch(`${JUP}?inputMint=${mint}&outputMint=${SOL}&amount=${atoms}&slippageBps=50`, { signal: AbortSignal.timeout(20_000) });
    await sleep(700); // stay under the free rate limit
    if (r.status === 429) {
      await sleep(5000);
      continue;
    }
    const j = await r.json();
    if (!j.outAmount) throw new Error(`Jupiter: ${String(j.error ?? r.status).slice(0, 100)}`);
    return Number(j.outAmount);
  }
  throw new Error("Jupiter rate limited");
}

/** USD sellable at `loss` average loss, to within a factor of about 1.2 (`steps` bisections). */
export async function routerExitUsd(mint: string, decimals: number, priceUsd: number, loss = 0.05, steps = 5): Promise<number> {
  const atomsFor = (usd: number) => BigInt(Math.max(1, Math.round((usd / priceUsd) * 10 ** decimals)));
  const perUsd = async (usd: number) => (await quote(mint, atomsFor(usd))) / usd;
  const ref = await perUsd(100);
  const lossAt = async (usd: number) => 1 - (await perUsd(usd)) / ref;
  let lo = 100;
  let hi = 10_000;
  while ((await lossAt(hi)) < loss && hi < 1e9) {
    lo = hi;
    hi *= 8;
  }
  for (let i = 0; i < steps; i++) {
    const mid = Math.sqrt(lo * hi);
    if ((await lossAt(mid)) < loss) lo = mid;
    else hi = mid;
  }
  return lo;
}
