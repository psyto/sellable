// Test helper for server.test.mjs: the server's outside calls answered from a fixture file
// (SERVER_FIXTURE): the track record from S3, and devnet's getAccountInfo by address. Anything
// else fails, so a test cannot reach the network by accident.
import { readFileSync } from "node:fs";

const fx = JSON.parse(readFileSync(process.env.SERVER_FIXTURE, "utf8"));
globalThis.fetch = async (url, opts = {}) => {
  const u = String(url);
  if (u.endsWith("/track/latest.json")) return Response.json(fx.track);
  if (u.includes("devnet") && opts.method === "POST") {
    const { method, params } = JSON.parse(opts.body);
    if (method !== "getAccountInfo") throw new Error(`unexpected RPC ${method}`);
    return Response.json({ jsonrpc: "2.0", id: 1, result: { value: fx.accounts[params[0]] ?? null } });
  }
  throw new Error(`no network in tests: ${u}`);
};
