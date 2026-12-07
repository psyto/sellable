//! Sellable's matcher reading its cap from Sellable's feed (feed/) on Percolator's program: the
//! keeper writes a token's entry, the LP owner points the matcher at it (tag 9), and every fill
//! that would grow the LP's position is held to the entry's open-interest cap. The taker passes
//! the entry as the first account of TradeCpi's matcher tail. No entry, a fake one, one that gives
//! the token no market, or one the keeper stopped writing: nothing grows, closes still pass.
//!
//! Needs the matcher built for this harness's LiteSVM (cd <sellable>/percolator/matcher &&
//! cargo build-sbf --tools-version v1.52) and SELLABLE_MATCHER_SO pointing at its .so.
#[allow(dead_code)]
mod support;
use percolator::POS_SCALE;
use percolator_prog::ix::Instruction as ProgInstruction;
use solana_sdk::{
    instruction::{AccountMeta, Instruction},
    pubkey::Pubkey,
    signature::{Keypair, Signer},
    transaction::Transaction,
};
use support::v16_svm::{MarketConfig, V16Svm, EXIT_MAKER_INDEX};

const PRICE: u64 = 292_880; // USELESS at its peak, as on devnet
const ATOMS_PER_USD: u128 = 1_000; // the harness's and devnet's collateral: $0.001 an atom
const FEED_PROGRAM: Pubkey = solana_sdk::pubkey!("8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");

fn q(usd: u128) -> i128 {
    (usd * ATOMS_PER_USD * POS_SCALE / PRICE as u128) as i128
}

fn short_err(r: &Result<impl std::fmt::Debug, String>) -> String {
    match r {
        Ok(_) => "ok".into(),
        Err(e) => e
            .split("Custom(")
            .nth(1)
            .map(|s| format!("Custom({}", &s[..s.find(')').unwrap_or(0) + 1]))
            .unwrap_or_else(|| e.chars().take(120).collect()),
    }
}

fn sellable_config() -> MarketConfig {
    MarketConfig {
        initial_price: PRICE,
        maintenance_margin_bps: 2270,
        initial_margin_bps: 2691,
        liquidation_fee_bps: 814,
        liquidation_fee_cap: 1_000_000_000_000,
        max_price_move_bps_per_slot: 2,
        max_accrual_dt_slots: 150,
        min_funding_lifetime_slots: 150,
        min_nonzero_mm_req: 10,
        min_nonzero_im_req: 20,
        ..MarketConfig::default()
    }
}

fn feed_address(keeper: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[b"feed", keeper.as_ref(), mint.as_ref()], &FEED_PROGRAM).0
}

/// The keeper's entry for a token, placed as the feed program writes it (feed/src/lib.rs; its
/// own LiteSVM tests in feed/tests run the program's write path): a market with this
/// open-interest cap, or (cap 0) none, stamped with the current slot. Percolator's harness runs an
/// older LiteSVM that cannot execute the feed's build, so the account is set here directly; the
/// matcher reads only the account's owner, address and bytes.
fn keeper_writes(env: &mut V16Svm, keeper: &Keypair, mint: &Pubkey, cap_usd: u64) {
    let market = cap_usd > 0;
    let (addr, bump) = Pubkey::find_program_address(&[b"feed", keeper.pubkey().as_ref(), mint.as_ref()], &FEED_PROGRAM);
    let clock = env.svm.get_sysvar::<solana_sdk::clock::Clock>();
    let mut d = vec![0u8; 128];
    d[..8].copy_from_slice(b"SELLFEED");
    d[8] = 1;
    d[9] = bump;
    d[10] = if market { 0 } else { 2 }; // 2: under $10K sellable
    d[16..48].copy_from_slice(keeper.pubkey().as_ref());
    d[48..80].copy_from_slice(mint.as_ref());
    d[80..88].copy_from_slice(&clock.slot.to_le_bytes());
    d[88..96].copy_from_slice(&clock.unix_timestamp.to_le_bytes());
    d[96..104].copy_from_slice(&(cap_usd * 1_000_000).to_le_bytes()); // USD e6
    d[104..112].copy_from_slice(&(126_000u64 * 1_000_000).to_le_bytes()); // exit
    for (i, bps) in (if market { [7878u16, 2691, 2270, 814, 2] } else { [0; 5] }).iter().enumerate() {
        d[112 + 2 * i..114 + 2 * i].copy_from_slice(&bps.to_le_bytes());
    }
    let lamports = env.svm.minimum_balance_for_rent_exemption(128);
    env.svm
        .set_account(addr, solana_sdk::account::Account { lamports, data: d, owner: FEED_PROGRAM, executable: false, rent_epoch: 0 })
        .expect("place the feed entry");
}

