import sys,time,json,urllib.request,urllib.parse; sys.path.insert(0,'.')
from dlmm_sim import *
lbk=sys.argv[1]; amts=[int(a) for a in sys.argv[2:]]
for amt in amts:
    p,bins,slot,_=load(lbk,4,True)
    q={"inputMint":p["x_mint"],"outputMint":p["y_mint"],"amount":amt,"slippageBps":50,"dexes":"Meteora DLMM"}
    j=json.load(urllib.request.urlopen("https://lite-api.jup.ag/swap/v1/quote?"+urllib.parse.urlencode(q)))
    rp=j["routePlan"]; mine,left=quote_out(p,bins,int(time.time()),amt)
    single = len(rp)==1 and rp[0]["swapInfo"]["ammKey"]==lbk
    print(amt,"slot",slot,"jup ctx",j.get("contextSlot"),"single pool" if single else [(r["swapInfo"]["ammKey"][:6],r["percent"]) for r in rp],"jup",j["outAmount"],"mine",mine,"ratio %.6f"%(mine/int(j["outAmount"])) if single else "")
    time.sleep(1.5)
