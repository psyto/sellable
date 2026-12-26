"""One slot: CLAUDIA's pump AMM pool with both vaults, its three DLMM pairs with both reserves and up to 6 bin arrays each
(from the active bin down), and its Raydium CLMM pool with its config, both vaults and every initialized tick array of
the default bitmap, into lend/tests/fixtures/claudia_all.json and .bin files."""
import sys, struct, base64, json
sys.path.insert(0, '.')
from b58 import *
from solders.pubkey import Pubkey
out_dir = sys.argv[1]
DLMM = Pubkey.from_string("LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo")
PUMP_POOL = "Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr"
CLMM = Pubkey.from_string("CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK")
CLMM_POOL = "Cn3A8CjrTqbAZ9drYkE2KBkCdnorSNdCg4rrmjtWqF4j"
PAIRS = ["4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116", "GvR6ZGhxFrh2MDdzX2wLtEhCwaFKZPCRE1e2Hn4gFhtr", "7zEvbdNAVVCok2o37XGzo49Ub2rZfyaGy1xYV9F5rt47"]
pre = rpc("getMultipleAccounts", [[PUMP_POOL] + PAIRS + [CLMM_POOL], {"encoding": "base64"}])["value"]
pd = base64.b64decode(pre[0]["data"][0])
keys = [PUMP_POOL, b58(pd[139:171]), b58(pd[171:203])]
arrays = {}
reserves = {}
for k, v in zip(PAIRS, pre[1:4]):
    d = base64.b64decode(v["data"][0]); active = struct.unpack_from('<i', d, 76)[0]
    a0 = active // 70
    arrays[k] = [str(Pubkey.find_program_address([b"bin_array", bytes(Pubkey.from_string(k)), struct.pack('<q', a0 - i)], DLMM)[0]) for i in range(6)]
    reserves[k] = [b58(d[152:184]), b58(d[184:216])]
    keys += [k] + reserves[k] + arrays[k]
cd = base64.b64decode(pre[4]["data"][0]); spacing = struct.unpack_from('<H', cd, 235)[0]; bm = int.from_bytes(cd[904:1032], 'little')
starts = [(b - 512) * 60 * spacing for b in range(1024) if bm >> b & 1]
clmm_arrays = [str(Pubkey.find_program_address([b"tick_array", bytes(Pubkey.from_string(CLMM_POOL)), struct.pack('>i', st)], CLMM)[0]) for st in starts]
clmm_keys = [CLMM_POOL, b58(cd[9:41]), b58(cd[137:169]), b58(cd[169:201])]
keys += clmm_keys + clmm_arrays
r = rpc("getMultipleAccounts", [keys, {"encoding": "base64"}])
rec = {"slot": r["context"]["slot"], "accounts": {}, "pairs": {}}
for k, v in zip(keys, r["value"]):
    if v is None: continue
    rec["accounts"][k] = {"owner": v["owner"], "lamports": v["lamports"], "len": len(base64.b64decode(v["data"][0]))}
    open(f"{out_dir}/claudia_all/{k}.bin", "wb").write(base64.b64decode(v["data"][0]))
for k in PAIRS:
    rec["pairs"][k] = [a for a in arrays[k] if a in rec["accounts"]]
rec["reserves"] = reserves
rec["clmm"] = {"pool": CLMM_POOL, "config": clmm_keys[1], "vaults": clmm_keys[2:], "arrays": dict(zip(map(str, starts), clmm_arrays))}
rec["pump"] = {"pool": keys[0], "base_vault": keys[1], "quote_vault": keys[2]}
json.dump(rec, open(f"{out_dir}/claudia_all.json", "w"), indent=1)
print("slot", rec["slot"], {k[:6]: len(v) for k, v in rec["pairs"].items()})