/// The LP owner's instruction to the matcher.
fn owner_ix(env: &mut V16Svm, data: Vec<u8>) {
    let owner = env.actors[EXIT_MAKER_INDEX].signer.insecure_clone();
    let ctx = env.actors[EXIT_MAKER_INDEX].matcher_context;
    let ix = Instruction {
        program_id: env.matcher_program,
        accounts: vec![AccountMeta::new_readonly(owner.pubkey(), true), AccountMeta::new(ctx, false)],
        data,
    };
    env.svm.expire_blockhash();
    let tx = Transaction::new_signed_with_payer(&[ix], Some(&owner.pubkey()), &[&owner], env.svm.latest_blockhash());
    env.svm.send_transaction(tx).expect("matcher owner instruction");
}

/// TradeCpi against the LP, as the harness sends it, with `tail` after the matcher's accounts.
fn trade_with_tail(env: &mut V16Svm, taker: usize, usd: i128, tail: &[Pubkey]) -> String {
    let size = if usd > 0 { q(usd as u128) } else { -q((-usd) as u128) };
    let maker = EXIT_MAKER_INDEX;
    let ix = ProgInstruction::TradeCpi {
        account_a_portfolio_id: env.primary_portfolio_id(taker),
        account_a_position_epoch: env.primary_portfolio_position_epoch(taker),
        account_b_portfolio_id: env.primary_portfolio_id(maker),
        account_b_position_epoch: env.primary_portfolio_position_epoch(maker),
        account_b_matcher_sequence: env.primary_portfolio_matcher_sequence(maker),
        asset_index: 0,
        market_id: env.primary_market_state().1.assets[0].market_id,
        size_q: size,
        fee_bps: 0,
        limit_price: 0,
        backing_fee_cap_bps: 0,
    };
    let signer = env.actors[taker].signer.insecure_clone();
    let b = &env.actors[maker];
    let mut accounts = vec![
        AccountMeta::new(signer.pubkey(), true),
        AccountMeta::new(env.market, false),
        AccountMeta::new(env.actors[taker].portfolio, false),
        AccountMeta::new(b.portfolio, false),
        AccountMeta::new_readonly(env.matcher_program, false),
        AccountMeta::new(b.matcher_context, false),
        AccountMeta::new_readonly(b.matcher_delegate, false),
    ];
    accounts.extend(tail.iter().map(|k| AccountMeta::new_readonly(*k, false)));
    let budget = [
        solana_sdk::compute_budget::ComputeBudgetInstruction::request_heap_frame(256 * 1024),
        solana_sdk::compute_budget::ComputeBudgetInstruction::set_compute_unit_limit(1_400_000),
    ];
    let trade = Instruction { program_id: env.program_id, accounts, data: ix.encode() };
    env.svm.expire_blockhash();
    let tx = Transaction::new_signed_with_payer(&[budget[0].clone(), budget[1].clone(), trade], Some(&signer.pubkey()), &[&signer], env.svm.latest_blockhash());
    short_err(&env.svm.send_transaction(tx).map(|_| ()).map_err(|e| format!("{:?}", e.err)))
}

