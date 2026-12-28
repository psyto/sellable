//! The borrow limit the lend program gives a token now: the program as deployed, run in LiteSVM
//! over the token's mainnet pool accounts and its entry in Sellable's feed, as read by the caller
//! (app/lend.ts). Nothing here counts the pools or applies a limit: every number is the cutoff of
//! a simulated borrow, found by bisection, with the error the program gives one atom past it.
//!
//! What the tool decides itself, as a market's authority would: which pools to register, and the
//! price to post. Each pool's own price comes from the program's own check of a posted price
//! against the pools (it refuses one more than 10% off, `0x5e3b`): the middle of the band of
//! prices it accepts with that pool alone. The pools kept are the deepest (in the order given)
//! that the program accepts and whose own price is at most 5% above the deepest's: one pool priced
//! above the rest sets the reference for all, and none would count. The price posted is the
//! deepest pool's.
//!
//! in (stdin): { "now": unix, "slot": u64, "lend_so": path, "feed_so": path, "keeper": b58,
//!   "mint": b58, "pyth": b58 | null, "collateral_usd_e6": u64, "pump_fee_bps": u16,
//!   "accounts": { b58: { "owner": b58, "data": base64 } },   the mint, the feed entry if there is
//!                                                             one, Pyth's SOL/USD, every pool's
//!   "pools": [ [b58, ...] ] }   each pool's accounts in the borrow's order, deepest first
//! out (stdout): one JSON object, see the end of `main`.
//!
//! Build: cargo build --release --example borrow_limit (in lend/).

use std::collections::BTreeMap;
use std::io::Read;

use base64::Engine;
use litesvm::LiteSVM;
use sellable_lend::{CLMM, DLMM, ERR_BAD_ACCOUNT, ERR_OFF_POOLS, FEED_PROGRAM, MARKET_SEED, MAX_POOLS, POOLS_SEED, POSITION_SEED, PYTH_RECEIVER};
use serde_json::{json, Value};
use solana_account::Account;
use solana_clock::Clock;
use solana_instruction::{error::InstructionError, AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_program_pack::Pack;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use solana_transaction::{Transaction, TransactionError};
use spl_token_interface::state::{Account as TokenAccount, AccountState, Mint};

const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);
const TOKEN: Pubkey = spl_token_interface::ID;
const TOKEN_2022: Pubkey = solana_pubkey::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const COMPUTE_BUDGET: Pubkey = solana_pubkey::pubkey!("ComputeBudget111111111111111111111111111111");
/// The lend program's address on devnet: the market and position addresses derive from it.
const LEND: Pubkey = solana_pubkey::pubkey!("2pDLPAnEJ8bME2j3hT2KanDyNN75qh2Nw6num1woWk7h");
/// A transaction locks at most this many accounts.
const MAX_ACCOUNTS: usize = 64;
/// A pool priced more than this above the deepest one is not registered (bps).
const ABOVE_DEEPEST_BPS: u128 = 500;
// Feed account layout (feed/src/lib.rs).
const FEED_LEN: usize = 152;
const O_UNIX: usize = 88;
const O_OI_CAP: usize = 96;
const O_EXIT: usize = 104;
const O_LTV: usize = 112;
const O_HAS_TABLE: usize = 122;
const O_TABLE: usize = 128;

fn key(s: &str) -> Pubkey {
    s.parse().unwrap_or_else(|_| fail(&format!("not a key: {s}")))
}

fn fail(msg: &str) -> ! {
    println!("{}", json!({ "error": msg }));
    std::process::exit(1)
}

fn code(e: &TransactionError) -> String {
    match e {
        TransactionError::InstructionError(_, InstructionError::Custom(c)) => format!("{c:#x}"),
        TransactionError::InstructionError(_, x) => format!("{x:?}"),
        x => format!("{x:?}"),
    }
}

fn custom(r: &Result<u64, TransactionError>) -> Option<u32> {
    match r {
        Err(TransactionError::InstructionError(_, InstructionError::Custom(c))) => Some(*c),
        _ => None,
    }
}

fn u64_at(d: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}

fn token_account(mint: &Pubkey, owner: &Pubkey, amount: u64, t22: bool) -> Account {
    let mut data = vec![0u8; TokenAccount::LEN];
    TokenAccount { mint: *mint, owner: *owner, amount, delegate: None.into(), state: AccountState::Initialized, is_native: None.into(), delegated_amount: 0, close_authority: None.into() }.pack_into_slice(&mut data);
    if t22 {
        data.extend_from_slice(&[2, 7, 0, 0, 0]); // the account type and an ImmutableOwner extension
    }
    Account { lamports: 1_000_000_000, data, owner: if t22 { TOKEN_2022 } else { TOKEN }, executable: false, rent_epoch: 0 }
}

