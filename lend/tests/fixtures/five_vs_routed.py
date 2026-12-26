"""CLAUDIA's five pools (pump AMM, three DLMM pairs, Raydium CLMM) read in one slot, counted against P* by
ref_fixture.py, next to what Jupiter sells over all routes at 5% average loss. Run from a scratch copy of this
directory (fetch_claudia_all.py overwrites claudia_all/): python3 five_vs_routed.py"""
import sys, json, subprocess, time
sys.path.insert(0, '.')
from total_vs_routed import routed
subprocess.run([sys.executable, "-I", "fetch_claudia_all.py", "."], check=True, stdout=subprocess.DEVNULL)
pools = ["Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr", "4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116",
         "GvR6ZGhxFrh2MDdzX2wLtEhCwaFKZPCRE1e2Hn4gFhtr", "7zEvbdNAVVCok2o37XGzo49Ub2rZfyaGy1xYV9F5rt47", "Cn3A8CjrTqbAZ9drYkE2KBkCdnorSNdCg4rrmjtWqF4j"]
c = json.loads(subprocess.run([sys.executable, "-I", "ref_fixture.py", ".", str(int(time.time())), "100"] + pools,
                              check=True, capture_output=True, text=True).stdout)
r = json.load(open("claudia_all.json"))
x = int.from_bytes(open(f"claudia_all/{r['pump']['base_vault']}.bin", "rb").read()[64:72], 'little')
R = routed("2j5SaS7xy776qCBpyPQbZjyQSAtKiFgrwjfErthnW2ZM", x)
no_clmm = c["total"] - c["parts"][4]
print(json.dumps({"token": "CLAUDIA", "slot": r["slot"], "parts": c["parts"], "counted": c["total"], "without_clmm": no_clmm,
                  "jupiter_routed": R, "counted_over_routed": round(c["total"] / R, 3), "without_clmm_over_routed": round(no_clmm / R, 3)}))
