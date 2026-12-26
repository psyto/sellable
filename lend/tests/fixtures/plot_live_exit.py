"""The live count over Jupiter's all-route exit at 5% loss: pump AMM pool alone, with the DLMM pairs, and (CLAUDIA, the
one with a Raydium CLMM pool) with that too.

(from lend/) python3 -I tests/fixtures/plot_live_exit.py tests/fixtures/routed-20261226.jsonl tests/fixtures/ref-vs-routed-20261226.jsonl tests/fixtures/five-vs-routed-20261226.jsonl ../docs/img/live-exit.svg
"""
import json
import sys

pump_only = {r["token"]: r["onchain_over_routed"] for r in map(json.loads, open(sys.argv[1]))}
with_dlmm = {r["token"]: r["counted_over_routed"] for r in map(json.loads, open(sys.argv[2]))}
with_clmm = {r["token"]: r["counted_over_routed"] for r in map(json.loads, open(sys.argv[3]))}
tokens = ["CLAUDIA", "MIHAO", "TWO"]

W, H = 760, 380
left, right, top = 110, 40, 74
plot_w = W - left - right
bar_h, gap, group = 18, 2, 84
ink, ink2, grid, axis = "#191919", "#666666", "#e7e7e7", "#c2c2c2"
c_pump, c_all, c_clmm = "#257de0", "#f47230", "#00b894"
x = lambda v: left + v * plot_w

out = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" font-family="-apple-system, Segoe UI, Helvetica, Arial, sans-serif">',
       f'<rect width="{W}" height="{H}" fill="#ffffff"/>',
       f'<text x="{left}" y="24" font-size="15" font-weight="600" fill="{ink}">Counted in the borrow, as a share of what Jupiter sells over all routes at 5% loss</text>',
       f'<text x="{left}" y="44" font-size="12" fill="{ink2}">Mainnet, 2026-12-26 UTC. Never above what a router splitting across the same pools sells.</text>']
for v in (0, 0.25, 0.5, 0.75, 1.0):
    out.append(f'<line x1="{x(v):.1f}" y1="{top}" x2="{x(v):.1f}" y2="{top + group * 3}" stroke="{grid if v < 1 else axis}" stroke-width="1"/>')
    out.append(f'<text x="{x(v):.1f}" y="{top + group * 3 + 16}" font-size="11" fill="{ink2}" text-anchor="middle">{v:.2f}</text>')
out.append(f'<text x="{x(1.0) - 4:.1f}" y="{top - 6}" font-size="11" fill="{ink2}" text-anchor="end">all routes = 1.00</text>')
for i, t in enumerate(tokens):
    y0 = top + 14 + i * group
    out.append(f'<text x="{left - 12}" y="{y0 + bar_h + 4}" font-size="13" fill="{ink}" text-anchor="end">{t}</text>')
    bars = [(pump_only[t], c_pump), (with_dlmm[t], c_all)] + ([(with_clmm[t], c_clmm)] if t in with_clmm else [])
    for j, (v, c) in enumerate(bars):
        y = y0 + j * (bar_h + gap)
        w = x(v) - left
        out.append(f'<path d="M{left},{y} h{w - 4:.1f} a4,4 0 0 1 4,4 v{bar_h - 8} a4,4 0 0 1 -4,4 h{-(w - 4):.1f} z" fill="{c}"/>')
        out.append(f'<text x="{x(v) + 6:.1f}" y="{y + 13}" font-size="12" fill="{ink}">{v:.2f}</text>')
ly = H - 8
out.append(f'<rect x="{left}" y="{ly - 10}" width="12" height="12" rx="2" fill="{c_pump}"/><text x="{left + 18}" y="{ly}" font-size="12" fill="{ink2}">pump AMM pool alone</text>')
out.append(f'<rect x="{left + 160}" y="{ly - 10}" width="12" height="12" rx="2" fill="{c_all}"/><text x="{left + 178}" y="{ly}" font-size="12" fill="{ink2}">+ its Meteora DLMM pairs (one P*)</text>')
out.append(f'<rect x="{left + 380}" y="{ly - 10}" width="12" height="12" rx="2" fill="{c_clmm}"/><text x="{left + 398}" y="{ly}" font-size="12" fill="{ink2}">+ its Raydium CLMM pool</text>')
out.append('</svg>')
open(sys.argv[4], "w").write("\n".join(out))
