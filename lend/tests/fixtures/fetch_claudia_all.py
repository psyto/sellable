"""One slot: CLAUDIA's pump AMM pool with both vaults, and its three DLMM pairs with up to 6 bin arrays each (from the
active bin down), into lend/tests/fixtures/claudia_all.json and .bin files."""
import sys, struct, base64, json
sys.path.insert(0, '.')
from b58 import *
from solders.pubkey import Pubkey
out_dir = sys.argv[1]
DLMM = Pubkey.from_string("LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo")
PUMP_POOL = "Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr"
PAIRS = ["4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116", "GvR6ZGhxFrh2MDdzX2wLtEhCwaFKZPCRE1e2Hn4gFhtr", "7zEvbdNAVVCok2o37XGzo49Ub2rZfyaGy1xYV9F5rt47"]
pre = rpc("getMultipleAccounts", [[PUMP_POOL] + PAIRS, {"encoding": "base64"}])["value"]
pd = base64.b64decode(pre[0]["data"][0])
keys = [PUMP_POOL, b58(pd[139:171]), b58(pd[171:203])]
arrays = {}
for k, v in zip(PAIRS, pre[1:]):
    d = base64.b64decode(v["data"][0]); active = struct.unpack_from('<i', d, 76)[0]
    a0 = active // 70
    arrays[k] = [str(Pubkey.find_program_address([b"bin_array", bytes(Pubkey.from_string(k)), struct.pack('<q', a0 - i)], DLMM)[0]) for i in range(6)]
    keys += [k] + arrays[k]
r = rpc("getMultipleAccounts", [keys, {"encoding": "base64"}])
rec = {"slot": r["context"]["slot"], "accounts": {}, "pairs": {}}
for k, v in zip(keys, r["value"]):
    if v is None: continue
    rec["accounts"][k] = {"owner": v["owner"], "lamports": v["lamports"], "len": len(base64.b64decode(v["data"][0]))}
    open(f"{out_dir}/claudia_all/{k}.bin", "wb").write(base64.b64decode(v["data"][0]))
for k in PAIRS:
    rec["pairs"][k] = [a for a in arrays[k] if a in rec["accounts"]]
rec["pump"] = {"pool": keys[0], "base_vault": keys[1], "quote_vault": keys[2]}
json.dump(rec, open(f"{out_dir}/claudia_all.json", "w"), indent=1)
print("slot", rec["slot"], {k[:6]: len(v) for k, v in rec["pairs"].items()})
