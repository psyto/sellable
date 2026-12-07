// Just enough Solana for the feed keeper, with Node's own crypto and no packages: base58,
// program-derived addresses, a legacy transaction with one signer, and JSON-RPC.

import { createHash, createPrivateKey, createPublicKey, sign } from "node:crypto";

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

export function b58encode(bytes) {
  let n = 0n;
  for (const b of bytes) n = n * 256n + BigInt(b);
  let s = "";
  while (n > 0n) {
    s = B58[Number(n % 58n)] + s;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    s = "1" + s;
  }
  return s;
}

export function b58decode(s) {
  let n = 0n;
  for (const c of s) {
    const i = B58.indexOf(c);
    if (i < 0) throw new Error(`not base58: ${s}`);
    n = n * 58n + BigInt(i);
  }
  const out = [];
  while (n > 0n) {
    out.unshift(Number(n % 256n));
    n /= 256n;
  }
  for (const c of s) {
    if (c !== "1") break;
    out.unshift(0);
  }
  return Uint8Array.from(out);
}

export const key = (s) => {
  const k = b58decode(s);
  if (k.length !== 32) throw new Error(`not a 32-byte key: ${s}`);
  return k;
};

// Whether 32 bytes decode to a point on ed25519 (RFC 8032, 5.1.3): program addresses must not.
const P = 2n ** 255n - 19n;
const D = (-121665n * inv(121666n)) % P;
function pow(b, e) {
  let r = 1n;
  b %= P;
  while (e > 0n) {
    if (e & 1n) r = (r * b) % P;
    b = (b * b) % P;
    e >>= 1n;
  }
  return r;
}
function inv(x) {
  return pow(((x % P) + P) % P, P - 2n);
}
export function onCurve(bytes) {
  let y = 0n;
  for (let i = 31; i >= 0; i--) y = (y << 8n) | BigInt(i === 31 ? bytes[i] & 0x7f : bytes[i]);
  if (y >= P) return false;
  const u = (y * y - 1n + P) % P;
  const v = (D * y * y + 1n) % P;
  const x2 = (u * inv(v)) % P;
  if (x2 === 0n) return (bytes[31] & 0x80) === 0;
  // x2 must be a square mod P (Euler's criterion)
  return pow(x2, (P - 1n) / 2n) === 1n;
}

export function findProgramAddress(seeds, programId) {
  for (let bump = 255; bump >= 0; bump--) {
    const h = createHash("sha256");
    for (const s of seeds) h.update(s);
    h.update(Uint8Array.of(bump));
    h.update(programId);
    h.update(Buffer.from("ProgramDerivedAddress"));
    const addr = new Uint8Array(h.digest());
    if (!onCurve(addr)) return [addr, bump];
  }
  throw new Error("no program address");
}

/** A keypair from a Solana CLI key file's 64 numbers (seed then public key). */
export function keypair(json) {
  // Never let the secret into an error message: parse failures get a fixed message.
  let arr;
  try {
    arr = JSON.parse(json);
  } catch {
    throw new Error("the key is not a Solana CLI key file (JSON array of 64 bytes)");
  }
  if (!Array.isArray(arr) || arr.length !== 64 || !arr.every((x) => Number.isInteger(x) && x >= 0 && x <= 255)) {
    throw new Error("the key is not a Solana CLI key file (JSON array of 64 bytes)");
  }
  const bytes = Uint8Array.from(arr);
  const der = Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), bytes.subarray(0, 32)]);
  const priv = createPrivateKey({ key: der, format: "der", type: "pkcs8" });
  const pub = new Uint8Array(createPublicKey(priv).export({ format: "der", type: "spki" }).subarray(-32));
  if (Buffer.compare(Buffer.from(pub), Buffer.from(bytes.subarray(32))) !== 0) throw new Error("the key file's public half does not match its seed");
  return { publicKey: pub, sign: (msg) => new Uint8Array(sign(null, msg, priv)) };
}

const compact = (n) => {
  const out = [];
  for (;;) {
    const b = n & 0x7f;
    n >>= 7;
    if (n === 0) return out.push(b), out;
    out.push(b | 0x80);
  }
};

