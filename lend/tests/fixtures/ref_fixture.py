"""The live count on lend/tests/fixtures/claudia_all, offline, at unix time `now`: what tests/svm.rs must get."""
import sys, struct, json
sys.path.insert(0, '.')
from dlmm_sim import fee_rate, refs, FEE_PRECISION
from ref_count import pump_tokens, Q, cdiv
import clmm_sim
fx = sys.argv[1]; now = int(sys.argv[2]); fee_bps = int(sys.argv[3]); pools = sys.argv[4:]
rec = json.load(open(f"{fx}/claudia_all.json"))
import os; arrays_limit = int(os.environ.get("CLMM_ARRAYS", "99"))
raw = lambda k: open(f"{fx}/claudia_all/{k}.bin", "rb").read()
def pair(k, arrays):
    d = raw(k)
    p = dict(zip("base_factor filter decay reduction vfc max_va min_bin max_bin protocol_share power".split(), struct.unpack_from('<HHHHIIiiHB', d, 8)))
    p["va"], p["vref"], p["iref"], p["last"] = struct.unpack_from('<IIi4xq', d, 40)
    p["active"] = struct.unpack_from('<i', d, 76)[0]; p["bin_step"] = struct.unpack_from('<H', d, 80)[0]
    p["status"], p["activation_type"] = d[82], d[86]; p["activation_point"] = struct.unpack_from('<Q', d, 816)[0]
    bins = {}
    for a in arrays:
        bd = raw(a); idx = struct.unpack_from('<q', bd, 8)[0]
        for b in range(70):
            o = 56 + 144 * b; ax, ay = struct.unpack_from('<QQ', bd, o); bins[idx * 70 + b] = (ax, ay, int.from_bytes(bd[o+16:o+32], 'little'))
    return p, bins
def walk(p, bins):
    vref, iref = refs(p, now); b = p["active"]
    while b in bins:
        f = fee_rate(p, min(vref + abs(iref - b) * 10_000, p["max_va"])); yield b, bins[b][1], bins[b][2], f; b -= 1
refs_, items = [], []
for k in pools:
    if k == rec["pump"]["pool"]:
        d = raw(k); x = int.from_bytes(raw(rec["pump"]["base_vault"])[64:72], 'little'); y = int.from_bytes(raw(rec["pump"]["quote_vault"])[64:72], 'little')
        v = int.from_bytes(d[245:261], 'little', signed=True); s = {"x": x, "y_eff": y + v}
        refs_.append((s["y_eff"] << 64) // x); items.append(("pump", s))
    elif k == rec.get("clmm", {}).get("pool"):
        c = rec["clmm"]; cp = clmm_sim.Pool(raw(k), raw(c["config"]), [])
        cp.bitmap = int.from_bytes(raw(k)[904:1032], 'little'); coll0 = raw(k)[73:105] == raw(rec["pump"]["pool"])[43:75]
        given = []
        for st, a in sorted(c["arrays"].items(), key=lambda x: int(x[0]), reverse=coll0):
            st = int(st); d = raw(a); nets = {}
            for i in range(60):
                o = 44 + 168 * i; n = int.from_bytes(d[o + 4:o + 20], 'little', signed=True)
                if any(d[o + 20:o + 36]) or any(d[o + 124:o + 140]): nets[st + i * cp.spacing] = n
            given.append((st, nets))
        span = 60 * cp.spacing; cur = (cp.tick // span) * span
        given = [g for g in given if (g[0] <= cur if coll0 else g[0] >= cur)][:arrays_limit]
        refs_.append(clmm_sim.small_price(cp, coll0)); items.append(("clmm", (cp, given, coll0)))
    else:
        p, bins = pair(k, rec["pairs"][k])
        b, ay, price, f = next(walk(p, bins))
        refs_.append(price * (FEE_PRECISION - f) // FEE_PRECISION + 1); items.append(("dlmm", (p, bins)))
        print(k[:6], "active", p["active"], "status", p["status"], "activation", p["activation_type"], p["activation_point"], "arrays", len(rec["pairs"][k]), file=sys.stderr)
P = max(refs_); K = cdiv(P * 9_500, 10_000)
parts = []
for kind, it in items:
    if kind == "pump": parts.append(pump_tokens(it, fee_bps, K))
    elif kind == "clmm": parts.append(clmm_sim.count(it[0], K, it[1], it[2]))
    else:
        p, bins = it; G = V = 0
        for b, ay, price, f in walk(p, bins):
            if ay == 0: continue
            if price == 0: break
            net = cdiv(ay << 64, price); gross = cdiv(net * FEE_PRECISION, FEE_PRECISION - f)
            if G + gross >= 1 << 64: break
            if V + ay < cdiv((G + gross) * K, Q): break
            G += gross; V += ay
        parts.append(G)
print(json.dumps({"P_q64": P, "K_q64": K, "parts": parts, "total": sum(parts)}))