struct Position {
    kp: Keypair,
    position: Pubkey,
    coll: Pubkey,
    loan: Pubkey,
}

struct Sim {
    svm: LiteSVM,
    authority: Keypair,
    mint: Pubkey,
    t22: bool,
    decimals: u8,
    market: Pubkey,
    pools_acc: Pubkey,
    feed: Pubkey,
    coll_vault: Pubkey,
    loan_vault: Pubkey,
    pyth: Option<Pubkey>,
}

fn lend_ix(tag: u8, payload: &[u8], metas: Vec<AccountMeta>) -> Instruction {
    let mut data = vec![tag];
    data.extend_from_slice(payload);
    Instruction::new_with_bytes(LEND, &data, metas)
}

impl Sim {
    fn send(&mut self, ixs: &[Instruction], signer: &Keypair) -> Result<u64, TransactionError> {
        self.svm.expire_blockhash();
        let tx = Transaction::new(&[signer], Message::new(ixs, Some(&signer.pubkey())), self.svm.latest_blockhash());
        self.svm.send_transaction(tx).map(|m| m.compute_units_consumed).map_err(|e| e.err)
    }

    fn as_authority(&mut self, ix: Instruction) -> Result<u64, TransactionError> {
        let a = self.authority.insecure_clone();
        self.send(&[ix], &a)
    }

    /// Posts a price, re-arming the jump latch (the tool moves the price at will).
    fn post(&mut self, price_e6: u64) -> Result<u64, TransactionError> {
        let ix = lend_ix(2, &price_e6.to_le_bytes(), vec![AccountMeta::new(self.authority.pubkey(), true), AccountMeta::new(self.market, false)]);
        self.as_authority(ix)
    }

    fn set_pools(&mut self, fee_bps: u16, pools: &[Vec<Pubkey>]) -> Result<u64, TransactionError> {
        let mut p = fee_bps.to_le_bytes().to_vec();
        p.push(pools.len() as u8);
        for k in pools {
            p.extend_from_slice(k[0].as_ref());
        }
        let ix = lend_ix(8, &p, vec![AccountMeta::new(self.authority.pubkey(), true), AccountMeta::new(self.market, false), AccountMeta::new(self.pools_acc, false), AccountMeta::new_readonly(SYSTEM, false)]);
        self.as_authority(ix)
    }

    fn set_feed(&mut self, data: Vec<u8>) {
        self.svm.set_account(self.feed, Account { lamports: 1_000_000_000, data, owner: Pubkey::new_from_array(FEED_PROGRAM), executable: false, rent_epoch: 0 }).unwrap();
    }

