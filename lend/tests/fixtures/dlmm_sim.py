"""DLMM sell simulation: sell X (or Y) into an LbPair, bin by bin, as the program's swap does."""
import sys, struct, base64, time
sys.path.insert(0, '.')
from b58 import *
from solders.pubkey import Pubkey
PROG = Pubkey.from_string("LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo")
FEE_PRECISION = 10**9; MAX_FEE = 10**8; BPS = 10_000

def load(lb_key, n_arrays=4, sell_x=True):
    lb = Pubkey.from_string(lb_key)
    v = rpc("getAccountInfo", [lb_key, {"encoding": "base64"}])
    d = base64.b64decode(v["value"]["data"][0]); slot = v["context"]["slot"]
    p = dict(zip("base_factor filter decay reduction vfc max_va min_bin max_bin protocol_share power".split(), struct.unpack_from('<HHHHIIiiHB', d, 8)))
    p["va"], p["vref"], p["iref"], p["last"] = struct.unpack_from('<IIi4xq', d, 40)
    p["active"] = struct.unpack_from('<i', d, 76)[0]; p["bin_step"] = struct.unpack_from('<H', d, 80)[0]; p["status"] = d[82]
    p["x_mint"], p["y_mint"] = b58(d[88:120]), b58(d[120:152])
    a0 = p["active"] // 70
    idxs = [a0 - i for i in range(n_arrays)] if sell_x else [a0 + i for i in range(n_arrays)]
    keys = [str(Pubkey.find_program_address([b"bin_array", bytes(lb), struct.pack('<q', i)], PROG)[0]) for i in idxs]
    r = rpc("getMultipleAccounts", [keys, {"encoding": "base64"}])
    bins = {}
    for v in r["value"]:
        if not v: break
        bd = base64.b64decode(v["data"][0]); idx = struct.unpack_from('<q', bd, 8)[0]
        for b in range(70):
            o = 56 + 144 * b
            ax, ay = struct.unpack_from('<QQ', bd, o); price = int.from_bytes(bd[o+16:o+32], 'little')
            bins[idx * 70 + b] = (ax, ay, price)
    return p, bins, slot, d

def fee_rate(p, va):
    base = p["base_factor"] * p["bin_step"] * 10 * 10 ** p["power"]
    var = 0
    if p["vfc"] > 0:
        var = (p["vfc"] * (va * p["bin_step"]) ** 2 + 99_999_999_999) // 100_000_000_000
    return min(base + var, MAX_FEE)

def refs(p, now):
    vref, iref = p["vref"], p["iref"]
    el = now - p["last"]
    if el >= p["filter"]:
        iref = p["active"]
        vref = p["va"] * p["reduction"] // BPS if el < p["decay"] else 0
    return vref, iref

def sell_path(p, bins, now, sell_x=True):
    """Yield (gross_in, out) per bin from the active bin outward (full bins)."""
    vref, iref = refs(p, now)
    b = p["active"]; step = -1 if sell_x else 1
    while b in bins:
        va = min(vref + abs(iref - b) * BPS, p["max_va"])
        f = fee_rate(p, va)
        ax, ay, price = bins[b]
        if sell_x:
            out = ay; net = -(-(ay << 64) // price) if price else 0   # X needed, rounded up
        else:
            out = ax; net = -(-(ax * price) >> 64)
        if out:
            gross = -(-net * FEE_PRECISION // (FEE_PRECISION - f))
            yield b, gross, out, f
        b += step

def quote_out(p, bins, now, amount, sell_x=True):
    left = amount; total = 0
    for b, gross, out, f in sell_path(p, bins, now, sell_x):
        if left >= gross:
            left -= gross; total += out
        else:
            net = left * (FEE_PRECISION - f) // FEE_PRECISION
            ax, ay, price = bins[b]
            total += (net * price >> 64) if sell_x else (net << 64) // price
            left = 0; break
    return total, left

def exit_tokens(p, bins, now, loss_bps=500, sell_x=True):
    """Most gross tokens sold at <= loss against a small sale's price (the active bin after its fee)."""
    path = list(sell_path(p, bins, now, sell_x))
    if not path: return 0
    b0, g0, o0, f0 = path[0]
    # value of `out` in units of a small sale: out / small_price; small_price = out0/g0 per gross token
    keep = 1 - loss_bps / 1e4
    G = 0; V = 0.0  # tokens in, value in small-sale tokens
    for b, g, o, f in path:
        q = (o / g) / (o0 / g0)   # value per token here, relative to a small sale
        if (V + g * q) >= keep * (G + g):
            G += g; V += g * q
        else:
            t = (V - keep * G) / (keep - q)
            return G + max(0, int(t))
    return G  # ran out of bins read
