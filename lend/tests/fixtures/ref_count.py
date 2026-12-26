"""Integer reference of the on-chain live count: one reference price P* for all pools (Q64.64 quote atoms per token atom)."""
import sys, time, base64, struct, json
sys.path.insert(0, '.')
from dlmm_sim import load, fee_rate, refs, FEE_PRECISION
from b58 import *
Q = 1 << 64
def cdiv(a, b): return -(-a // b)

def pump_state(pool_key):
    d = base64.b64decode(rpc("getAccountInfo", [pool_key, {"encoding": "base64"}])["value"]["data"][0])
    bv, qv = b58(d[139:171]), b58(d[171:203])
    r = rpc("getMultipleAccounts", [[bv, qv], {"encoding": "base64"}])["value"]
    x, y = [int.from_bytes(base64.b64decode(a["data"][0])[64:72], 'little') for a in r]
    v = int.from_bytes(d[245:261], 'little', signed=True) if len(d) >= 261 else 0
    return {"x": x, "y_eff": y + v, "base_mint": b58(d[43:75]), "quote_mint": b58(d[75:107])}

def pump_ref(s): return s["y_eff"] * Q // s["x"]           # before fees: an upper bound on a small sale
def pump_tokens(s, fee_bps, K):
    a = s["y_eff"] * (10_000 - fee_bps) // 10_000
    lim = (a << 64) // K
    return max(0, lim - s["x"])

def dlmm_bins(p, bins, now):
    vref, iref = refs(p, now); b = p["active"]
    while b in bins:
        va = min(vref + abs(iref - b) * 10_000, p["max_va"]); f = fee_rate(p, va)
        ax, ay, price = bins[b]
        yield b, ay, price, f
        b -= 1
def dlmm_ref(p, bins, now):
    b, ay, price, f = next(dlmm_bins(p, bins, now))     # the active bin's price after its fee
    return price * (FEE_PRECISION - f) // FEE_PRECISION + 1 if price else None
def dlmm_tokens(p, bins, now, K):
    G = V = 0
    for b, ay, price, f in dlmm_bins(p, bins, now):
        if ay == 0: continue
        if price == 0: break
        net = cdiv(ay << 64, price); gross = cdiv(net * FEE_PRECISION, FEE_PRECISION - f)
        need = cdiv((G + gross) * K, Q)
        if V + ay < need: break
        G += gross; V += ay
    return G

def count(pumps, dlmms, now, fee_bps=100, loss_bps=500):
    ps = [pump_state(k) for k in pumps]
    ds = [load(k, 6, True)[:2] for k in dlmms]
    refs_ = [pump_ref(s) for s in ps] + [dlmm_ref(p, b, now) for p, b in ds]
    P = max(r for r in refs_ if r)
    K = cdiv(P * (10_000 - loss_bps), 10_000)
    parts = [pump_tokens(s, fee_bps, K) for s in ps] + [dlmm_tokens(p, b, now, K) for p, b in ds]
    return parts, refs_, P
