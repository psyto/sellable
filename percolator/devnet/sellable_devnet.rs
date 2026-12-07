//! Sellable on devnet: open a Percolator market with Sellable's settings and trade on it.
//!
//! Env:
//! - SELLABLE_PROGRAM: Percolator program id on devnet
//! - SELLABLE_KEY: payer and market admin keypair file
//! - SELLABLE_STATE: directory for the market's keypairs and a JSON record (created)
//! - SELLABLE_MARKET: "mm_bps,im_bps,liq_fee_bps,max_move_bps_per_slot,max_accrual_dt_slots"
//! - SELLABLE_PRICE_E6: initial oracle price (e6)
//! - SELLABLE_RPC (default https://api.devnet.solana.com)
//! - SELLABLE_MATCHER (optional): Sellable's matcher program id (percolator/matcher); with it,
//!   SELLABLE_OI_CAP_USD (default 250000) is the cap the maker is held to
//! - SELLABLE_FEED_KEEPER and SELLABLE_FEED_MINT (optional, with a matcher built with tag 9): the
//!   cap comes from Sellable's feed instead (feed/: the keeper's hourly entry for that mint); the
//!   maker has no cap of its own, entries last SELLABLE_FEED_MAX_AGE slots (default 27000, about 3
//!   hours), and every trade through the matcher passes the entry
//!
//! Steps: mint and token accounts, market and two portfolios (a trader and a maker), InitMarket,
//! ConfigureAuthMark, deposits, insurance, then two trades: a long at 20x (expected refused) and a
//! long at the market's own maximum leverage (expected accepted). With SELLABLE_MATCHER, the maker
//! is then bound to Sellable's matcher with the open-interest cap, and the trader takes longs through
//! it (TradeCpi): up to the cap they fill, past it the matcher refuses them. Prints every signature.

use percolator_prog::{ix::Instruction as ProgInstruction, state};
use solana_client::rpc_client::RpcClient;
use solana_sdk::{
    commitment_config::CommitmentConfig,
    compute_budget::ComputeBudgetInstruction,
    instruction::{AccountMeta, Instruction},
    program_pack::Pack,
    pubkey::Pubkey,
    signature::{read_keypair_file, write_keypair_file, Keypair, Signer},
    system_instruction, system_program,
    transaction::Transaction,
};

const AUTH_EPOCH: u64 = 0; // a new market starts at authority epoch 0
const POS_SCALE: u128 = 1_000_000;
const ATOMS_PER_USD: u128 = 1_000; // 1 atom = $0.001, as in the LiteSVM replay
const NOTIONAL_ATOMS: u128 = 10_000 * ATOMS_PER_USD; // a $10K long

fn ata_program() -> Pubkey {
    solana_sdk::pubkey!("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL")
}

fn ata(owner: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[owner.as_ref(), spl_token::ID.as_ref(), mint.as_ref()], &ata_program()).0
}

fn create_ata_ix(payer: &Pubkey, owner: &Pubkey, mint: &Pubkey) -> Instruction {
    Instruction {
        program_id: ata_program(),
        accounts: vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(ata(owner, mint), false),
            AccountMeta::new_readonly(*owner, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new_readonly(system_program::ID, false),
            AccountMeta::new_readonly(spl_token::ID, false),
        ],
        data: vec![1], // CreateIdempotent
    }
}

fn load_or_new(dir: &str, name: &str) -> Keypair {
    let path = format!("{dir}/{name}.json");
    if let Ok(k) = read_keypair_file(&path) {
        return k;
    }
    let k = Keypair::new();
    write_keypair_file(&k, &path).expect("write keypair");
    k
}

struct Ctx {
    rpc: RpcClient,
    payer: Keypair,
    program: Pubkey,
    log: Vec<serde_json::Value>,
}