    /// A position holding `atoms` of the token.
    fn open(&mut self, atoms: u64) -> Result<Position, TransactionError> {
        let kp = Keypair::new();
        self.svm.airdrop(&kp.pubkey(), 1_000_000_000).unwrap();
        let position = Pubkey::find_program_address(&[POSITION_SEED, self.market.as_ref(), kp.pubkey().as_ref()], &LEND).0;
        let (coll, loan) = (Pubkey::new_unique(), Pubkey::new_unique());
        self.svm.set_account(coll, token_account(&self.mint, &kp.pubkey(), atoms, self.t22)).unwrap();
        self.svm.set_account(loan, token_account(&self.loan_vault_mint(), &kp.pubkey(), 0, false)).unwrap();
        let ix = lend_ix(3, &atoms.to_le_bytes(), vec![
            AccountMeta::new(kp.pubkey(), true),
            AccountMeta::new(self.market, false),
            AccountMeta::new(position, false),
            AccountMeta::new(coll, false),
            AccountMeta::new(self.coll_vault, false),
            AccountMeta::new_readonly(if self.t22 { TOKEN_2022 } else { TOKEN }, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ]);
        self.send(&[ix], &kp)?;
        Ok(Position { kp, position, coll, loan })
    }

    /// Takes all of a position's collateral back (it owes nothing: its borrows were simulated).
    fn close(&mut self, p: &Position) -> Result<u64, TransactionError> {
        let d = self.svm.get_account(&p.position).unwrap().data;
        let atoms = u64_at(&d, 80);
        let ix = lend_ix(6, &atoms.to_le_bytes(), vec![
            AccountMeta::new(p.kp.pubkey(), true),
            AccountMeta::new(self.market, false),
            AccountMeta::new(p.position, false),
            AccountMeta::new_readonly(self.feed, false),
            AccountMeta::new(self.coll_vault, false),
            AccountMeta::new(p.coll, false),
            AccountMeta::new_readonly(if self.t22 { TOKEN_2022 } else { TOKEN }, false),
        ]);
        let kp = p.kp.insecure_clone();
        self.send(&[ix], &kp)
    }

    fn loan_vault_mint(&self) -> Pubkey {
        Pubkey::new_from_array(self.svm.get_account(&self.loan_vault).unwrap().data[..32].try_into().unwrap())
    }

    fn atoms_worth(&self, usd_e6: u64, price_e6: u64) -> u64 {
        (usd_e6 as u128 * 10u128.pow(self.decimals as u32) / price_e6.max(1) as u128).min(u64::MAX as u128 / 8) as u64
    }

    /// A borrow of `atoms`, simulated (nothing is kept), over `pools` (each pool's accounts) or
    /// none. Ok(compute units) or the program's error.
    fn borrow(&mut self, p: &Position, atoms: u64, pools: Option<&[Vec<Pubkey>]>) -> Result<u64, TransactionError> {
        let mut metas = vec![
            AccountMeta::new(p.kp.pubkey(), true),
            AccountMeta::new(self.market, false),
            AccountMeta::new(p.position, false),
            AccountMeta::new_readonly(self.feed, false),
            AccountMeta::new(self.loan_vault, false),
            AccountMeta::new(p.loan, false),
            AccountMeta::new_readonly(TOKEN, false),
        ];
        if let Some(pools) = pools {
            metas.push(AccountMeta::new_readonly(self.pools_acc, false));
            metas.extend(pools.iter().flatten().map(|k| AccountMeta::new_readonly(*k, false)));
            if let Some(k) = self.pyth {
                metas.push(AccountMeta::new_readonly(k, false));
            }
        }
        let mut cu = vec![2u8];
        cu.extend(1_400_000u32.to_le_bytes());
        let ixs = [Instruction { program_id: COMPUTE_BUDGET, accounts: vec![], data: cu }, lend_ix(4, &atoms.to_le_bytes(), metas)];
        self.svm.expire_blockhash();
        let tx = Transaction::new(&[&p.kp], Message::new(&ixs, Some(&p.kp.pubkey())), self.svm.latest_blockhash());
        self.svm.simulate_transaction(tx).map(|m| m.meta.compute_units_consumed).map_err(|e| match e.err {
            TransactionError::InstructionError(1, x) => TransactionError::InstructionError(0, x),
            x => x,
        })
    }

    /// The most a simulated borrow lends, up to `hi`; the error one atom more gets; the borrow's
    /// compute units.
    fn cutoff(&mut self, p: &Position, hi: u64, pools: Option<&[Vec<Pubkey>]>) -> (u64, Option<String>, Option<u64>) {
        if let Ok(cu) = self.borrow(p, hi, pools) {
            return (hi, None, Some(cu));
        }
        let (mut lo, mut hi) = (0u64, hi); // lo passes (or is 0), hi fails
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.borrow(p, mid, pools).is_ok() { lo = mid } else { hi = mid }
        }
        let cu = if lo > 0 { self.borrow(p, lo, pools).ok() } else { None };
        let err = self.borrow(p, lo + 1, pools).err().map(|e| code(&e));
        (lo, err, cu)
    }

    /// Whether a posted price passes the program's check against `pools` (a borrow of one atom
    /// that fails with anything but 0x5e3b).
    fn price_ok(&mut self, p: &Position, price_e6: u64, pools: &[Vec<Pubkey>]) -> bool {
        self.post(price_e6).is_ok() && custom(&self.borrow(p, 1, Some(pools))) != Some(ERR_OFF_POOLS)
    }