#[test]
fn sellable_matcher_holds_the_lp_to_the_feed() {
    let mut env = V16Svm::new([77; 32], sellable_config());
    let matcher_so = std::env::var("SELLABLE_MATCHER_SO").expect("SELLABLE_MATCHER_SO");
    let matcher = env.matcher_program;
    env.svm.add_program(matcher, &std::fs::read(&matcher_so).expect("read sellable_matcher.so"));
    env.set_clock(1, 100);
    env.configure_auth_mark(false, 0, 1, PRICE).unwrap();

    // The keeper's entry for the token: a market, $250K a side.
    let keeper = Keypair::new();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&keeper.pubkey(), &mint);
    keeper_writes(&mut env, &keeper, &mint, 250_000);

    // The LP owner: no cap of its own (u64::MAX), entries last 20 slots, and the feed for the token.
    owner_ix(&mut env, [vec![7u8], u64::MAX.to_le_bytes().to_vec()].concat());
    owner_ix(&mut env, [vec![8u8], 20u64.to_le_bytes().to_vec()].concat());
    let mut set_feed = vec![9u8];
    set_feed.extend_from_slice(keeper.pubkey().as_ref());
    set_feed.extend_from_slice(mint.as_ref());
    set_feed.extend_from_slice(&(ATOMS_PER_USD as u64).to_le_bytes());
    owner_ix(&mut env, set_feed);

    let margin: u128 = 1_000_000 * ATOMS_PER_USD;
    let t = env.add_primary_actor([77; 32], 0, margin as u64, margin);
    let taker_key = env.actors[t].signer.pubkey();
    env.svm.airdrop(&taker_key, 1_000_000_000).unwrap();

    let mut step = |env: &mut V16Svm, label: &str, usd: i128, tail: &[Pubkey]| {
        let s = trade_with_tail(env, t, usd, tail);
        println!("{label}: {s}");
        s
    };
    // 24081 = 0x5e11 over the cap, 24082 = 0x5e12 stale, 24083 = 0x5e13 no genuine entry.
    assert_eq!(step(&mut env, "long $200K, with the entry", 200_000, &[feed]), "ok");
    assert_eq!(step(&mut env, "long $100K (would be $300K)", 100_000, &[feed]), "Custom(24081)");
    assert_eq!(step(&mut env, "long $50K (exactly $250K)", 50_000, &[feed]), "ok");
    assert_eq!(step(&mut env, "close $50K, without the entry", -50_000, &[]), "ok");
    assert_eq!(step(&mut env, "long $1K, without the entry", 1_000, &[]), "Custom(24083)");

    // A fake entry at the right address: the same bytes, but not owned by the feed program.
    let real = env.svm.get_account(&feed).unwrap();
    env.svm.set_account(feed, solana_sdk::account::Account { owner: Pubkey::new_unique(), ..real.clone() }).unwrap();
    assert_eq!(step(&mut env, "long $1K, entry not owned by the feed program", 1_000, &[feed]), "Custom(24083)");
    env.svm.set_account(feed, real).unwrap();
    // A genuine entry, but the keeper's one for another token.
    let other_mint = Pubkey::new_unique();
    keeper_writes(&mut env, &keeper, &other_mint, 10_000_000);
    let other = feed_address(&keeper.pubkey(), &other_mint);
    assert_eq!(step(&mut env, "long $1K, another token's entry", 1_000, &[other]), "Custom(24083)");
    // The entry passed twice, or after another account: only the first account after the context counts.
    assert_eq!(step(&mut env, "long $1K, entry passed twice (to $201K)", 1_000, &[feed, feed]), "ok");
    assert_eq!(step(&mut env, "long $1K, entry second", 1_000, &[other, feed]), "Custom(24083)");
    assert_eq!(step(&mut env, "close $1K (back to $200K)", -1_000, &[feed]), "ok");

    // The exit narrows: the keeper writes $150K.
    keeper_writes(&mut env, &keeper, &mint, 150_000);
    println!("keeper: $150K");
    assert_eq!(step(&mut env, "long $1K (position $200K, cap $150K)", 1_000, &[feed]), "Custom(24081)");
    assert_eq!(step(&mut env, "close $60K (to $140K)", -60_000, &[feed]), "ok");
    assert_eq!(step(&mut env, "long $10K (to $150K)", 10_000, &[feed]), "ok");

    // The keeper stops: 30 slots later the entry is stale.
    env.set_clock(31, 112);
    env.push_auth_mark(0, 31, PRICE).unwrap();
    println!("30 slots without the keeper");
    assert_eq!(step(&mut env, "long $1K (entry stale)", 1_000, &[feed]), "Custom(24082)");
    assert_eq!(step(&mut env, "close $10K (entry stale)", -10_000, &[feed]), "ok");

    // The token loses its market: the keeper writes it with no market.
    keeper_writes(&mut env, &keeper, &mint, 0);
    println!("keeper: no market");
    assert_eq!(step(&mut env, "long $1K (no market)", 1_000, &[feed]), "Custom(24083)");
    assert_eq!(step(&mut env, "close $10K (no market)", -10_000, &[feed]), "ok");

    // The market is back at $150K.
    keeper_writes(&mut env, &keeper, &mint, 150_000);
    println!("keeper: $150K again");
    assert_eq!(step(&mut env, "long $1K", 1_000, &[feed]), "ok");
}