impl Ctx {
    fn send(&mut self, label: &str, ixs: Vec<Instruction>, signers: &[&Keypair]) -> Result<String, String> {
        let mut all = vec![ComputeBudgetInstruction::set_compute_unit_limit(1_400_000)];
        all.extend(ixs);
        let mut s: Vec<&Keypair> = vec![&self.payer];
        s.extend(signers.iter().filter(|k| k.pubkey() != self.payer.pubkey()));
        let bh = self.rpc.get_latest_blockhash().map_err(|e| e.to_string())?;
        let tx = Transaction::new_signed_with_payer(&all, Some(&self.payer.pubkey()), &s, bh);
        match self.rpc.send_and_confirm_transaction(&tx) {
            Ok(sig) => {
                println!("ok   {label:<28} https://explorer.solana.com/tx/{sig}?cluster=devnet");
                self.log.push(serde_json::json!({"step": label, "ok": true, "sig": sig.to_string()}));
                Ok(sig.to_string())
            }
            Err(e) => {
                if let Ok(sim) = self.rpc.simulate_transaction(&tx) {
                    for l in sim.value.logs.unwrap_or_default() {
                        println!("     | {l}");
                    }
                }
                let msg = e.to_string();
                let short: String = msg.chars().take(300).collect();
                println!("FAIL {label:<28} {short}");
                self.log.push(serde_json::json!({"step": label, "ok": false, "error": short}));
                Err(msg)
            }
        }
    }

    fn prog(&self, ix: ProgInstruction, accounts: Vec<AccountMeta>) -> Instruction {
        Instruction { program_id: self.program, accounts, data: ix.encode() }
    }

    fn data(&self, key: &Pubkey) -> Vec<u8> {
        self.rpc.get_account_data(key).expect("read account")
    }

    fn create_program_account(&self, kp: &Keypair, len: usize) -> Instruction {
        let lamports = self.rpc.get_minimum_balance_for_rent_exemption(len).unwrap();
        system_instruction::create_account(&self.payer.pubkey(), &kp.pubkey(), lamports, len as u64, &self.program)
    }

    fn slot(&self) -> u64 {
        self.rpc.get_slot().unwrap()
    }
}