    /// The pools' own price as the program reads it (USD e6 per whole token): the middle of the
    /// band of posted prices it accepts, found from `hint` out, then by bisection at each end.
    fn own_price(&mut self, p: &Position, pools: &[Vec<Pubkey>], hint: u64) -> Option<u64> {
        // The band is ±10%, wider than a step of 1.2: stepping out from the hint finds it.
        let mut inside = None;
        let mut up = hint.max(1) as f64;
        let mut down = up;
        for _ in 0..160 {
            if self.price_ok(p, up as u64, pools) {
                inside = Some(up as u64);
                break;
            }
            if down >= 1.0 && self.price_ok(p, down as u64, pools) {
                inside = Some(down as u64);
                break;
            }
            up *= 1.2;
            down /= 1.2;
            if up > 1e15 && down < 1.0 {
                break;
            }
        }
        let inside = inside?;
        let (mut lo, mut hi) = (inside / 2, inside); // lo fails (or is 0), hi passes
        while lo > 0 && self.price_ok(p, lo, pools) {
            hi = lo;
            lo /= 2;
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.price_ok(p, mid, pools) { hi = mid } else { lo = mid }
        }
        let low = hi;
        let (mut lo, mut hi) = (inside, inside.saturating_mul(2)); // lo passes, hi fails
        while self.price_ok(p, hi, pools) {
            lo = hi;
            hi = hi.saturating_mul(2);
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.price_ok(p, mid, pools) { lo = mid } else { hi = mid }
        }
        Some((low + lo) / 2)
    }
}

