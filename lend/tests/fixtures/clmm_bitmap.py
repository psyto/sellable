"""Raydium CLMM pools of the given tokens against SOL, USDC or USDT: is the current price inside the
pool's default tick-array bitmap (array index in [-512, 512)), and does the bitmap extension hold any
initialized arrays (the arrays lend does not count)?

Usage: python3 clmm_bitmap.py <mints.txt>   (lines "mint symbol")
Prints per pool: id, quote, tick spacing, current array index, inside, liquidity, extension bits.
"""
import sys, time, base64, struct
sys.path.insert(0, '.')
from b58 import *
from solders.pubkey import Pubkey
CLMM = "CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK"
DEEP = {"So11111111111111111111111111111111111111112": "SOL", "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v": "USDC", "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB": "USDT"}
for line in open(sys.argv[1]):
    mint, sym = line.split()[:2]
    out = []
    for off in (73, 105):  # the token as mint0, then as mint1
        for a in rpc("getProgramAccounts", [CLMM, {"encoding": "base64", "filters": [{"dataSize": 1544}, {"memcmp": {"offset": off, "bytes": mint}}]}]):
            d = base64.b64decode(a["account"]["data"][0])
            q = b58(d[105:137]) if off == 73 else b58(d[73:105])
            if q not in DEEP:
                continue
            sp = struct.unpack_from('<H', d, 235)[0]
            liq = int.from_bytes(d[237:253], 'little')
            idx = struct.unpack_from('<i', d, 269)[0] // (60 * sp)
            ext = str(Pubkey.find_program_address([b"pool_tick_array_bitmap_extension", bytes(Pubkey.from_string(a["pubkey"]))], Pubkey.from_string(CLMM))[0])
            v = rpc("getAccountInfo", [ext, {"encoding": "base64"}])["value"]
            bits = sum(bin(b).count('1') for b in base64.b64decode(v["data"][0])[40:40 + 1792]) if v else None
            out.append((a["pubkey"][:6], DEEP[q], sp, idx, -512 <= idx < 512, liq, bits))
        time.sleep(2)
    print(sym, out, flush=True)
