"""Raydium CLMM exact-input swap, integer for integer (fee from the config, no dynamic fee), and the count against P*."""
import struct
Q64 = 1 << 64
MAXU = (1 << 128) - 1
C = [0xfffcb933bd6fb800, 0xfff97272373d4000, 0xfff2e50f5f657000, 0xffe5caca7e10f000, 0xffcb9843d60f7000, 0xff973b41fa98e800,
     0xff2ea16466c9b000, 0xfe5dee046a9a3800, 0xfcbe86c7900bb000, 0xf987a7253ac65800, 0xf3392b0822bb6000, 0xe7159475a2caf000,
     0xd097f3bdfd2f2000, 0xa9f746462d9f8000, 0x70d869a156f31c00, 0x31be135f97ed3200, 0x9aa508b5b85a500, 0x5d6af8dedc582c, 0x2216e584f5fa]
def sqrt_at(t):
    a = abs(t); r = C[0] if a & 1 else Q64
    for i in range(1, 19):
        if a >> i & 1: r = (r * C[i]) >> 64
    return MAXU // r if t > 0 else r
def cdiv(a, b): return -(-a // b)
def d0(sa, sb, L, up):  # token0 between two sqrt prices
    if sa > sb: sa, sb = sb, sa
    n = (L << 64) * (sb - sa); den = sa * sb
    return cdiv(n, den) if up else n // den
def d1(sa, sb, L, up):
    if sa > sb: sa, sb = sb, sa
    n = L * (sb - sa); return cdiv(n, Q64) if up else n >> 64
class Pool:
    def __init__(s, pool, config, arrays):
        u = lambda b, o, f: struct.unpack_from(f, b, o)[0]
        s.m0, s.m1 = pool[73:105], pool[105:137]; s.spacing = u(pool, 235, '<H')
        s.L = int.from_bytes(pool[237:253], 'little'); s.sp = int.from_bytes(pool[253:269], 'little'); s.tick = u(pool, 269, '<i')
        s.status = pool[389]; s.fee_on = pool[390]; s.dyn = pool[1096:1176]
        s.fee = u(config, 47, '<I')
        s.net = {}  # tick -> liquidity_net
        for a in arrays:
            st = u(a, 40, '<i')
            for i in range(60):
                o = 44 + 168 * i; n = int.from_bytes(a[o + 4:o + 20], 'little', signed=True)
                # initialized: liquidity on the tick, or limit orders (each ends a swap step)
                if any(a[o + 20:o + 36]) or any(a[o + 124:o + 140]): s.net[st + i * s.spacing] = n
    def segments(s, zero_for_one):
        """(sqrt from, sqrt to, liquidity) in swap order until liquidity runs out or the read ticks end."""
        L, sp = s.L, s.sp
        ticks = sorted(t for t in s.net if (t <= s.tick if zero_for_one else t > s.tick))
        if zero_for_one: ticks.reverse()
        for t in ticks:
            st = sqrt_at(t); yield sp, st, L
            L = L - s.net[t] if zero_for_one else L + s.net[t]; sp = st
        yield sp, (4295048016 + 1 if zero_for_one else 79226673521066979257578248091 - 1), L
    def swap_in(s, amt, zero_for_one):
        """Raydium's compute_swap loop, exact input, the fee on the input or on the output."""
        fee_in = {0: True, 1: zero_for_one, 2: not zero_for_one}[s.fee_on]; f = s.fee; out = 0; rem = amt
        for sa, sb, L in s.segments(zero_for_one):
            if rem == 0: break
            if L == 0: continue
            calc = rem * (10**6 - f) // 10**6 if fee_in else rem
            ain = d0(sa, sb, L, True) if zero_for_one else d1(sa, sb, L, True)
            if calc >= ain:
                aout = d1(sa, sb, L, False) if zero_for_one else d0(sa, sb, L, False); reached = True
            else:
                if zero_for_one:
                    n1 = L << 64; den = n1 + calc * sa; sn = cdiv(n1 * sa, den)
                else:
                    sn = sa + (calc << 64) // L
                ain = d0(sa, sn, L, True) if zero_for_one else d1(sa, sn, L, True)
                aout = d1(sa, sn, L, False) if zero_for_one else d0(sa, sn, L, False); reached = False
            if fee_in:
                feeamt = rem - ain if not reached else cdiv(ain * f, 10**6 - f)
                rem -= ain + feeamt
            else:
                fa = cdiv(aout * f, 10**6); aout -= fa
                rem = 0 if not reached else rem - ain
            out += aout
        return out

# ---- The count, as the program does it (conservative rounding at every step) ----
MIN_TICK, MAX_TICK = -443636, 443636
def mul_shr64(a, b, up):
    p = a * b; r = cdiv(p, Q64) if up else p >> 64
    return r if r < 1 << 128 else None
def adiv(L, s, up):  # L·2^64/s
    n = L << 64; r = cdiv(n, s) if up else n // s
    return r if r < 1 << 128 else None
def amounts(sa, base, s, L, up):
    """Tokens in (rounded up) and quote out (rounded down) from sqrt price sa to s; base = floor(L·2^64/sa)."""
    if up:
        t = mul_shr64(L, s - sa, True); b = adiv(L, s, True)
        o = None if b is None else max(0, base - b)
    else:
        a = adiv(L, s, True); t = None if a is None else a - base
        o = mul_shr64(L, sa - s, False)
    return t, o
def with_fee(t, o, f, fee_in):
    if fee_in: return t + cdiv(t * f, 10**6 - f), o
    return t, o - cdiv(o * f, 10**6)
def small_price(p, collateral_is_0):
    """Q64 quote atoms per collateral atom of a small sale, never below it."""
    if collateral_is_0: r = mul_shr64(p.sp, p.sp, True)
    else:
        u = MAXU // p.sp + 1; r = mul_shr64(u, u, True)
    f = 10**6 - p.fee
    return r // 10**6 * f + cdiv(r % 10**6 * f, 10**6) + 1
def ok(G, V, K): return G < (1 << 64) - 1 and V >= cdiv(G * K, Q64)
def count(p, K, arrays_given, collateral_is_0):
    up = not collateral_is_0; fee_in = {0: True, 1: collateral_is_0, 2: not collateral_is_0}[p.fee_on]; f = p.fee
    span = 60 * p.spacing; cur = p.tick // span
    G = V = 0; L = p.L; s = p.sp; ta = p.tick
    assert sqrt_at(p.tick) <= s <= sqrt_at(p.tick + 1)
    def seg(sa, ta, tb, L):
        nonlocal G, V
        sb = sqrt_at(tb)
        if L == 0 or sa == sb: return True
        base = adiv(L, sa, False)
        if base is None: return False
        t, o = amounts(sa, base, sb, L, up)
        if t is not None and o is not None:
            g, v = with_fee(t, o, f, fee_in)
            if ok(G + g, V + v, K): G += g; V += v; return True
        lo, hi = (ta if up else ta + 1), tb; best = (0, 0)
        while abs(hi - lo) > 1:
            mid = lo + (hi - lo) // 2 if hi > lo else lo - (lo - hi) // 2
            t, o = amounts(sa, base, sqrt_at(mid), L, up)
            if t is not None and o is not None:
                g, v = with_fee(t, o, f, fee_in)
                if ok(G + g, V + v, K): lo, best = mid, (g, v); continue
            hi = mid
        G += best[0]; V += best[1]; return False
    given = list(arrays_given); idx = cur; step = 1 if up else -1
    if not -512 <= idx < 512: return 0
    while -512 <= idx < 512:
        if p.bitmap >> (idx + 512) & 1:
            if not given:  # the next initialized array is not given: count to its edge, then stop
                edge = idx * span if up else (idx + 1) * span
                if (edge > ta) if up else (edge <= ta): seg(s, ta, max(MIN_TICK, min(MAX_TICK, edge)), L)
                return G
            st, nets = given.pop(0)
            assert st == idx * span
            order = range(60) if up else range(59, -1, -1)
            for i in order:
                t = st + i * p.spacing
                if (t <= p.tick) if up else (t > p.tick): continue
                if t not in nets: continue
                n = nets[t]
                if not seg(s, ta, t, L): return G
                L = L + n if up else L - n; s = sqrt_at(t); ta = t if up else t - 1
        idx += step
    edge = min(MAX_TICK, 512 * span) if up else max(MIN_TICK, -512 * span)
    seg(s, ta, edge, L)
    return G