fn main() {
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).unwrap();
    let inp: Value = serde_json::from_str(&s).unwrap_or_else(|e| fail(&format!("bad input: {e}")));
    let str_of = |k: &str| inp[k].as_str().unwrap_or_else(|| fail(&format!("missing {k}"))).to_string();
    let u64_of = |k: &str| inp[k].as_u64().unwrap_or_else(|| fail(&format!("missing {k}")));
    let b64 = base64::engine::general_purpose::STANDARD;
    let now = u64_of("now");

    let mut svm = LiteSVM::new();
    let lend_so = std::fs::read(str_of("lend_so")).unwrap_or_else(|e| fail(&format!("lend_so: {e}")));
    let feed_so = std::fs::read(str_of("feed_so")).unwrap_or_else(|e| fail(&format!("feed_so: {e}")));
    svm.add_program(LEND, &lend_so).unwrap_or_else(|e| fail(&format!("lend program: {e:?}")));
    svm.add_program(Pubkey::new_from_array(FEED_PROGRAM), &feed_so).unwrap_or_else(|e| fail(&format!("feed program: {e:?}")));
    let mut clock: Clock = svm.get_sysvar();
    clock.unix_timestamp = now as i64;
    clock.slot = u64_of("slot");
    svm.set_sysvar(&clock);

    let mut accounts: BTreeMap<Pubkey, Account> = BTreeMap::new();
    for (k, v) in inp["accounts"].as_object().unwrap_or_else(|| fail("missing accounts")) {
        let data = b64.decode(v["data"].as_str().unwrap_or("")).unwrap_or_else(|_| fail(&format!("bad data for {k}")));
        let owner = key(v["owner"].as_str().unwrap_or_else(|| fail(&format!("no owner for {k}"))));
        accounts.insert(key(k), Account { lamports: 1_000_000_000, data, owner, executable: false, rent_epoch: 0 });
    }
    for (k, a) in &accounts {
        svm.set_account(*k, a.clone()).unwrap();
    }
    let mint = key(&str_of("mint"));
    let keeper = key(&str_of("keeper"));
    let (feed, feed_bump) = Pubkey::find_program_address(&[b"feed", keeper.as_ref(), mint.as_ref()], &Pubkey::new_from_array(FEED_PROGRAM));
    let pyth = inp["pyth"].as_str().map(key);
    if let Some(k) = pyth {
        if accounts.get(&k).map(|a| a.owner) != Some(Pubkey::new_from_array(PYTH_RECEIVER)) {
            fail("the Pyth account is missing");
        }
    }
    let Some(mint_acc) = accounts.get(&mint) else { fail("the mint is missing") };
    let t22 = mint_acc.owner == TOKEN_2022;
    if !t22 && mint_acc.owner != TOKEN {
        fail("the mint is not a token mint");
    }
    let decimals = mint_acc.data.get(44).copied().unwrap_or_else(|| fail("the mint is too short"));
    let collateral_usd_e6 = u64_of("collateral_usd_e6");
    let fee = inp["pump_fee_bps"].as_u64().unwrap_or(100) as u16;

    // The entry as written, and a copy that is fresh and limits nothing (100% LTV, no table, no
    // cap or exit): with it, a borrow is held by the pools alone.
    let entry = accounts.get(&feed).filter(|a| a.owner == Pubkey::new_from_array(FEED_PROGRAM)).map(|a| a.data.clone());
    let neutral = {
        let mut d = entry.clone().filter(|d| d.len() == FEED_LEN).unwrap_or_else(|| {
            let mut d = vec![0u8; FEED_LEN];
            d[..8].copy_from_slice(b"SELLFEED");
            d[8] = 1;
            d[9] = feed_bump;
            d[16..48].copy_from_slice(keeper.as_ref());
            d[48..80].copy_from_slice(mint.as_ref());
            d
        });
        d[10] = 0; // a market
        d[O_UNIX..O_UNIX + 8].copy_from_slice(&(now as i64).to_le_bytes());
        d[O_OI_CAP..O_OI_CAP + 8].copy_from_slice(&(u64::MAX / 4).to_le_bytes());
        d[O_EXIT..O_EXIT + 8].copy_from_slice(&(u64::MAX / 4).to_le_bytes());
        d[O_LTV..O_LTV + 2].copy_from_slice(&10_000u16.to_le_bytes());
        d[O_HAS_TABLE] = 0;
        d
    };

    // A market of this token, as anyone may open; the loan token a 6-decimal test USD.
    let authority = Keypair::new();
    svm.airdrop(&authority.pubkey(), 10_000_000_000).unwrap();
    let loan_mint = Pubkey::new_unique();
    let mut md = vec![0u8; Mint::LEN];
    Mint { mint_authority: None.into(), supply: u64::MAX / 2, decimals: 6, is_initialized: true, freeze_authority: None.into() }.pack_into_slice(&mut md);
    svm.set_account(loan_mint, Account { lamports: 1_000_000_000, data: md, owner: TOKEN, executable: false, rent_epoch: 0 }).unwrap();
    let market = Pubkey::find_program_address(&[MARKET_SEED, authority.pubkey().as_ref(), mint.as_ref()], &LEND).0;
    let pools_acc = Pubkey::find_program_address(&[POOLS_SEED, market.as_ref()], &LEND).0;
    let (coll_vault, loan_vault) = (Pubkey::new_unique(), Pubkey::new_unique());
    svm.set_account(coll_vault, token_account(&mint, &market, 0, t22)).unwrap();
    svm.set_account(loan_vault, token_account(&loan_mint, &market, u64::MAX / 4, false)).unwrap();
    let mut sim = Sim { svm, authority, mint, t22, decimals, market, pools_acc, feed, coll_vault, loan_vault, pyth };

    let base = json!({ "mint": mint.to_string(), "decimals": decimals, "token_2022": t22, "feed_entry": entry.is_some(), "collateral_usd_e6": collateral_usd_e6, "pump_fee_bps": fee });
    let out = |extra: Value| -> ! {
        let mut o = base.clone();
        o.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        println!("{o}");
        std::process::exit(0)
    };

    // init: the program checks the mint (its extensions, its freeze authority) here.
    let mut p = keeper.to_bytes().to_vec();
    p.extend_from_slice(mint.as_ref());
    p.extend_from_slice(&3600u64.to_le_bytes());
    p.extend_from_slice(&2000u16.to_le_bytes());
    let init = lend_ix(0, &p, vec![
        AccountMeta::new(sim.authority.pubkey(), true),
        AccountMeta::new(market, false),
        AccountMeta::new_readonly(mint, false),
        AccountMeta::new_readonly(loan_mint, false),
        AccountMeta::new_readonly(coll_vault, false),
        AccountMeta::new_readonly(loan_vault, false),
        AccountMeta::new_readonly(SYSTEM, false),
    ]);
    if let Err(e) = sim.as_authority(init) {
        out(json!({ "refused": "init", "error": code(&e) }));
    }

    // Probing: the neutral entry, a price of 1 for now, a large position.
    sim.set_feed(neutral.clone());
    sim.post(1).unwrap();
    let big_usd_e6 = 1_000_000_000u64 * 1_000_000; // $1B
    let probe = sim.open(u64::MAX / 16).unwrap_or_else(|e| out(json!({ "refused": "deposit", "error": code(&e) })));

    // The pools, deepest first: each kept if the program accepts it next to those kept, with its
    // own price at most 5% above the deepest's.
    let mut kept: Vec<Vec<Pubkey>> = vec![];
    let mut report = vec![];
    let mut deepest: Option<u64> = None;
    let mut hint = 1u64;
    for pool in inp["pools"].as_array().cloned().unwrap_or_default() {
        let mut accs: Vec<Pubkey> = pool.as_array().unwrap().iter().map(|k| key(k.as_str().unwrap())).collect();
        let addr = accs[0].to_string();
        if kept.len() == MAX_POOLS {
            report.push(json!({ "pool": addr, "kept": false, "why": "six pools already" }));
            continue;
        }
        let head = match accounts.get(&accs[0]).map(|a| a.owner.to_bytes()) {
            Some(o) if o == DLMM => 4,
            Some(o) if o == CLMM => 4,
            _ => 3,
        };
        // The borrow's seven, the pools account, Pyth's, and the lend and compute budget programs.
        let used = 11 + kept.iter().map(Vec::len).sum::<usize>();
        if used + head > MAX_ACCOUNTS {
            report.push(json!({ "pool": addr, "kept": false, "why": "no room left in one transaction" }));
            continue;
        }
        accs.truncate(MAX_ACCOUNTS - used); // fewer bin or tick arrays never count more
        let alone = vec![accs.clone()];
        if let Err(e) = sim.set_pools(fee, &alone) {
            report.push(json!({ "pool": addr, "kept": false, "why": format!("set pools refused it ({})", code(&e)) }));
            continue;
        }
        let r = sim.borrow(&probe, 1, Some(&alone));
        if custom(&r) == Some(ERR_BAD_ACCOUNT) || matches!(r, Err(TransactionError::InstructionError(_, ref x)) if !matches!(x, InstructionError::Custom(_))) {
            report.push(json!({ "pool": addr, "kept": false, "why": format!("the borrow refuses it ({})", code(&r.unwrap_err())) }));
            continue;
        }
        let Some(own) = sim.own_price(&probe, &alone, hint) else {
            report.push(json!({ "pool": addr, "kept": false, "why": "no price the program accepts" }));
            continue;
        };
        hint = own;
        let d = *deepest.get_or_insert(own);
        if own as u128 * 10_000 > d as u128 * (10_000 + ABOVE_DEEPEST_BPS) {
            report.push(json!({ "pool": addr, "kept": false, "own_price_e6": own, "why": "priced more than 5% above the deepest pool" }));
            continue;
        }
        report.push(json!({ "pool": addr, "kept": true, "own_price_e6": own, "accounts": accs.len() }));
        kept.push(accs);
    }
    let Some(price) = deepest.filter(|_| !kept.is_empty()) else {
        out(json!({ "refused": "pools", "pools": report }))
    };
    sim.set_pools(fee, &kept).unwrap();
    sim.post(price).unwrap();

    // What the pools take now, the feed out of the way.
    let (live, live_err, _) = sim.cutoff(&probe, big_usd_e6, Some(&kept));
    // Its collateral would count against the entry's cap.
    sim.close(&probe).unwrap_or_else(|e| fail(&format!("withdraw: {}", code(&e))));

    // The limit: the entry as written, the price posted, a new position holding the collateral.
    let atoms = sim.atoms_worth(collateral_usd_e6, price);
    let feed_out = entry.as_ref().map(|d| {
        let table: Option<[u16; 10]> = (d.len() >= O_TABLE + 20 && d[O_HAS_TABLE] == 1).then(|| std::array::from_fn(|i| u16::from_le_bytes([d[O_TABLE + 2 * i], d[O_TABLE + 2 * i + 1]])));
        let ltv = u16::from_le_bytes([d[O_LTV], d[O_LTV + 1]]);
        let exit = u64_at(d, O_EXIT);
        let share = if exit > 0 { (live as u128 * 10_000 / exit as u128).min(u64::MAX as u128) as u64 } else { 0 };
        json!({
            "verdict": d[10], "updated_unix": u64_at(d, O_UNIX) as i64, "max_ltv_bps": ltv, "oi_cap_usd_e6": u64_at(d, O_OI_CAP),
            "exit_usd_e6": exit, "ltv_by_exit_bps": table, "live_share_bps": share,
            "ltv_at_share_bps": table.map(|t| ltv.min(sellable_feed::ltv_at_share(ltv, &t, share))),
        })
    });
    let (limit, limit_err, cu) = match entry {
        None => (0, Some(format!("{:#x}", sellable_lend::ERR_NO_FEED)), None),
        Some(d) => {
            sim.set_feed(d);
            match sim.open(atoms) {
                Err(e) => (0, Some(code(&e)), None),
                Ok(pos) => sim.cutoff(&pos, collateral_usd_e6, Some(&kept)),
            }
        }
    };

    out(json!({
        "price_e6": price,
        "collateral_atoms": atoms.to_string(),
        "limit_e6": limit,
        "limit_error": limit_err,
        "compute_units": cu,
        "live_exit_e6": live,
        "live_exit_error": live_err,
        "feed": feed_out,
        "pools": report,
    }))
}
