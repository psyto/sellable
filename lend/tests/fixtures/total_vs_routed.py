import sys,time,json,base64,urllib.request,urllib.parse; sys.path.insert(0,'.')
from dlmm_sim import *
TOK={"CLAUDIA":("Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr",["4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116","GvR6ZGhxFrh2MDdzX2wLtEhCwaFKZPCRE1e2Hn4gFhtr","7zEvbdNAVVCok2o37XGzo49Ub2rZfyaGy1xYV9F5rt47"]),
     "MIHAO":("Ho1aSG6WGH1FfXdEHrK2f4Ggt1Hoxo9s5jcLMDqeyeBz",["8N9bUK6zfZFmuGa4dEpeEoj9Cs4VZSxhdMCMtZALHR5z","92iqiEu5XADScMugFLSjaQUqS1uAKWeCsstNuJo35Cbs","9ViFN1A2FG2aL69Uu3dZwVMbcSdKuuMM5PLouZmguK2e"]),
     "TWO":("HdngvFTYVLFETcmv5ND3G3upH4yNR5r6NLyFUJtYD5mo",["cC5kYKLWpD1nmCwvb8YGtZjqNuyAbe58b8HeuZiAuJV","7sq5ejLNeUB16YJrWc5eVjCjnnzbjUNkpy827AJL9BRs","GmTsd1xXh64hEatXggA5nPZUPEkXy8FAaYmCJUU6hZZw"])}
def quote(mint, amt):
    q={"inputMint":mint,"outputMint":"So11111111111111111111111111111111111111112","amount":int(amt),"slippageBps":50}
    time.sleep(1.1); return int(json.load(urllib.request.urlopen("https://lite-api.jup.ag/swap/v1/quote?"+urllib.parse.urlencode(q)))["outAmount"])
def routed(mint, x):
    small=x//200000; ref=quote(mint,small)/small
    loss=lambda a: 1-(quote(mint,a)/a)/ref
    lo,hi=small,x//20
    while loss(hi)<0.05: lo,hi=hi,hi*4
    for _ in range(7):
        m=int((lo*hi)**0.5)
        if loss(m)<0.05: lo=m
        else: hi=m
    return lo
if __name__ == "__main__":
  for name,(pump,dlmms) in TOK.items():
      d=base64.b64decode(rpc("getAccountInfo",[pump,{"encoding":"base64"}])["value"]["data"][0]); mint=b58(d[43:75]); bv=b58(d[139:171])
      x=int.from_bytes(base64.b64decode(rpc("getAccountInfo",[bv,{"encoding":"base64"}])["value"]["data"][0])[64:72],'little')
      pump_t=x*500//9500; parts={"pumpswap":pump_t}
      for lbk in dlmms:
          p,bins,slot,_=load(lbk,6,p_sell:=True) if False else load(lbk,6,True)
          sell_x = p["x_mint"]==mint
          if not sell_x: p,bins,slot,_=load(lbk,6,False)
          parts[lbk[:6]+(" x" if sell_x else " y")]=exit_tokens(p,bins,int(time.time()),500,sell_x)
      r=routed(mint,x); tot=sum(parts.values())
      print(json.dumps({"token":name,"parts":parts,"counted":tot,"jupiter_routed":r,"counted_over_routed":round(tot/r,3),"pump_over_routed":round(pump_t/r,3)}))
