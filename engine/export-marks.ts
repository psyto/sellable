// Write a case's 5-minute closes as oracle marks for the Percolator replay.
// Usage: node engine/export-marks.ts   -> data/raw/<case>/marks_e6.json ([[unix, price_e6], ...])
//        (SELLABLE_CASE=vine for VINE; see engine/useless-case.ts)

import { writeFileSync } from "node:fs";
import { DIR, MARKS, combined } from "./useless-case.ts";

const [from, to] = MARKS;
const marks = combined.filter((b) => b[0] >= from && b[0] <= to).map((b) => [b[0], Math.round(b[4] * 1e6)]);
writeFileSync(`${DIR}/marks_e6.json`, JSON.stringify(marks));
console.log(`${marks.length} marks -> ${DIR}/marks_e6.json`);
