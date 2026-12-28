// The borrow limit tool (examples/borrow_limit.rs, behind /lend) on CLAUDIA's five pools as read
// at one slot (tests/fixtures/claudia_all, as tests/svm.rs loads them): the count it reports is
// the program's, the integer reference of tests/fixtures/ref_fixture.py at the price it posts.
//
// Run from lend/ after `cargo build-sbf` (feed and lend) and
// `cargo build --release --example borrow_limit`: node --test tests/borrow_limit.test.mjs

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";

const here = (p) => new URL(p, import.meta.url).pathname;
const BIN = here("../target/release/examples/borrow_limit");
const PUMP = "pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA";
const DLMM = "LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo";
const CLMM = "CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK";
const TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const T22 = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
const PYTH = "7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE";
const PYTH_RECEIVER = "rec5EKMGg6MxZYaMdyBfgwp4d5rB9T1VQH5pJv5LtFJ";
const MINT = "2j5SaS7xy776qCBpyPQbZjyQSAtKiFgrwjfErthnW2ZM";
const T0 = 1_800_000_000; // the clock tests/svm.rs counts the snapshot at
// tests/svm.rs: the five pools take 4,362,963.147763 tokens at T0 with a 1% pump AMM fee.
const TOKENS = 4_362_963_147_763n;

const pump = ["Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr", "BrJJqWdyXtHHocPZuVwRdNSwJraNEc3VmGjguTpSGy5A", "9z96dHZQS2UYNxfdFTfcgL9C5K33JSPB7F8VYAgqeiTN"];
const pairs = [
  ["4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116", "9pftc4BgA3sGp7B6RMZX8PXqhbG7b7fFEwoV4zUCY52s", "F9GhaHpcCTTXVBWrkAB14AA4DxtU6MturL4sZCbdM2Xk", "3dnpvXcNXNzeixvZz8HBywApo7zYgkMb24BAEXw9kFwp", "3tJQ4oGY8ngtsvKydUgZQSbKobfTt2NsezmNFTttTWeR", "24NdCaZiXHkvU3oQqX19m4Sr4PhDTwqy4phUGtYw6wg6", "79GFoRtjL4WHif3vPdr7hfBZVyQUpv8LTGvVXpE8ceyH", "2RfKkQvVH5f55E8yDs1PbJwvq1QCJyQFfjmR7j3J3W5L", "As3xGnVQGi8qgjpFxTeCHeB8JmwWrTCKHrzpZ1iDSYsv"],
  ["GvR6ZGhxFrh2MDdzX2wLtEhCwaFKZPCRE1e2Hn4gFhtr", "2pr34g1xTeQhfkd7955kMjYGMNFqaZ5mqw66jW2kTnxu", "AiiTyzbNSSSHzLidtzUcFCu549KuLAS2rNfHAnmxWbnH", "FadRFePGxuRebfTQRhWAZyz5NgwV8ERotBzpfzGgyY6a", "35HnCytHyijHU69PtPxXpHyFTfPM6pwSCMoHqw9362B6", "DtVrwAs65ZCQw8aF2vXVjx3T65EaKLrt8XTMZzojz1mB", "6QnHGWcZBsVoohqMBPKpKigh7GVMHhj2Autv2uYYH8cC", "2yRFvUQgG1N7XrR9KZxoYYQR1dKuJD15X4XWWhSY5gaS", "8gSazocaznx5tyhV5RFESkmbCZxccda3c1ioC3LbRFeY"],
  ["7zEvbdNAVVCok2o37XGzo49Ub2rZfyaGy1xYV9F5rt47", "DmaVxcufsWGjNHCWecqsk2uLd1UYakSTMEzXeLbRm7nG", "ACPcWbscdosn48o5dXUHX7vSrPFXZh4W8SbFSyoq4YGm", "Ar1TpwFeLTuTnAZWcHD7bydqNbSj8NC3gk8WwKQTopGE", "29FNsL9ZnwY7faPAYXdWhyi6X8xkrGzpS166jCkdE6P7"],
];
// The CLMM pool, its config, its vaults, and the tick array the sale needs.
const clmm = ["Cn3A8CjrTqbAZ9drYkE2KBkCdnorSNdCg4rrmjtWqF4j", "A1BBtTYJd4i3xU8D6Tc2FzU6ZN4oXZWXKZnCxwbHXr8x", "HE9GY7zLypxXCPPdqe9ULtKnUQG4oVQTXsHciDNNZEt4", "37SARvNg7EJpjVW442ajW1eYVZP4MfWYWiDmCc7JD1P5", "Bpii3A1prg5AcWxBMkpS213RHuHCG1ktgEbRtoEoV2KM"];

