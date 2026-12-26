"""The live count on lend/tests/fixtures/claudia_all, offline, at unix time `now`: what tests/svm.rs must get."""
import sys, struct, json
sys.path.insert(0, '.')
from dlmm_sim import fee_rate, refs, FEE_PRECISION
from ref_count import pump_tokens, Q, cdiv
fx = sys.argv[1]; now = int(sys.argv[2]); fee_bps = int(sys.argv[3]); pools = sys.argv[4:]
rec = json.load(open(f"{fx}/claudia_all.json"))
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
    else:
        p, bins = pair(k, rec["pairs"][k])
        b, ay, price, f = next(walk(p, bins))
        refs_.append(price * (FEE_PRECISION - f) // FEE_PRECISION + 1); items.append(("dlmm", (p, bins)))
        print(k[:6], "active", p["active"], "status", p["status"], "activation", p["activation_type"], p["activation_point"], "arrays", len(rec["pairs"][k]), file=sys.stderr)
P = max(refs_); K = cdiv(P * 9_500, 10_000)
parts = []
for kind, it in items:
    if kind == "pump": parts.append(pump_tokens(it, fee_bps, K))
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
