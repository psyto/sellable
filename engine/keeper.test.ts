import { test } from "node:test";
import assert from "node:assert/strict";
import { capForFee } from "./keeper.ts";
import { perpSettings, type Inputs } from "./model.ts";

test("the keeper's cap is the position the listing fee still covers through today's exit", () => {
  // Listed with a fee set for $250K through a $154K exit; the same exit gives back the listing cap.
  const exit = 153_809;
  const listed = 814; // bps, USELESS at its peak
  assert.ok(Math.abs(capForFee(listed, exit, 1e9) - 250_000) < 2_000);
  // A narrower exit covers less; a wider one is held to the listing cap.
  assert.ok(capForFee(listed, 126_078, 250_000) < 210_000);
  assert.equal(capForFee(listed, 400_000, 250_000), 250_000);
  // No exit, no fee beyond the liquidators' part: no position.
  assert.equal(capForFee(listed, 0, 250_000), 0);
  assert.equal(capForFee(25, 100_000, 250_000), 0);
});

test("the cap inverts the model's fee", () => {
  const inputs = { pools: [], bars5m: [], cohort: [], mintAuthority: false, freezeAuthority: false, top10Share: 0, routerExitUsd: 120_000 } as unknown as Inputs;
  const p = perpSettings({ ...inputs, bars5m: [[0, 1, 1, 1, 1, 1], [300, 1, 1, 1, 1, 1]] } as Inputs, 100_000);
  const cap = capForFee(p.liquidationFeeBps, p.exit.width, 1e9);
  assert.ok(Math.abs(cap - 100_000) / 100_000 < 0.01, `cap ${cap}`);
});
