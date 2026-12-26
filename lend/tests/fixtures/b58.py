import json,urllib.request,time,base64
B='123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'
def b58(b):
    n=int.from_bytes(b,'big');s=''
    while n: n,r=divmod(n,58);s=B[r]+s
    return '1'*(len(b)-len(b.lstrip(b'\0')))+s
def b58d(s):
    n=0
    for c in s: n=n*58+B.index(c)
    b=n.to_bytes(32,'big'); return b
RPC="https://api.mainnet-beta.solana.com"
def rpc(m,p):
    r=urllib.request.Request(RPC,json.dumps({"jsonrpc":"2.0","id":1,"method":m,"params":p}).encode(),{"content-type":"application/json"})
    for i in range(6):
        j=json.load(urllib.request.urlopen(r))
        if "result" in j: return j["result"]
        time.sleep(3)
    raise SystemExit(str(j)[:300])