#[test]
fn the_owner_cap_still_binds_and_still_expires() {
    let mut env = V16Svm::new([76; 32], sellable_config());
    let matcher_so = std::env::var("SELLABLE_MATCHER_SO").expect("SELLABLE_MATCHER_SO");
    let matcher = env.matcher_program;
    env.svm.add_program(matcher, &std::fs::read(&matcher_so).expect("read sellable_matcher.so"));
    env.set_clock(1, 100);
    env.configure_auth_mark(false, 0, 1, PRICE).unwrap();
    let keeper = Keypair::new();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&keeper.pubkey(), &mint);
    keeper_writes(&mut env, &keeper, &mint, 250_000);

    // A stranger cannot point the matcher at a feed (tag 9 needs the LP owner).
    let stranger = Keypair::new();
    env.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let mut set_feed = vec![9u8];
    set_feed.extend_from_slice(keeper.pubkey().as_ref());
    set_feed.extend_from_slice(mint.as_ref());
    set_feed.extend_from_slice(&(ATOMS_PER_USD as u64).to_le_bytes());
    let ctx = env.actors[EXIT_MAKER_INDEX].matcher_context;
    let ix = Instruction {
        program_id: matcher,
        accounts: vec![AccountMeta::new_readonly(stranger.pubkey(), true), AccountMeta::new(ctx, false)],
        data: set_feed.clone(),
    };
    let tx = Transaction::new_signed_with_payer(&[ix], Some(&stranger.pubkey()), &[&stranger], env.svm.latest_blockhash());
    assert!(env.svm.send_transaction(tx).is_err(), "only the LP owner sets the feed");

    // The owner's own cap is $100K, under the entry's $250K; entries and caps last 20 slots.
    owner_ix(&mut env, [vec![7u8], ((100_000 * ATOMS_PER_USD) as u64).to_le_bytes().to_vec()].concat());
    owner_ix(&mut env, [vec![8u8], 20u64.to_le_bytes().to_vec()].concat());
    owner_ix(&mut env, set_feed);
    let margin: u128 = 1_000_000 * ATOMS_PER_USD;
    let t = env.add_primary_actor([76; 32], 0, margin as u64, margin);
    env.svm.airdrop(&env.actors[t].signer.pubkey(), 1_000_000_000).unwrap();

    let mut step = |env: &mut V16Svm, label: &str, usd: i128| {
        let s = trade_with_tail(env, t, usd, &[feed]);
        println!("{label}: {s}");
        s
    };
    assert_eq!(step(&mut env, "long $100K (the owner's cap)", 100_000), "ok");
    assert_eq!(step(&mut env, "long $1K (over the owner's cap, under the entry's)", 1_000), "Custom(24081)");
    // 30 slots on, the keeper writes again but the owner does not: the owner's cap is stale.
    env.set_clock(31, 112);
    env.push_auth_mark(0, 31, PRICE).unwrap();
    keeper_writes(&mut env, &keeper, &mint, 250_000);
    assert_eq!(step(&mut env, "close $10K (owner's cap stale, entry fresh)", -10_000), "ok");
    assert_eq!(step(&mut env, "long $1K (owner's cap stale, entry fresh)", 1_000), "Custom(24082)");
    // The owner gives up its own cap: the entry alone decides.
    owner_ix(&mut env, [vec![7u8], u64::MAX.to_le_bytes().to_vec()].concat());
    assert_eq!(step(&mut env, "long $100K (no owner cap, entry $250K)", 100_000), "ok");
}
