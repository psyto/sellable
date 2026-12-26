import json, sys, base64, urllib.request, urllib.parse, time
fx = json.load(open(sys.argv[1]))["accounts"]
B='123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'
def b58(b):
    n=int.from_bytes(b,'big');s=''
    while n: n,r=divmod(n,58);s=B[r]+s
    return '1'*(len(b)-len(b.lstrip(b'\0')))+s
RPC="https://api.mainnet-beta.solana.com"
def rpc(m,p):
    r=urllib.request.Request(RPC,json.dumps({"jsonrpc":"2.0","id":1,"method":m,"params":p}).encode(),{"content-type":"application/json"});return json.load(urllib.request.urlopen(r))["result"]
def quote(mint, amt, dex=None):
    q={"inputMint":mint,"outputMint":"So11111111111111111111111111111111111111112","amount":int(amt),"slippageBps":50}
    if dex: q["dexes"]=dex
    time.sleep(1.1)
    j=json.load(urllib.request.urlopen("https://lite-api.jup.ag/swap/v1/quote?"+urllib.parse.urlencode(q)))
    return int(j["outAmount"]), j
def exit_tokens(mint, x, dex):
    small = x//200000
    ref = quote(mint, small, dex)[0]/small
    loss = lambda a: 1 - (quote(mint,a,dex)[0]/a)/ref
    lo, hi = small, x//20
    while loss(hi) < 0.05: lo, hi = hi, hi*4
    for _ in range(7):
        m=int((lo*hi)**0.5)
        if loss(m) < 0.05: lo=m
        else: hi=m
    return lo
for name,p in [("CLAUDIA","Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr"),("MIHAO","Ho1aSG6WGH1FfXdEHrK2f4Ggt1Hoxo9s5jcLMDqeyeBz"),("TWO","HdngvFTYVLFETcmv5ND3G3upH4yNR5r6NLyFUJtYD5mo")]:
    d=base64.b64decode(fx[p]["data"]); mint=b58(d[43:75]); bv=b58(d[139:171])
    r=rpc("getMultipleAccounts",[[bv],{"encoding":"base64"}]); x=int.from_bytes(base64.b64decode(r["value"][0]["data"][0])[64:72],'little')
    onchain = x*500//9500
    routed = exit_tokens(mint, x, None)
    _, j = quote(mint, routed)
    labels = sorted({rp["swapInfo"]["label"] for rp in j["routePlan"]})
    print(json.dumps({"token":name,"slot":r["context"]["slot"],"vault_x":x,"onchain_tokens":onchain,"jupiter_routed_tokens":routed,"onchain_over_routed":round(onchain/routed,3),"routes_at_exit":labels}))
