import json, sys, base64, urllib.request
RPC = "https://api.mainnet-beta.solana.com"
B = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'
def b58(b):
    n = int.from_bytes(b, 'big'); s = ''
    while n: n, r = divmod(n, 58); s = B[r] + s
    return '1' * (len(b) - len(b.lstrip(b'\0'))) + s
def rpc(method, params):
    req = urllib.request.Request(RPC, json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode(), {"content-type": "application/json"})
    return json.load(urllib.request.urlopen(req))["result"]
pools = sys.argv[2:]
r = rpc("getMultipleAccounts", [pools, {"encoding": "base64"}])
vaults = []
for v in r["value"]:
    d = base64.b64decode(v["data"][0])
    vaults += [b58(d[139:171]), b58(d[171:203]), b58(d[43:75])]
r2 = rpc("getMultipleAccounts", [pools + vaults, {"encoding": "base64"}])
out = {"slot": r2["context"]["slot"], "rpc": RPC, "accounts": {}}
for k, v in zip(pools + vaults, r2["value"]):
    out["accounts"][k] = {"owner": v["owner"], "lamports": v["lamports"], "data": v["data"][0]}
json.dump(out, open(sys.argv[1], "w"), indent=1)
print("slot", out["slot"])
for i, p in enumerate(pools):
    bv, qv, mint = vaults[3*i:3*i+3]
    a = out["accounts"]
    bd = base64.b64decode(a[bv]["data"]); qd = base64.b64decode(a[qv]["data"]); md = base64.b64decode(a[mint]["data"])
    print(p, "mint", mint, "mint owner", a[mint]["owner"], "decimals", md[44], "base", int.from_bytes(bd[64:72], 'little'), "quote", int.from_bytes(qd[64:72], 'little'), "vault owner prog", a[bv]["owner"], "state", bd[108])
