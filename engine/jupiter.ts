// The exit width measured on Jupiter's router: the largest sale into SOL whose average price is
// within `loss` of a $100 sale's. Jupiter routes across the Solana venues it knows, so this is what
// can be sold now, not an estimate. Quotes are free and need no key (lite-api).

const JUP = "https://lite-api.jup.ag/swap/v1/quote";
const SOL = "So11111111111111111111111111111111111111112";
// A wait that a cancelled lookup does not sit out.
const sleep = (ms: number, signal?: AbortSignal) =>
  new Promise<void>((go, no) => {
    if (signal?.aborted) return no(signal.reason);
    const t = setTimeout(() => {
      signal?.removeEventListener("abort", stop);
      go();
    }, ms);
    const stop = () => {
      clearTimeout(t);
      no(signal!.reason);
    };
    signal?.addEventListener("abort", stop, { once: true });
  });

// One quote every 700 ms for the whole process (about 85 a minute), however many lookups run:
// the keyless endpoint allows about 100 per window.
const GAP_MS = 700;
let nextSlot = 0;
async function paced(signal?: AbortSignal): Promise<void> {
  const now = Date.now();
  const at = Math.max(now, nextSlot);
  nextSlot = at + GAP_MS;
  if (at > now) await sleep(at - now, signal);
}

async function quote(mint: string, atoms: bigint, signal?: AbortSignal): Promise<number> {
  for (let i = 0; i < 4; i++) {
    await paced(signal);
    signal?.throwIfAborted();
    const timeout = AbortSignal.timeout(20_000);
    const r = await fetch(`${JUP}?inputMint=${mint}&outputMint=${SOL}&amount=${atoms}&slippageBps=50`, { signal: signal ? AbortSignal.any([signal, timeout]) : timeout });
    if (r.status === 429) {
      // wait for the window to reset when Jupiter says when (seconds since epoch), else 5 s
      const reset = Number(r.headers.get("x-ratelimit-reset"));
      await sleep(reset > 1e9 ? Math.min(60_000, Math.max(1000, reset * 1000 - Date.now())) : 5000, signal);
      continue;
    }
    const j = await r.json();
    if (!j.outAmount) throw new Error(`Jupiter: ${String(j.error ?? r.status).slice(0, 100)}`);
    return Number(j.outAmount);
  }
  throw new Error("Jupiter rate limited");
}

/** USD sellable at `loss` average loss, to within a factor of about 1.2 (`steps` bisections). */
export async function routerExitUsd(mint: string, decimals: number, priceUsd: number, loss = 0.05, steps = 5, signal?: AbortSignal): Promise<number> {
  const atomsFor = (usd: number) => BigInt(Math.max(1, Math.round((usd / priceUsd) * 10 ** decimals)));
  const perUsd = async (usd: number) => (await quote(mint, atomsFor(usd), signal)) / usd;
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
