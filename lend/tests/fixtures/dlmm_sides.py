"""Which side of Meteora DLMM pairs a token sits on, and how much quote (SOL, USDC, USDT) each side holds.

Usage: python3 dlmm_sides.py <board_mints.txt>   (lines "mint symbol stop", as /api/board gives them)
Quote reserves only: the x reserve where the token is y, the y reserve where the token is x.
"""
import sys, time, base64
sys.path.insert(0, '.')
from b58 import *
DLMM = "LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo"
DEEP = {"So11111111111111111111111111111111111111112": "SOL", "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v": "USDC", "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB": "USDT"}
X_MINT, Y_MINT, RES_X, RES_Y = 88, 120, 152, 184

def side(mint, token_off, quote_off, reserve_off):
    r = rpc("getProgramAccounts", [DLMM, {"encoding": "base64", "dataSlice": {"offset": 88, "length": 128}, "filters": [{"dataSize": 904}, {"memcmp": {"offset": token_off, "bytes": mint}}]}])
    keys = []
    for a in r:
        d = base64.b64decode(a["account"]["data"][0])
        q = b58(d[quote_off - 88:quote_off - 56])
        if q in DEEP:
            keys.append((a["pubkey"], DEEP[q], b58(d[reserve_off - 88:reserve_off - 56])))
    tot = {}
    for i in range(0, len(keys), 50):
        vs = rpc("getMultipleAccounts", [[k[2] for k in keys[i:i + 50]], {"encoding": "jsonParsed"}])["value"]
        for k, v in zip(keys[i:i + 50], vs):
            if v:
                tot[k[1]] = tot.get(k[1], 0) + float(v["data"]["parsed"]["info"]["tokenAmount"]["uiAmountString"])
        time.sleep(0.5)
    return len(r), {k: round(v, 3) for k, v in tot.items() if v}

for line in open(sys.argv[1]):
    mint, sym, stop = line.split()[:3]
    if stop != "None":
        continue
    ny, qy = side(mint, Y_MINT, X_MINT, RES_X)
    nx, qx = side(mint, X_MINT, Y_MINT, RES_Y)
    print(f"{sym}: token as y {ny} pairs, quote {qy} | token as x {nx} pairs, quote {qx}")
    time.sleep(1)