/**
 * One legacy transaction, `payer` the only signer. Each instruction is
 * { programId, keys: [{ pubkey, isSigner, isWritable }], data }.
 */
export function transaction(payer, instructions, blockhash) {
  const bh = b58decode(blockhash);
  if (bh.length !== 32) throw new Error("a blockhash is 32 bytes");
  for (const ix of instructions) {
    if (ix.programId.length !== 32 || ix.keys.some((k) => k.pubkey.length !== 32)) throw new Error("keys are 32 bytes");
  }
  const metas = new Map(); // b58 -> { pubkey, signer, writable }
  const add = (pubkey, signer, writable) => {
    const k = b58encode(pubkey);
    const m = metas.get(k) ?? { pubkey, signer: false, writable: false };
    m.signer ||= signer;
    m.writable ||= writable;
    metas.set(k, m);
  };
  add(payer.publicKey, true, true);
  for (const ix of instructions) {
    for (const k of ix.keys) add(k.pubkey, k.isSigner, k.isWritable);
    add(ix.programId, false, false);
  }
  const all = [...metas.values()];
  const payerKey = b58encode(payer.publicKey);
  const rank = (m) => (m.signer ? (m.writable ? 0 : 1) : m.writable ? 2 : 3);
  all.sort((a, b) => (b58encode(a.pubkey) === payerKey ? -1 : b58encode(b.pubkey) === payerKey ? 1 : rank(a) - rank(b)));
  if (all.some((m) => m.signer && b58encode(m.pubkey) !== payerKey)) throw new Error("only the payer signs");
  const index = new Map(all.map((m, i) => [b58encode(m.pubkey), i]));
  const msg = [
    1, // required signatures
    0, // read-only signed
    all.filter((m) => !m.signer && !m.writable).length,
    ...compact(all.length),
    ...all.flatMap((m) => [...m.pubkey]),
    ...bh,
    ...compact(instructions.length),
    ...instructions.flatMap((ix) => [
      index.get(b58encode(ix.programId)),
      ...compact(ix.keys.length),
      ...ix.keys.map((k) => index.get(b58encode(k.pubkey))),
      ...compact(ix.data.length),
      ...ix.data,
    ]),
  ];
  if (all.length > 255) throw new Error("too many accounts for one transaction");
  const message = Uint8Array.from(msg);
  if (1 + 64 + message.length > 1232) throw new Error(`the transaction is ${1 + 64 + message.length} bytes, over 1232`);
  const sig = payer.sign(message);
  return { bytes: Uint8Array.from([...compact(1), ...sig, ...message]), signature: b58encode(sig) };
}

export function rpc(url) {
  let id = 0;
  return async (method, params) => {
    for (let attempt = 0; ; attempt++) {
      try {
        const res = await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params }), signal: AbortSignal.timeout(30_000) });
        if (res.status === 429 || res.status >= 500) throw new Error(`HTTP ${res.status}`);
        const j = await res.json();
        if (j.error) throw Object.assign(new Error(`${method}: ${j.error.message}`), { rpcError: j.error });
        return j.result;
      } catch (e) {
        if (e.rpcError || attempt >= 4) throw e;
        await new Promise((r) => setTimeout(r, 2000 * (attempt + 1)));
      }
    }
  };
}

/** Sends one transaction and waits for it to be confirmed; throws with the logs if it failed. */
export async function sendAndConfirm(call, payer, instructions) {
  const { value } = await call("getLatestBlockhash", [{ commitment: "confirmed" }]);
  const tx = transaction(payer, instructions, value.blockhash);
  await call("sendTransaction", [Buffer.from(tx.bytes).toString("base64"), { encoding: "base64", preflightCommitment: "confirmed" }]);
  for (let i = 0; i < 40; i++) {
    await new Promise((r) => setTimeout(r, 1500));
    const s = (await call("getSignatureStatuses", [[tx.signature]])).value[0];
    if (s?.err) throw new Error(`${tx.signature} failed: ${JSON.stringify(s.err)}`);
    if (s && (s.confirmationStatus === "confirmed" || s.confirmationStatus === "finalized")) return tx.signature;
  }
  throw new Error(`${tx.signature} not confirmed in 60 s`);
}
