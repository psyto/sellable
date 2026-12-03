// Write the USELESS 5-minute closes as oracle marks for the Percolator replay.
// Usage: node engine/export-marks.ts   -> data/raw/useless/marks_e6.json ([[unix, price_e6], ...])

import { writeFileSync } from "node:fs";
import { DIR, combined } from "./useless-case.ts";

const from = Date.parse("2026-09-04T17:00:00Z") / 1000;
const to = Date.parse("2026-09-07T17:00:00Z") / 1000;
const marks = combined.filter((b) => b[0] >= from && b[0] <= to).map((b) => [b[0], Math.round(b[4] * 1e6)]);
writeFileSync(`${DIR}/marks_e6.json`, JSON.stringify(marks));
console.log(`${marks.length} marks -> ${DIR}/marks_e6.json`);
