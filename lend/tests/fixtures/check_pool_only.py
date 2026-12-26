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
def tokens(x,L,f): return x*(L-f)*10000//((10000-L)*(10000-f))
for p in sys.argv[2:]:
    d=base64.b64decode(fx[p]["data"]); mint=b58(d[43:75]); bv=b58(d[139:171]); qv=b58(d[171:203])
    r=rpc("getMultipleAccounts",[[bv,qv],{"encoding":"base64"}]); slot=r["context"]["slot"]
    x,y=[int.from_bytes(base64.b64decode(a["data"][0])[64:72],'little') for a in r["value"]]
    for f in (0,):
        dx=tokens(x,500,f)
        q=urllib.parse.urlencode({"inputMint":mint,"outputMint":"So11111111111111111111111111111111111111112","amount":dx,"slippageBps":50,"dexes":"Pump.fun Amm","onlyDirectRoutes":"true"})
        j=json.load(urllib.request.urlopen("https://lite-api.jup.ag/swap/v1/quote?"+q))
        out=int(j["outAmount"]); avg=out/(dx*y/x)
        print(p[:6],"slot",slot,"f",f,"dx",dx,"out",out,"avg/mid %.5f"%avg,"loss %.3f%%"%((1-avg)*100),[rp["swapInfo"]["ammKey"][:6]+" "+rp["swapInfo"]["label"] for rp in j["routePlan"]])
        time.sleep(1.2)