function input() {
  const accounts = {};
  const put = (k, owner, data) => (accounts[k] = { owner, data: data.toString("base64") });
  const snap = (k, owner) => put(k, owner, readFileSync(here(`fixtures/claudia_all/${k}.bin`)));
  snap(pump[0], PUMP);
  snap(pump[1], T22);
  snap(pump[2], TOKEN);
  for (const [p, rx, ry, ...arrays] of pairs) {
    snap(p, DLMM);
    snap(rx, T22);
    snap(ry, TOKEN);
    for (const a of arrays) snap(a, DLMM);
  }
  [CLMM, CLMM, TOKEN, T22, CLMM].forEach((owner, i) => snap(clmm[i], owner));
  put(MINT, T22, readFileSync(here("fixtures/claudia_mint.bin")));
  // Pyth's SOL/USD at $69.26, where the pump AMM pool is worth $0.009579, published at T0.
  const pyth = readFileSync(here("fixtures/pyth_sol_usd.bin"));
  pyth.writeBigInt64LE(6_926_000_000n, 73);
  pyth.writeInt32LE(-8, 89);
  pyth.writeBigInt64LE(BigInt(T0), 93);
  put(PYTH, PYTH_RECEIVER, pyth);
  return {
    now: T0,
    slot: 486153849,
    lend_so: here("../target/deploy/sellable_lend.so"),
    feed_so: here("../../feed/target/deploy/sellable_feed.so"),
    keeper: "BJkRiJD3B6sZ5P3rLNNNLVDJ75wCNXuDpTUc67qs1TVF",
    mint: MINT,
    pyth: PYTH,
    collateral_usd_e6: 20_000_000_000,
    pump_fee_bps: 100,
    accounts,
    pools: [pump, ...pairs, clmm],
  };
}

const run = (inp) => {
  const r = spawnSync(BIN, { input: JSON.stringify(inp), encoding: "utf8" });
  assert.equal(r.status, 0, r.stdout + r.stderr);
  return JSON.parse(r.stdout);
};

test("the five pools count to the reference at the price posted, and no entry lends nothing", () => {
  const o = run(input());
  assert.deepEqual(o.pools.map((p) => p.kept), [true, true, true, true, true]);
  // The pump AMM pool's own price, read from the program's posted-price check: y/x at SOL $69.26
  // in this snapshot is $0.009594 (the $0.009579 of tests/svm.rs is the earlier one-pool read).
  assert.equal(o.price_e6, 9_594);
  assert.equal(BigInt(o.live_exit_e6), (TOKENS * BigInt(o.price_e6)) / 1_000_000n);
  assert.equal(o.live_exit_error, "0x5e3a");
  assert.equal(o.limit_e6, 0);
  assert.equal(o.limit_error, "0x5e31");
});

test("a pool priced more than 5% above the deepest is left out", () => {
  // The CLMM pool first: its small sale is 4.8% under the pump AMM pool's, so the pump AMM pool is
  // then 5% above the deepest and is not registered.
  const inp = input();
  inp.pools = [clmm, pump, ...pairs];
  const o = run(inp);
  const byPool = Object.fromEntries(o.pools.map((p) => [p.pool, p]));
  assert.equal(byPool[clmm[0]].kept, true);
  assert.equal(byPool[pump[0]].kept, false);
  assert.match(byPool[pump[0]].why, /5% above/);
});