fn main() {
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} not set"));
    let program: Pubkey = env("SELLABLE_PROGRAM").parse().unwrap();
    let dir = env("SELLABLE_STATE");
    std::fs::create_dir_all(&dir).unwrap();
    let f: Vec<u64> = env("SELLABLE_MARKET").split(',').map(|s| s.parse().unwrap()).collect();
    let (mm, im, fee, cap, dt) = (f[0], f[1], f[2], f[3], f[4]);
    let price: u64 = env("SELLABLE_PRICE_E6").parse().unwrap();
    let url = std::env::var("SELLABLE_RPC").unwrap_or("https://api.devnet.solana.com".into());
    let payer = read_keypair_file(env("SELLABLE_KEY")).expect("payer key");
    let mut c = Ctx { rpc: RpcClient::new_with_commitment(url, CommitmentConfig::confirmed()), payer, program, log: vec![] };
    let admin = c.payer.pubkey();

    let mint = load_or_new(&dir, "mint");
    let market = load_or_new(&dir, "market");
    let trader = load_or_new(&dir, "trader");
    let maker = load_or_new(&dir, "maker");
    let trader_pf = load_or_new(&dir, "trader_portfolio");
    let maker_pf = load_or_new(&dir, "maker_portfolio");
    let vault_auth = Pubkey::find_program_address(&[b"vault", market.pubkey().as_ref()], &program).0;
    let vault = ata(&vault_auth, &mint.pubkey());
    println!("market {}  mint {}  vault {}", market.pubkey(), mint.pubkey(), vault);

    // Tokens: 3 decimals so one base unit is one atom ($0.001).
    let mint_len = spl_token::state::Mint::LEN;
    let mint_rent = c.rpc.get_minimum_balance_for_rent_exemption(mint_len).unwrap();
    let supply_each: u64 = 1_000_000_000; // $1M per holder
    let mut ixs = vec![
        system_instruction::create_account(&admin, &mint.pubkey(), mint_rent, mint_len as u64, &spl_token::ID),
        spl_token::instruction::initialize_mint2(&spl_token::ID, &mint.pubkey(), &admin, None, 3).unwrap(),
    ];
    for owner in [admin, trader.pubkey(), maker.pubkey(), vault_auth] {
        ixs.push(create_ata_ix(&admin, &owner, &mint.pubkey()));
    }
    for owner in [admin, trader.pubkey(), maker.pubkey()] {
        ixs.push(spl_token::instruction::mint_to(&spl_token::ID, &mint.pubkey(), &ata(&owner, &mint.pubkey()), &admin, &[], supply_each).unwrap());
    }
    // the trader and the maker pay their own fees
    ixs.push(system_instruction::transfer(&admin, &trader.pubkey(), 50_000_000));
    ixs.push(system_instruction::transfer(&admin, &maker.pubkey(), 50_000_000));
    let mint_kp = mint.insecure_clone();
    c.send("mint and token accounts", ixs, &[&mint_kp]).expect("tokens");

    let market_len = state::market_account_len_for_capacity(1).unwrap();
    let pf_len = state::portfolio_account_len_for_market_slots(1).unwrap();
    let ixs = vec![
        c.create_program_account(&market, market_len),
        c.create_program_account(&trader_pf, pf_len),
        c.create_program_account(&maker_pf, pf_len),
        c.prog(
            ProgInstruction::InitMarket {
                max_portfolio_assets: 1,
                h_min: 0,
                h_max: 10,
                initial_price: price,
                min_nonzero_mm_req: 10,
                min_nonzero_im_req: 20,
                maintenance_margin_bps: mm,
                initial_margin_bps: im,
                max_trading_fee_bps: 10_000,
                trade_fee_base_bps: 0,
                liquidation_fee_bps: fee,
                liquidation_fee_cap: 1_000_000_000_000,
                min_liquidation_abs: 0,
                max_price_move_bps_per_slot: cap,
                max_accrual_dt_slots: dt,
                max_abs_funding_e9_per_slot: 0,
                min_funding_lifetime_slots: dt.max(4),
                max_account_b_settlement_chunks: 1,
                max_bankrupt_close_chunks: 1,
                max_bankrupt_close_lifetime_slots: 100,
                maintenance_fee_per_slot: 0,
            },
            vec![
                AccountMeta::new(admin, true),
                AccountMeta::new(market.pubkey(), false),
                AccountMeta::new_readonly(mint.pubkey(), false),
            ],
        ),
    ];
    let (m_kp, t_kp, k_kp) = (market.insecure_clone(), trader_pf.insecure_clone(), maker_pf.insecure_clone());
    // The oracle is configured in the same transaction: the market goes stale after
    // max_accrual_dt_slots without an update.
    let mut ixs = ixs;
    ixs.push(c.prog(
        ProgInstruction::ConfigureAuthMark {
            asset_index: 0,
            market_id: 1,
            now_slot: c.slot(),
            initial_mark_e6: price,
            observation_sequence: 1,
            authority_epoch: AUTH_EPOCH,
        },
        vec![AccountMeta::new(admin, true), AccountMeta::new(market.pubkey(), false)],
    ));
    c.send("InitMarket + ConfigureAuthMark", ixs, &[&m_kp, &t_kp, &k_kp]).expect("init market");
    let market_id = state::read_market(&c.data(&market.pubkey())).unwrap().1.assets[0].market_id;

    for (owner, pf, label) in [(&trader, &trader_pf, "trader"), (&maker, &maker_pf, "maker")] {
        let ix = c.prog(
            ProgInstruction::InitPortfolio,
            vec![
                AccountMeta::new(owner.pubkey(), true),
                AccountMeta::new(market.pubkey(), false),
                AccountMeta::new(pf.pubkey(), false),
            ],
        );
        c.send(&format!("InitPortfolio {label}"), vec![ix], &[owner]).expect("portfolio");
    }

    // The trader deposits exactly the initial margin of a $10K long at the market's max leverage.
    let trader_margin = NOTIONAL_ATOMS * im as u128 / 10_000 + NOTIONAL_ATOMS / 100;
    let maker_margin: u128 = 500_000_000;
    for (owner, pf, amount, label) in [(&trader, &trader_pf, trader_margin, "trader"), (&maker, &maker_pf, maker_margin, "maker")] {
        let d = c.data(&pf.pubkey());
        let ix = c.prog(
            ProgInstruction::Deposit {
                portfolio_id: state::read_portfolio_id(&d).unwrap(),
                expected_sequence: state::read_portfolio_matcher_sequence(&d).unwrap(),
                amount,
            },
            vec![
                AccountMeta::new(owner.pubkey(), true),
                AccountMeta::new(market.pubkey(), false),
                AccountMeta::new(pf.pubkey(), false),
                AccountMeta::new(ata(&owner.pubkey(), &mint.pubkey()), false),
                AccountMeta::new(vault, false),
                AccountMeta::new_readonly(spl_token::ID, false),
            ],
        );
        c.send(&format!("Deposit {label} ${}", amount / ATOMS_PER_USD), vec![ix], &[owner]).expect("deposit");
    }

    let seq = state::read_asset_control_sequences(&c.data(&market.pubkey()), 0).unwrap();
    let ix = c.prog(
        ProgInstruction::TopUpInsurance { market_id, intent_id: seq.insurance_top_up + 1, authority_epoch: AUTH_EPOCH, amount: 100_000_000 },
        vec![
            AccountMeta::new(admin, true),
            AccountMeta::new(market.pubkey(), false),
            AccountMeta::new(ata(&admin, &mint.pubkey()), false),
            AccountMeta::new(vault, false),
            AccountMeta::new_readonly(spl_token::ID, false),
        ],
    );
    let _ = c.send("TopUpInsurance $100K", vec![ix], &[]);

    // Trades: $10K × (IM / 5%) is what a 20x long would ask of this deposit; then the allowed size.
    let trade = |c: &mut Ctx, label: &str, notional_atoms: u128| {
        let (td, kd) = (c.data(&trader_pf.pubkey()), c.data(&maker_pf.pubkey()));
        let size_q = (notional_atoms * POS_SCALE / price as u128) as i128;
        let ix = c.prog(
            ProgInstruction::TradeNoCpi {
                account_a_portfolio_id: state::read_portfolio_id(&td).unwrap(),
                account_a_position_epoch: state::read_portfolio_position_epoch(&td).unwrap(),
                account_b_portfolio_id: state::read_portfolio_id(&kd).unwrap(),
                account_b_position_epoch: state::read_portfolio_position_epoch(&kd).unwrap(),
                asset_index: 0,
                market_id,
                size_q,
                exec_price: price,
                fee_bps: 0,
                backing_fee_cap_bps: 0,
            },
            vec![
                AccountMeta::new(trader.pubkey(), true),
                AccountMeta::new(maker.pubkey(), true),
                AccountMeta::new(market.pubkey(), false),
                AccountMeta::new(trader_pf.pubkey(), false),
                AccountMeta::new(maker_pf.pubkey(), false),
            ],
        );
        c.send(label, vec![ix], &[&trader, &maker])
    };
    let at_20x = trader_margin * 20;
    let _ = trade(&mut c, &format!("long ${} (20x)", at_20x / ATOMS_PER_USD), at_20x);
    let opened_ok = trade(&mut c, &format!("long ${} ({:.1}x)", NOTIONAL_ATOMS / ATOMS_PER_USD, 10_000.0 / im as f64), NOTIONAL_ATOMS).is_ok();

    let mut matcher_record = serde_json::Value::Null;
    if let Ok(matcher) = std::env::var("SELLABLE_MATCHER") {
        let matcher: Pubkey = matcher.parse().unwrap();
        let mut cap_usd: u128 = std::env::var("SELLABLE_OI_CAP_USD").ok().and_then(|s| s.parse().ok()).unwrap_or(250_000);
        // With a feed, the cap is the keeper's entry for the token: read it to say what to expect.
        let feed_program: Pubkey = "8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox".parse().unwrap();
        let feed: Option<(Pubkey, Pubkey, Pubkey)> = match (std::env::var("SELLABLE_FEED_KEEPER"), std::env::var("SELLABLE_FEED_MINT")) {
            (Ok(k), Ok(m)) => {
                let (k, m): (Pubkey, Pubkey) = (k.parse().unwrap(), m.parse().unwrap());
                let at = Pubkey::find_program_address(&[b"feed", k.as_ref(), m.as_ref()], &feed_program).0;
                let d = c.data(&at);
                assert!(d.len() >= 128 && &d[..8] == b"SELLFEED" && d[10] == 0, "no market entry in the feed for that mint");
                cap_usd = u64::from_le_bytes(d[96..104].try_into().unwrap()) as u128 / 1_000_000;
                println!("     | feed entry {at}: market, open-interest cap ${cap_usd}");
                Some((k, m, at))
            }
            _ => None,
        };
        let tail: Vec<Pubkey> = feed.map(|f| vec![f.2]).unwrap_or_default();
        let ctx = load_or_new(&dir, "matcher_context");
        let delegate = Pubkey::find_program_address(
            &[b"matcher", market.pubkey().as_ref(), maker_pf.pubkey().as_ref(), maker.pubkey().as_ref(), matcher.as_ref(), ctx.pubkey().as_ref()],
            &program,
        )
        .0;
        let ctx_len = 320usize;
        let rent = c.rpc.get_minimum_balance_for_rent_exemption(ctx_len).unwrap();
        // The maker's position so far (the $10K long above, through TradeNoCpi, if it went
        // through), as the sum of the sizes the trader took: the matcher starts from it.
        let opened = if opened_ok { (NOTIONAL_ATOMS * POS_SCALE / price as u128) as i128 } else { 0 };
        let owner_ix = |tag: u8, payload: &[u8]| {
            let mut data = vec![tag];
            data.extend_from_slice(payload);
            Instruction { program_id: matcher, accounts: vec![AccountMeta::new_readonly(maker.pubkey(), true), AccountMeta::new(ctx.pubkey(), false)], data }
        };
        let kd = c.data(&maker_pf.pubkey());
        let frontier = state::read_market(&c.data(&market.pubkey())).unwrap().1.next_market_id;
        let ixs = vec![
            system_instruction::create_account(&admin, &ctx.pubkey(), rent, ctx_len as u64, &matcher),
            Instruction {
                program_id: matcher,
                accounts: vec![
                    AccountMeta::new_readonly(maker.pubkey(), true),
                    AccountMeta::new_readonly(delegate, false),
                    AccountMeta::new(ctx.pubkey(), false),
                    AccountMeta::new_readonly(program, false),
                    AccountMeta::new_readonly(market.pubkey(), false),
                    AccountMeta::new_readonly(maker_pf.pubkey(), false),
                ],
                data: vec![2],
            },
            owner_ix(7, &(if feed.is_some() { u64::MAX } else { (cap_usd * ATOMS_PER_USD) as u64 }).to_le_bytes()),
            owner_ix(6, &opened.to_le_bytes()),
            c.prog(
                ProgInstruction::SetMatcherConfig {
                    portfolio_id: state::read_portfolio_id(&kd).unwrap(),
                    expected_sequence: state::read_portfolio_matcher_sequence(&kd).unwrap(),
                    position_epoch: state::read_portfolio_position_epoch(&kd).unwrap(),
                    asset_generation_frontier: frontier,
                    enabled: 1,
                    trade_fee_cap_bps: 10_000,
                    expiry_slot: u64::MAX,
                },
                vec![
                    AccountMeta::new(maker.pubkey(), true),
                    AccountMeta::new_readonly(market.pubkey(), false),
                    AccountMeta::new(maker_pf.pubkey(), false),
                    AccountMeta::new_readonly(matcher, false),
                    AccountMeta::new_readonly(ctx.pubkey(), false),
                    AccountMeta::new_readonly(delegate, false),
                ],
            ),
        ];
        let mut ixs = ixs;
        if let Some((k, m, _)) = feed {
            let max_age: u64 = std::env::var("SELLABLE_FEED_MAX_AGE").ok().and_then(|s| s.parse().ok()).unwrap_or(27_000);
            ixs.insert(4, owner_ix(8, &max_age.to_le_bytes()));
            ixs.insert(5, owner_ix(9, &[k.as_ref(), m.as_ref(), &(ATOMS_PER_USD as u64).to_le_bytes()].concat()));
        }
        let ctx_kp = ctx.insecure_clone();
        let how = if feed.is_some() { format!("the feed's cap ${}K", cap_usd / 1000) } else { format!("cap ${}K", cap_usd / 1000) };
        let bound = c.send(&format!("maker bound to Sellable's matcher, {how}"), ixs, &[&maker, &ctx_kp]).is_ok();

        if bound {
            // More collateral for the trader, so that only the cap can stop the next longs.
            let extra: u128 = 200_000 * ATOMS_PER_USD;
            let d = c.data(&trader_pf.pubkey());
            let ix = c.prog(
                ProgInstruction::Deposit {
                    portfolio_id: state::read_portfolio_id(&d).unwrap(),
                    expected_sequence: state::read_portfolio_matcher_sequence(&d).unwrap(),
                    amount: extra,
                },
                vec![
                    AccountMeta::new(trader.pubkey(), true),
                    AccountMeta::new(market.pubkey(), false),
                    AccountMeta::new(trader_pf.pubkey(), false),
                    AccountMeta::new(ata(&trader.pubkey(), &mint.pubkey()), false),
                    AccountMeta::new(vault, false),
                    AccountMeta::new_readonly(spl_token::ID, false),
                ],
            );
            let _ = c.send(&format!("Deposit trader ${}", extra / ATOMS_PER_USD), vec![ix], &[&trader]);

            let trade_cpi_with = |c: &mut Ctx, label: &str, notional_atoms: i128, tail: &[Pubkey]| {
                let (td, kd) = (c.data(&trader_pf.pubkey()), c.data(&maker_pf.pubkey()));
                let ix = c.prog(
                    ProgInstruction::TradeCpi {
                        account_a_portfolio_id: state::read_portfolio_id(&td).unwrap(),
                        account_a_position_epoch: state::read_portfolio_position_epoch(&td).unwrap(),
                        account_b_portfolio_id: state::read_portfolio_id(&kd).unwrap(),
                        account_b_position_epoch: state::read_portfolio_position_epoch(&kd).unwrap(),
                        account_b_matcher_sequence: state::read_portfolio_matcher_sequence(&kd).unwrap(),
                        asset_index: 0,
                        market_id,
                        size_q: notional_atoms * POS_SCALE as i128 / price as i128,
                        fee_bps: 0,
                        limit_price: 0,
                        backing_fee_cap_bps: 0,
                    },
                    vec![
                        AccountMeta::new(trader.pubkey(), true),
                        AccountMeta::new(market.pubkey(), false),
                        AccountMeta::new(trader_pf.pubkey(), false),
                        AccountMeta::new(maker_pf.pubkey(), false),
                        AccountMeta::new_readonly(matcher, false),
                        AccountMeta::new(ctx.pubkey(), false),
                        AccountMeta::new_readonly(delegate, false),
                    ],
                );
                let mut ix = ix;
                ix.accounts.extend(tail.iter().map(|k| AccountMeta::new_readonly(*k, false)));
                c.send(label, vec![ix], &[&trader])
            };
            let trade_cpi = |c: &mut Ctx, label: &str, notional_atoms: i128| trade_cpi_with(c, label, notional_atoms, &tail);
            let held = if opened_ok { NOTIONAL_ATOMS / ATOMS_PER_USD } else { 0 };
            let first = cap_usd * 4 / 5 - held; // up to 80% of the cap
            let _ = trade_cpi(&mut c, &format!("long ${first} via matcher (total ${})", held + first), (first * ATOMS_PER_USD) as i128);
            let over = cap_usd * 2 / 5; // would end at 120% of the cap
            let _ = trade_cpi(&mut c, &format!("long ${over} via matcher (over cap)"), (over * ATOMS_PER_USD) as i128);
            let rest = cap_usd / 5 - 1; // up to the cap, less rounding
            let _ = trade_cpi(&mut c, &format!("long ${rest} via matcher (to the cap)"), (rest * ATOMS_PER_USD) as i128);
            if feed.is_some() {
                // Without the entry, nothing grows; a close still passes.
                let _ = trade_cpi_with(&mut c, "long $1000 via matcher without the feed entry", (1_000 * ATOMS_PER_USD) as i128, &[]);
                let _ = trade_cpi_with(&mut c, "close $10000 via matcher without the feed entry", -((10_000 * ATOMS_PER_USD) as i128), &[]);
            }

            // Sellable's keeper (engine/keeper.ts), if given: it re-measures the token's exit today and
            // moves the cap to what the listing fee still covers, with a short lifetime for the demo.
            // SELLABLE_KEEPER is the sellable checkout to run it from; no shell is involved.
            if let (Ok(keeper), Ok(measure)) = (std::env::var("SELLABLE_KEEPER"), std::env::var("SELLABLE_KEEPER_MINT")) {
                let lifetime = 25u64; // slots, about 10 s
                let partial = serde_json::json!({
                    "liq_fee_bps": fee,
                    "matcher": { "program": matcher.to_string(), "context": ctx.pubkey().to_string(), "cap_usd": cap_usd as u64 },
                });
                std::fs::write(format!("{dir}/record.json"), serde_json::to_string_pretty(&partial).unwrap()).unwrap();
                let out = std::process::Command::new("node")
                    .args(["--env-file=.env", "engine/keeper.ts", dir.as_str(), measure.as_str()])
                    .current_dir(&keeper)
                    .env("SELLABLE_KEEPER_LIFETIME_SLOTS", lifetime.to_string())
                    .output()
                    .expect("run the keeper");
                let text = String::from_utf8_lossy(&out.stdout).to_string();
                let sig_of = |line: &str| line.split("/tx/").nth(1).map(|s| s.split('?').next().unwrap_or("").to_string());
                let mut new_cap: Option<u64> = None;
                for line in text.lines() {
                    if line.starts_with("cap lifetime") {
                        let label = format!("keeper: a cap lasts {lifetime} slots");
                        println!("ok   {label:<28} {}", line.split_whitespace().last().unwrap_or(""));
                        c.log.push(serde_json::json!({"step": label, "ok": true, "sig": sig_of(line)}));
                    } else if let Ok(j) = serde_json::from_str::<serde_json::Value>(line) {
                        let label = format!(
                            "keeper: {} exit today ${}K, cap ${}K -> ${}K",
                            j["token"].as_str().unwrap_or("?"),
                            j["exit_usd"].as_u64().unwrap_or(0) / 1000,
                            cap_usd / 1000,
                            j["cap_usd"].as_u64().unwrap_or(0) / 1000
                        );
                        println!("ok   {label:<28} {}", j["tx"].as_str().unwrap_or(""));
                        c.log.push(serde_json::json!({"step": label, "ok": true, "sig": sig_of(j["tx"].as_str().unwrap_or("")), "keeper": j}));
                        new_cap = j["cap_usd"].as_u64();
                    }
                }
                if new_cap.is_none() {
                    let err: String = String::from_utf8_lossy(&out.stderr).chars().rev().take(300).collect::<String>().chars().rev().collect();
                    println!("FAIL keeper                        {}", err.replace('\n', " "));
                    c.log.push(serde_json::json!({"step": "keeper", "ok": false, "error": err}));
                } else {
                    let _ = trade_cpi(&mut c, "long $1000 via matcher after the keeper (over cap)", (1_000 * ATOMS_PER_USD) as i128);
                    let _ = trade_cpi(&mut c, "close $60000 via matcher", -((60_000 * ATOMS_PER_USD) as i128));
                    println!("     | waiting for the cap to go stale ({lifetime} slots without the keeper)");
                    std::thread::sleep(std::time::Duration::from_secs(16));
                    let _ = trade_cpi(&mut c, "long $1000 via matcher (cap stale)", (1_000 * ATOMS_PER_USD) as i128);
                    let _ = trade_cpi(&mut c, "close $1000 via matcher (cap stale)", -((1_000 * ATOMS_PER_USD) as i128));
                }
            }
        }
        matcher_record = serde_json::json!({
            "program": matcher.to_string(), "context": ctx.pubkey().to_string(), "cap_usd": cap_usd as u64,
            "feed": feed.map(|(k, m, at)| serde_json::json!({ "program": feed_program.to_string(), "keeper": k.to_string(), "mint": m.to_string(), "entry": at.to_string() })),
        });
    }

    let record = serde_json::json!({
        "program": program.to_string(), "market": market.pubkey().to_string(), "mint": mint.pubkey().to_string(),
        "vault": vault.to_string(), "trader_portfolio": trader_pf.pubkey().to_string(), "maker_portfolio": maker_pf.pubkey().to_string(),
        "mm_bps": mm, "im_bps": im, "liq_fee_bps": fee, "max_move_bps_per_slot": cap, "max_accrual_dt_slots": dt,
        "initial_price_e6": price, "matcher": matcher_record, "steps": c.log,
    });
    std::fs::write(format!("{dir}/record.json"), serde_json::to_string_pretty(&record).unwrap()).unwrap();
}
