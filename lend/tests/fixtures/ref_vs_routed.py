import sys,time,json; sys.path.insert(0,'.')
from ref_count import *
from total_vs_routed import TOK, routed
for name,(pump,dl) in TOK.items():
    parts, rs, P = count([pump], dl, int(time.time()))
    mint = pump_state(pump)["base_mint"]; x = pump_state(pump)["x"]
    r = routed(mint, x); tot = sum(parts)
    print(json.dumps({"token":name,"parts":parts,"ref_q64_over_best":[round(a/P,4) if a else None for a in rs],"counted":tot,"jupiter_routed":r,"counted_over_routed":round(tot/r,3)}))
