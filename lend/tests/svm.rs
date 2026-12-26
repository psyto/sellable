//! The lending program's compiled SBF (target/deploy/sellable_lend.so) in LiteSVM, with the feed
//! program's (../feed/target/deploy/sellable_feed.so) at its devnet address and the real SPL token
//! program: a loan within the feed's LTV goes through and one past it does not; no feed entry, a
//! forged or stale one, or a token that lost its market stops lending; a jumped or stale price
//! stops it; the collateral cap and the daily limit hold; repaying and withdrawing; and the live
//! exit counted from real pump AMM pools (tests/fixtures/, read from mainnet) in the borrow itself.

use litesvm::LiteSVM;
use sellable_feed::{verdict, Entry};
use sellable_lend::*;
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
const T0: i64 = 1_800_000_000;
const USD: u64 = 1_000_000; // loan atoms per dollar
const TOK: u64 = 1_000_000; // collateral atoms per token (6 decimals)
const PRICE: u64 = 300_000; // $0.30

struct Env {
    svm: LiteSVM,
    lend: Pubkey,
    feed_program: Pubkey,
    authority: Keypair,
    keeper: Keypair,
    coll_mint: Pubkey,
    loan_mint: Pubkey,
    market: Pubkey,
    coll_vault: Pubkey,
    loan_vault: Pubkey,
}

fn set_time(svm: &mut LiteSVM, unix: i64) {
    let mut c: Clock = svm.get_sysvar();
    c.unix_timestamp = unix;
    c.slot += 1;
    svm.set_sysvar(&c);
    svm.expire_blockhash();
}

fn put_mint(svm: &mut LiteSVM, decimals: u8) -> Pubkey {
    let k = Pubkey::new_unique();
    let mut data = vec![0u8; Mint::LEN];
    Mint { mint_authority: None.into(), supply: u64::MAX / 2, decimals, is_initialized: true, freeze_authority: None.into() }.pack_into_slice(&mut data);
    svm.set_account(k, Account { lamports: 1_000_000_000, data, owner: TOKEN, executable: false, rent_epoch: 0 }).unwrap();
    k
}

fn put_token(svm: &mut LiteSVM, mint: &Pubkey, owner: &Pubkey, amount: u64) -> Pubkey {
    let k = Pubkey::new_unique();
    let mut data = vec![0u8; TokenAccount::LEN];
    TokenAccount { mint: *mint, owner: *owner, amount, delegate: None.into(), state: AccountState::Initialized, is_native: None.into(), delegated_amount: 0, close_authority: None.into() }.pack_into_slice(&mut data);
    svm.set_account(k, Account { lamports: 1_000_000_000, data, owner: TOKEN, executable: false, rent_epoch: 0 }).unwrap();
    k
}

fn balance(svm: &LiteSVM, k: &Pubkey) -> u64 {
    TokenAccount::unpack(&svm.get_account(k).unwrap().data).unwrap().amount
}

fn send(svm: &mut LiteSVM, ix: Instruction, signer: &Keypair) -> Result<(), TransactionError> {
    svm.expire_blockhash();
    let tx = Transaction::new(&[signer], Message::new(&[ix], Some(&signer.pubkey())), svm.latest_blockhash());
    svm.send_transaction(tx).map(|_| ()).map_err(|e| e.err)
}

fn custom(r: Result<(), TransactionError>) -> u32 {
    match r {
        Err(TransactionError::InstructionError(_, InstructionError::Custom(c))) => c,
        other => panic!("expected a custom error, got {other:?}"),
    }
}

fn feed_address(e: &Env, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[sellable_feed::SEED, e.keeper.pubkey().as_ref(), mint.as_ref()], &e.feed_program).0
}

fn market_entry(oi_cap_usd: u64, exit_usd: u64, ltv_bps: u16) -> Entry {
    Entry { verdict: verdict::MARKET, oi_cap_usd_e6: oi_cap_usd * USD, exit_usd_e6: exit_usd * USD, max_ltv_bps: ltv_bps, initial_margin_bps: 2063, maintenance_margin_bps: 1650, liquidation_fee_bps: 217, max_price_move_bps_per_slot: 2 }
}

fn write_feed(e: &mut Env, mint: &Pubkey, entry: &Entry) {
    let feed = feed_address(e, mint);
    let mut data = vec![0u8];
    data.extend_from_slice(mint.as_ref());
    data.extend_from_slice(&entry.encode());
    let ix = Instruction::new_with_bytes(e.feed_program, &data, vec![AccountMeta::new(e.keeper.pubkey(), true), AccountMeta::new(feed, false), AccountMeta::new_readonly(SYSTEM, false)]);
    let keeper = e.keeper.insecure_clone();
    send(&mut e.svm, ix, &keeper).unwrap();
}

fn setup(entry: Entry) -> Env {
    setup_at(entry, None)
}

/// `coll_mint`: put the collateral's (classic SPL) mint at this address, for a real pool's token.
fn setup_at(entry: Entry, coll_mint: Option<Pubkey>) -> Env {
    let mut svm = LiteSVM::new();
    let lend = Pubkey::new_unique();
    let feed_program = Pubkey::new_from_array(FEED_PROGRAM);
    svm.add_program_from_file(lend, concat!(env!("CARGO_MANIFEST_DIR"), "/target/deploy/sellable_lend.so")).unwrap();
    svm.add_program_from_file(feed_program, concat!(env!("CARGO_MANIFEST_DIR"), "/../feed/target/deploy/sellable_feed.so")).unwrap();
    set_time(&mut svm, T0);
    let authority = Keypair::new();
    let keeper = Keypair::new();
    svm.airdrop(&authority.pubkey(), 10_000_000_000).unwrap();
    svm.airdrop(&keeper.pubkey(), 10_000_000_000).unwrap();
    let coll_mint = match coll_mint {
        Some(k) => {
            let mut data = vec![0u8; Mint::LEN];
            Mint { mint_authority: None.into(), supply: u64::MAX / 2, decimals: 6, is_initialized: true, freeze_authority: None.into() }.pack_into_slice(&mut data);
            svm.set_account(k, Account { lamports: 1_000_000_000, data, owner: TOKEN, executable: false, rent_epoch: 0 }).unwrap();
            k
        }
        None => put_mint(&mut svm, 6),
    };
    let loan_mint = put_mint(&mut svm, 6);
    let market = Pubkey::find_program_address(&[MARKET_SEED, authority.pubkey().as_ref(), coll_mint.as_ref()], &lend).0;
    let coll_vault = put_token(&mut svm, &coll_mint, &market, 0);
    let loan_vault = put_token(&mut svm, &loan_mint, &market, 1_000_000 * USD);
    let mut e = Env { svm, lend, feed_program, authority, keeper, coll_mint, loan_mint, market, coll_vault, loan_vault };
    write_feed(&mut e, &coll_mint.clone(), &entry);

    let mut data = vec![0u8];
    data.extend_from_slice(e.keeper.pubkey().as_ref());
    data.extend_from_slice(e.coll_mint.as_ref()); // the feed mint: the collateral itself
    data.extend_from_slice(&3600u64.to_le_bytes()); // a price lasts an hour
    data.extend_from_slice(&2000u16.to_le_bytes()); // refuse a 20% jump
    let ix = Instruction::new_with_bytes(e.lend, &data, vec![
        AccountMeta::new(e.authority.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new_readonly(e.coll_mint, false),
        AccountMeta::new_readonly(e.loan_mint, false),
        AccountMeta::new_readonly(e.coll_vault, false),
        AccountMeta::new_readonly(e.loan_vault, false),
        AccountMeta::new_readonly(SYSTEM, false),
    ]);
    let a = e.authority.insecure_clone();
    send(&mut e.svm, ix, &a).unwrap();
    post_price(&mut e, PRICE, false).unwrap();
    e
}

fn post_price(e: &mut Env, price: u64, rearm: bool) -> Result<(), TransactionError> {
    let mut data = vec![if rearm { 2 } else { 1 }];
    data.extend_from_slice(&price.to_le_bytes());
    let ix = Instruction::new_with_bytes(e.lend, &data, vec![AccountMeta::new(e.authority.pubkey(), true), AccountMeta::new(e.market, false)]);
    let a = e.authority.insecure_clone();
    send(&mut e.svm, ix, &a)
}

struct User {
    kp: Keypair,
    position: Pubkey,
    coll: Pubkey,
    loan: Pubkey,
}

fn user(e: &mut Env, tokens: u64) -> User {
    let kp = Keypair::new();
    e.svm.airdrop(&kp.pubkey(), 1_000_000_000).unwrap();
    let position = Pubkey::find_program_address(&[POSITION_SEED, e.market.as_ref(), kp.pubkey().as_ref()], &e.lend).0;
    let coll = put_token(&mut e.svm, &e.coll_mint.clone(), &kp.pubkey(), tokens * TOK);
    let loan = put_token(&mut e.svm, &e.loan_mint.clone(), &kp.pubkey(), 0);
    User { kp, position, coll, loan }
}

fn ix(e: &Env, tag: u8, amount: u64, metas: Vec<AccountMeta>) -> Instruction {
    let mut data = vec![tag];
    data.extend_from_slice(&amount.to_le_bytes());
    Instruction::new_with_bytes(e.lend, &data, metas)
}

fn deposit(e: &mut Env, u: &User, tokens: u64) -> Result<(), TransactionError> {
    let i = ix(e, 3, tokens * TOK, vec![
        AccountMeta::new(u.kp.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(u.position, false),
        AccountMeta::new(u.coll, false),
        AccountMeta::new(e.coll_vault, false),
        AccountMeta::new_readonly(TOKEN, false),
        AccountMeta::new_readonly(SYSTEM, false),
    ]);
    send(&mut e.svm, i, &u.kp)
}

fn borrow_with(e: &mut Env, u: &User, atoms: u64, feed: Pubkey) -> Result<(), TransactionError> {
    let i = ix(e, 4, atoms, vec![
        AccountMeta::new(u.kp.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(u.position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(e.loan_vault, false),
        AccountMeta::new(u.loan, false),
        AccountMeta::new_readonly(TOKEN, false),
    ]);
    send(&mut e.svm, i, &u.kp)
}

fn borrow(e: &mut Env, u: &User, atoms: u64) -> Result<(), TransactionError> {
    let feed = feed_address(e, &e.coll_mint);
    borrow_with(e, u, atoms, feed)
}

fn repay(e: &mut Env, u: &User, atoms: u64) -> Result<(), TransactionError> {
    let i = ix(e, 5, atoms, vec![
        AccountMeta::new(u.kp.pubkey(), true),
        AccountMeta::new_readonly(e.market, false),
        AccountMeta::new(u.position, false),
        AccountMeta::new(u.loan, false),
        AccountMeta::new(e.loan_vault, false),
        AccountMeta::new_readonly(TOKEN, false),
    ]);
    send(&mut e.svm, i, &u.kp)
}

fn withdraw(e: &mut Env, u: &User, atoms: u64) -> Result<(), TransactionError> {
    let feed = feed_address(e, &e.coll_mint);
    let i = ix(e, 6, atoms, vec![
        AccountMeta::new(u.kp.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(u.position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(e.coll_vault, false),
        AccountMeta::new(u.coll, false),
        AccountMeta::new_readonly(TOKEN, false),
    ]);
    send(&mut e.svm, i, &u.kp)
}

fn debt(e: &Env, u: &User) -> u64 {
    let d = e.svm.get_account(&u.position).unwrap().data;
    u64::from_le_bytes(d[88..96].try_into().unwrap())
}

// 1,000 tokens at $0.30 = $300; at 54.60% LTV, $163.80 may be borrowed.
const MAX: u64 = 163_800_000;

#[test]
fn borrows_up_to_the_feeds_ltv_and_no_further() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX - 800_000).unwrap();
    assert_eq!(custom(borrow(&mut e, &u, 800_001)), ERR_OVER_LTV);
    borrow(&mut e, &u, 800_000).unwrap();
    assert_eq!(debt(&e, &u), MAX);
    assert_eq!(balance(&e.svm, &u.loan), MAX);
}

#[test]
fn no_genuine_fresh_market_entry_no_loan() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();

    // Another token's entry, or any account copied from the entry by someone else.
    let other = Pubkey::new_unique();
    write_feed(&mut e, &other, &market_entry(50_000, 126_000, 9000));
    let other_feed = feed_address(&e, &other);
    assert_eq!(custom(borrow_with(&mut e, &u, USD, other_feed)), ERR_NO_FEED);
    let real = feed_address(&e, &e.coll_mint);
    let mut forged = e.svm.get_account(&real).unwrap();
    forged.owner = e.lend; // same bytes, wrong owner
    let fake = Pubkey::new_unique();
    e.svm.set_account(fake, forged).unwrap();
    assert_eq!(custom(borrow_with(&mut e, &u, USD, fake)), ERR_NO_FEED);
    let nothing = Pubkey::new_unique();
    assert_eq!(custom(borrow_with(&mut e, &u, USD, nothing)), ERR_NO_FEED);

    // A stale entry: the keeper has not written for over two hours.
    set_time(&mut e.svm, T0 + 2 * 3600 + 1);
    post_price(&mut e, PRICE, false).unwrap();
    assert_eq!(custom(borrow(&mut e, &u, USD)), ERR_NO_FEED);

    // Fresh again, then the token loses its market.
    let mint = e.coll_mint;
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 5460));
    borrow(&mut e, &u, USD).unwrap();
    let none = Entry { verdict: verdict::THIN, oi_cap_usd_e6: 0, exit_usd_e6: 7_000 * USD, max_ltv_bps: 0, initial_margin_bps: 0, maintenance_margin_bps: 0, liquidation_fee_bps: 0, max_price_move_bps_per_slot: 0 };
    write_feed(&mut e, &mint, &none);
    assert_eq!(custom(borrow(&mut e, &u, USD)), ERR_NO_FEED);
    repay(&mut e, &u, USD).unwrap(); // repaying always works
}

#[test]
fn a_jump_is_refused_and_lending_stops_when_the_price_goes_stale() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    // A 50% jump is refused; the $0.30 price stays, so the position still borrows at $0.30.
    assert_eq!(custom(post_price(&mut e, 450_000, false)), ERR_JUMP);
    assert_eq!(custom(borrow(&mut e, &u, MAX + 1)), ERR_OVER_LTV);
    // An hour later the price is stale: no lending until the authority rearms.
    set_time(&mut e.svm, T0 + 3601);
    let mint = e.coll_mint;
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 5460));
    assert_eq!(custom(borrow(&mut e, &u, USD)), ERR_STALE_PRICE);
    assert_eq!(custom(post_price(&mut e, 450_000, false)), ERR_JUMP);
    post_price(&mut e, 450_000, true).unwrap();
    borrow(&mut e, &u, MAX + 1).unwrap(); // now worth $450
    // and a stranger cannot post a price
    let s = Keypair::new();
    e.svm.airdrop(&s.pubkey(), 1_000_000_000).unwrap();
    let mut data = vec![1u8];
    data.extend_from_slice(&450_000u64.to_le_bytes()); // within the latch: only the signer is wrong
    let i = Instruction::new_with_bytes(e.lend, &data, vec![AccountMeta::new(s.pubkey(), true), AccountMeta::new(e.market, false)]);
    assert_eq!(send(&mut e.svm, i, &s), Err(TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)));
}

#[test]
fn nothing_more_is_lent_while_the_market_holds_more_than_the_feeds_cap() {
    // A $500 cap: 1,000 tokens at $0.30 fit, 2,000 do not.
    let mut e = setup(market_entry(500, 126_000, 5460));
    let a = user(&mut e, 1_000);
    let b = user(&mut e, 1_000);
    deposit(&mut e, &a, 1_000).unwrap();
    borrow(&mut e, &a, USD).unwrap();
    deposit(&mut e, &b, 1_000).unwrap();
    assert_eq!(custom(borrow(&mut e, &b, USD)), ERR_OVER_CAP);
    assert_eq!(custom(borrow(&mut e, &a, USD)), ERR_OVER_CAP);
    withdraw(&mut e, &b, 1_000 * TOK).unwrap();
    borrow(&mut e, &a, USD).unwrap();
}

#[test]
fn no_day_lends_more_than_the_exit() {
    // An exit of $100: $100 a day, across positions.
    let mut e = setup(market_entry(50_000, 100, 5460));
    let a = user(&mut e, 1_000);
    let b = user(&mut e, 1_000);
    deposit(&mut e, &a, 1_000).unwrap();
    deposit(&mut e, &b, 1_000).unwrap();
    borrow(&mut e, &a, 60 * USD).unwrap();
    assert_eq!(custom(borrow(&mut e, &b, 41 * USD)), ERR_OVER_DAILY);
    borrow(&mut e, &b, 40 * USD).unwrap();
    // A day and a slice later, the next day's budget.
    set_time(&mut e.svm, T0 + DAY as i64 + DAY as i64 / 6 + 1);
    let mint = e.coll_mint;
    write_feed(&mut e, &mint, &market_entry(50_000, 100, 5460));
    post_price(&mut e, PRICE, false).unwrap();
    borrow(&mut e, &b, 40 * USD).unwrap();
    // The exit narrows to $50: the lower limit applies at once.
    write_feed(&mut e, &mint, &market_entry(50_000, 50, 5460));
    assert_eq!(custom(borrow(&mut e, &a, 11 * USD)), ERR_OVER_DAILY);
    borrow(&mut e, &a, 10 * USD).unwrap();
}

#[test]
fn withdrawals_keep_the_debt_covered_and_repaying_frees_the_collateral() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX / 2).unwrap();
    // Half the collateral carries half the max debt; more than half would not.
    assert_eq!(custom(withdraw(&mut e, &u, 500 * TOK + 1)), ERR_OVER_LTV);
    withdraw(&mut e, &u, 500 * TOK).unwrap();
    assert_eq!(custom(repay(&mut e, &u, MAX / 2 + 1)), ERR_OVER_DEBT);
    repay(&mut e, &u, MAX / 2).unwrap();
    withdraw(&mut e, &u, 500 * TOK).unwrap();
    assert_eq!(balance(&e.svm, &u.coll), 1_000 * TOK);
    assert_eq!(balance(&e.svm, &e.coll_vault), 0);
}

#[test]
fn a_position_is_its_owners() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let a = user(&mut e, 1_000);
    deposit(&mut e, &a, 1_000).unwrap();
    // b signs with a's position: the position's owner field and address are a's.
    let b = user(&mut e, 0);
    let stolen = User { kp: b.kp.insecure_clone(), position: a.position, coll: b.coll, loan: b.loan };
    assert_eq!(custom(borrow(&mut e, &stolen, USD)), ERR_BAD_ACCOUNT);
    assert_eq!(custom(withdraw(&mut e, &stolen, TOK)), ERR_BAD_ACCOUNT);
    assert_eq!((balance(&e.svm, &b.loan), balance(&e.svm, &b.coll)), (0, 0));
    assert_eq!(debt(&e, &a), 0);
}

#[test]
fn accounts_other_than_the_markets_are_refused() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    // Depositing into the owner's own account instead of the vault: credited nothing.
    let own = put_token(&mut e.svm, &e.coll_mint.clone(), &u.kp.pubkey(), 0);
    let vault = e.coll_vault;
    e.coll_vault = own;
    assert_eq!(custom(deposit(&mut e, &u, 1_000)), ERR_BAD_ACCOUNT);
    e.coll_vault = vault;
    deposit(&mut e, &u, 1_000).unwrap();
    // Borrowing from another account the market's address owns.
    let other_loan = put_token(&mut e.svm, &e.loan_mint.clone(), &e.market.clone(), 1_000 * USD);
    let loan_vault = e.loan_vault;
    e.loan_vault = other_loan;
    assert_eq!(custom(borrow(&mut e, &u, USD)), ERR_BAD_ACCOUNT);
    e.loan_vault = loan_vault;
    borrow(&mut e, &u, USD).unwrap();
    // Repaying into an account that is not the vault.
    e.loan_vault = other_loan;
    assert_eq!(custom(repay(&mut e, &u, USD)), ERR_BAD_ACCOUNT);
    e.loan_vault = loan_vault;
    // Withdrawing from the loan vault as if it held the collateral.
    e.coll_vault = loan_vault;
    assert_eq!(custom(withdraw(&mut e, &u, TOK)), ERR_BAD_ACCOUNT);
    e.coll_vault = vault;
    assert_eq!(balance(&e.svm, &e.loan_vault), 1_000_000 * USD - USD);
    // A copy of the market that the program does not own, with a price ten times higher.
    let mut fake = e.svm.get_account(&e.market).unwrap();
    fake.data[240..248].copy_from_slice(&(PRICE * 10).to_le_bytes());
    fake.owner = Pubkey::new_unique();
    let market = e.market;
    e.market = Pubkey::new_unique();
    e.svm.set_account(e.market, fake).unwrap();
    let mine = User { kp: u.kp.insecure_clone(), position: u.position, coll: u.coll, loan: u.loan };
    assert_eq!(borrow(&mut e, &mine, MAX), Err(TransactionError::InstructionError(0, InstructionError::IllegalOwner)));
    e.market = market;
}

#[test]
fn init_takes_only_the_markets_own_vaults_and_a_usd_loan_mint() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let a = e.authority.insecure_clone();
    let coll_mint = put_mint(&mut e.svm, 6);
    let market = Pubkey::find_program_address(&[MARKET_SEED, a.pubkey().as_ref(), coll_mint.as_ref()], &e.lend).0;
    let init = |e: &Env, loan_mint: Pubkey, coll_vault: Pubkey, loan_vault: Pubkey| {
        let mut data = vec![0u8];
        data.extend_from_slice(e.keeper.pubkey().as_ref());
        data.extend_from_slice(coll_mint.as_ref());
        data.extend_from_slice(&3600u64.to_le_bytes());
        data.extend_from_slice(&2000u16.to_le_bytes());
        Instruction::new_with_bytes(e.lend, &data, vec![
            AccountMeta::new(a.pubkey(), true),
            AccountMeta::new(market, false),
            AccountMeta::new_readonly(coll_mint, false),
            AccountMeta::new_readonly(loan_mint, false),
            AccountMeta::new_readonly(coll_vault, false),
            AccountMeta::new_readonly(loan_vault, false),
            AccountMeta::new_readonly(SYSTEM, false),
        ])
    };
    let coll_vault = put_token(&mut e.svm, &coll_mint, &market, 0);
    let loan_vault = put_token(&mut e.svm, &e.loan_mint.clone(), &market, 0);
    // A vault someone else owns.
    let theirs = put_token(&mut e.svm, &coll_mint, &a.pubkey(), 0);
    let i = init(&e, e.loan_mint, theirs, loan_vault);
    assert_eq!(custom(send(&mut e.svm, i, &a)), ERR_BAD_ACCOUNT);
    // A loan mint that is not 6 decimals.
    let nine = put_mint(&mut e.svm, 9);
    let loan9 = put_token(&mut e.svm, &nine, &market, 0);
    let i = init(&e, nine, coll_vault, loan9);
    assert_eq!(custom(send(&mut e.svm, i, &a)), ERR_BAD_ACCOUNT);
    // The right accounts, once, even with lamports sent to the market's address beforehand.
    let zero = e.svm.minimum_balance_for_rent_exemption(0);
    e.svm.airdrop(&market, zero).unwrap();
    let i = init(&e, e.loan_mint, coll_vault, loan_vault);
    send(&mut e.svm, i, &a).unwrap();
    let i = init(&e, e.loan_mint, coll_vault, loan_vault);
    assert!(send(&mut e.svm, i, &a).is_err());
    // A stranger cannot rearm the price either.
    let s = Keypair::new();
    e.svm.airdrop(&s.pubkey(), 1_000_000_000).unwrap();
    let mut data = vec![2u8];
    data.extend_from_slice(&(PRICE * 10).to_le_bytes());
    let i = Instruction::new_with_bytes(e.lend, &data, vec![AccountMeta::new(s.pubkey(), true), AccountMeta::new(e.market, false)]);
    assert_eq!(send(&mut e.svm, i, &s), Err(TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)));
}

#[test]
fn a_withdrawal_that_leaves_a_debt_needs_a_fresh_price_and_entry() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, USD).unwrap();
    // An hour later: the price is stale, so nothing comes out while there is a debt.
    set_time(&mut e.svm, T0 + 3601);
    let mint = e.coll_mint;
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 5460));
    assert_eq!(custom(withdraw(&mut e, &u, TOK)), ERR_STALE_PRICE);
    post_price(&mut e, PRICE, false).unwrap();
    withdraw(&mut e, &u, TOK).unwrap();
    // The token loses its market: no withdrawal against the debt either.
    let none = Entry { verdict: verdict::THIN, oi_cap_usd_e6: 0, exit_usd_e6: 7_000 * USD, max_ltv_bps: 0, initial_margin_bps: 0, maintenance_margin_bps: 0, liquidation_fee_bps: 0, max_price_move_bps_per_slot: 0 };
    write_feed(&mut e, &mint, &none);
    assert_eq!(custom(withdraw(&mut e, &u, TOK)), ERR_NO_FEED);
    // With the debt repaid, all of it comes out, stale price or not.
    repay(&mut e, &u, USD).unwrap();
    set_time(&mut e.svm, T0 + 3 * 3600);
    withdraw(&mut e, &u, 999 * TOK).unwrap();
    assert_eq!(custom(withdraw(&mut e, &u, 1)), ERR_OVER_DEBT); // nothing left
}

#[test]
fn a_wider_exit_waits_for_the_days_lending_to_age_out() {
    let mut e = setup(market_entry(50_000, 50, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, 50 * USD).unwrap();
    // The exit widens to $100 the same day: the $50 already lent still counts against $50.
    let mint = e.coll_mint;
    write_feed(&mut e, &mint, &market_entry(50_000, 100, 5460));
    assert_eq!(custom(borrow(&mut e, &u, USD)), ERR_OVER_DAILY);
    // Once that lending has aged out, the wider limit holds.
    set_time(&mut e.svm, T0 + DAY as i64 + DAY as i64 / 6 + 1);
    write_feed(&mut e, &mint, &market_entry(50_000, 100, 5460));
    post_price(&mut e, PRICE, false).unwrap();
    borrow(&mut e, &u, 100 * USD - 1).unwrap();
}

#[test]
fn lamports_sent_ahead_do_not_block_a_first_deposit() {
    // Anyone can send lamports to the address a position will have; that must not stop it.
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    let zero = e.svm.minimum_balance_for_rent_exemption(0); // the least an empty address can hold
    e.svm.airdrop(&u.position, zero).unwrap();
    deposit(&mut e, &u, 1_000).unwrap();
    let p = e.svm.get_account(&u.position).unwrap();
    assert_eq!((p.owner, p.data.len()), (e.lend, POSITION_LEN));
    assert_eq!(p.lamports, e.svm.minimum_balance_for_rent_exemption(POSITION_LEN));
    borrow(&mut e, &u, USD).unwrap();
}

#[test]
fn nobody_borrows_or_withdraws_against_a_position_without_its_owners_signature() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let a = user(&mut e, 1_000);
    deposit(&mut e, &a, 1_000).unwrap();
    // b names a as the owner, does not have a sign, and sends the proceeds to b's own accounts.
    let b = user(&mut e, 0);
    let feed = feed_address(&e, &e.coll_mint);
    let borrow_ix = ix(&e, 4, USD, vec![
        AccountMeta::new_readonly(a.kp.pubkey(), false),
        AccountMeta::new(e.market, false),
        AccountMeta::new(a.position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(e.loan_vault, false),
        AccountMeta::new(b.loan, false),
        AccountMeta::new_readonly(TOKEN, false),
    ]);
    assert_eq!(send(&mut e.svm, borrow_ix, &b.kp), Err(TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)));
    let withdraw_ix = ix(&e, 6, TOK, vec![
        AccountMeta::new_readonly(a.kp.pubkey(), false),
        AccountMeta::new(e.market, false),
        AccountMeta::new(a.position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(e.coll_vault, false),
        AccountMeta::new(b.coll, false),
        AccountMeta::new_readonly(TOKEN, false),
    ]);
    assert_eq!(send(&mut e.svm, withdraw_ix, &b.kp), Err(TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)));
    assert_eq!((balance(&e.svm, &b.loan), balance(&e.svm, &b.coll), debt(&e, &a)), (0, 0, 0));
}

#[test]
fn an_entry_at_the_feeds_seeds_under_another_program_is_not_the_feed() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    // Someone's own program holds an entry at the address the feed's seeds give under it, with a
    // 90% LTV: the right bytes, the right seeds, the wrong program.
    let theirs = Pubkey::new_unique();
    let real = feed_address(&e, &e.coll_mint);
    let mut copy = e.svm.get_account(&real).unwrap();
    let mint = e.coll_mint;
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 9000));
    copy.data = e.svm.get_account(&real).unwrap().data;
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 5460));
    copy.owner = theirs;
    let (at, bump) = Pubkey::find_program_address(&[sellable_feed::SEED, e.keeper.pubkey().as_ref(), mint.as_ref()], &theirs);
    copy.data[9] = bump; // the entry's bump byte, for the address under their program
    e.svm.set_account(at, copy).unwrap();
    assert_eq!(custom(borrow_with(&mut e, &u, MAX + 1, at)), ERR_NO_FEED);
    assert_eq!(custom(borrow_with(&mut e, &u, USD, at)), ERR_NO_FEED);
}

#[test]
fn each_check_on_a_feed_account_refuses_on_its_own() {
    // Accounts planted straight into the ledger, each one passing every check but one, so each
    // check is seen to refuse alone (the feed program cannot be made to write any of them).
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    let mint = e.coll_mint;
    let real = feed_address(&e, &mint);
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 9000));
    let genuine = e.svm.get_account(&real).unwrap(); // a genuine entry at 90% LTV
    write_feed(&mut e, &mint, &market_entry(50_000, 126_000, 5460));
    let over = 200 * USD; // past 54.6% of $300 of collateral, within 90%
    let other = Pubkey::new_unique();
    let elsewhere = Pubkey::new_unique();
    let cases: [(&str, Pubkey, &dyn Fn(&mut Account)); 5] = [
        ("magic", real, &|a| a.data[0] ^= 0xff),
        ("the keeper in the record", real, &|a| a.data[16] ^= 1),
        ("the mint in the record", real, &|a| a.data[48] ^= 1),
        ("the owner", real, &|a| a.owner = other),
        ("the address", elsewhere, &|_| {}),
    ];
    for (what, at, change) in cases {
        let mut a = genuine.clone();
        change(&mut a);
        e.svm.set_account(at, a).unwrap();
        assert_eq!(custom(borrow_with(&mut e, &u, over, at)), ERR_NO_FEED, "{what}");
    }
    // The same bytes, unchanged, at the real address: lent against at 90%.
    e.svm.set_account(real, genuine.clone()).unwrap();
    borrow_with(&mut e, &u, over, real).unwrap();
}

#[test]
fn a_market_whose_ltv_is_zero_lends_nothing() {
    // The model can give a token a market and still no loan at this cap (its volatility).
    let mut e = setup(market_entry(50_000, 126_000, 0));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    assert_eq!(custom(borrow(&mut e, &u, 1)), ERR_NO_FEED);
}

// ---- Liquidation ----

fn liquidate(e: &mut Env, liq: &User, owner: &Pubkey, position: &Pubkey, atoms: u64) -> Result<(), TransactionError> {
    let feed = feed_address(e, &e.coll_mint);
    let mut data = vec![7u8];
    data.extend_from_slice(&atoms.to_le_bytes());
    data.extend_from_slice(owner.as_ref());
    let i = Instruction::new_with_bytes(e.lend, &data, vec![
        AccountMeta::new(liq.kp.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(*position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(liq.loan, false),
        AccountMeta::new(e.loan_vault, false),
        AccountMeta::new(e.coll_vault, false),
        AccountMeta::new(liq.coll, false),
        AccountMeta::new_readonly(TOKEN, false),
    ]);
    send(&mut e.svm, i, &liq.kp)
}

fn liquidator(e: &mut Env, usd: u64) -> User {
    let u = user(e, 0);
    let loan = put_token(&mut e.svm, &e.loan_mint.clone(), &u.kp.pubkey(), usd * USD);
    User { loan, ..u }
}

fn collateral(e: &Env, u: &User) -> u64 {
    let d = e.svm.get_account(&u.position).unwrap().data;
    u64::from_le_bytes(d[80..88].try_into().unwrap())
}

fn total(e: &Env) -> u64 {
    let d = e.svm.get_account(&e.market).unwrap().data;
    u64::from_le_bytes(d[272..280].try_into().unwrap())
}

// The entry's maintenance margin is 16.50%, so the threshold is 83.50% (above the 54.60% LTV), and
// the bonus is its 2.17% liquidation fee. $163.80 owed on 1,000 tokens: liquidatable below
// $163.80 / 0.835 = $196.17 of collateral, a price under $0.1962. The latch takes 20% steps.
fn fall_to(e: &mut Env, prices: &[u64]) {
    for &p in prices {
        post_price(e, p, false).unwrap();
    }
}

#[test]
fn a_position_past_its_threshold_is_liquidated_for_what_is_repaid_plus_the_feeds_fee() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX).unwrap();
    let l = liquidator(&mut e, 1_000);
    // At $0.30, and still at $0.20 ($200 > $196.17): healthy.
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, USD)), ERR_HEALTHY);
    fall_to(&mut e, &[250_000, 200_000]);
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, USD)), ERR_HEALTHY);
    // At $0.19 ($190 of collateral, $163.80 owed, 86.2% > 83.5%): anyone may repay $80.
    fall_to(&mut e, &[190_000]);
    liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 80 * USD).unwrap();
    // $80 x 1.0217 = $81.736 of collateral at $0.19: 430.189473 tokens.
    let seized = 430_189_473;
    assert_eq!(balance(&e.svm, &l.coll), seized);
    assert_eq!(balance(&e.svm, &l.loan), 920 * USD);
    assert_eq!(debt(&e, &u), MAX - 80 * USD);
    assert_eq!(collateral(&e, &u), 1_000 * TOK - seized);
    assert_eq!(total(&e), 1_000 * TOK - seized);
    assert_eq!(balance(&e.svm, &e.coll_vault), 1_000 * TOK - seized);
    // Now $83.80 owed on $108.26: 77.4%, under the threshold again.
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, USD)), ERR_HEALTHY);
    // No more than the debt, and nothing.
    fall_to(&mut e, &[160_000]);
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, MAX)), ERR_OVER_DEBT);
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 0)), ERR_OVER_DEBT);
}

#[test]
fn an_underwater_position_gives_all_its_collateral_and_keeps_the_rest_of_its_debt() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX).unwrap();
    let l = liquidator(&mut e, 1_000);
    // $0.15: $150 of collateral against $163.80 owed.
    fall_to(&mut e, &[250_000, 200_000, 160_000, 150_000]);
    liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 150 * USD).unwrap();
    assert_eq!(balance(&e.svm, &l.coll), 1_000 * TOK);
    assert_eq!((collateral(&e, &u), debt(&e, &u)), (0, MAX - 150 * USD));
    assert_eq!(total(&e), 0);
}

#[test]
fn liquidation_goes_on_when_the_keeper_stops_or_the_token_loses_its_market_but_needs_a_fresh_price() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX).unwrap();
    let l = liquidator(&mut e, 1_000);
    // The token loses its market, and the keeper then stops: the market keeps the last terms.
    let mint = e.coll_mint;
    let none = Entry { verdict: verdict::THIN, oi_cap_usd_e6: 0, exit_usd_e6: 7_000 * USD, max_ltv_bps: 0, initial_margin_bps: 0, maintenance_margin_bps: 0, liquidation_fee_bps: 0, max_price_move_bps_per_slot: 0 };
    write_feed(&mut e, &mint, &none);
    set_time(&mut e.svm, T0 + 3 * 3600); // the $0.30 posted at the start is now stale
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, USD)), ERR_STALE_PRICE);
    post_price(&mut e, 190_000, true).unwrap(); // the authority rearms at the crashed price
    liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 80 * USD).unwrap();
    assert_eq!(balance(&e.svm, &l.coll), 430_189_473); // the same 2.17% bonus as before
    // An hour later the price is stale: no liquidation until it is posted again.
    set_time(&mut e.svm, T0 + 4 * 3600 + 1);
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, USD)), ERR_STALE_PRICE);
}

#[test]
fn a_liquidation_names_the_real_owner_and_the_markets_vaults() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX).unwrap();
    let l = liquidator(&mut e, 1_000);
    fall_to(&mut e, &[250_000, 200_000, 190_000]);
    // Another owner for this position: its address and fields are the real owner's.
    assert_eq!(custom(liquidate(&mut e, &l, &l.kp.pubkey(), &u.position, USD)), ERR_BAD_ACCOUNT);
    // The collateral vault swapped for another account the market owns.
    let other = put_token(&mut e.svm, &e.coll_mint.clone(), &e.market.clone(), 1_000 * TOK);
    let vault = e.coll_vault;
    e.coll_vault = other;
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 80 * USD)), ERR_BAD_ACCOUNT);
    e.coll_vault = vault;
    let loan_vault = e.loan_vault;
    e.loan_vault = put_token(&mut e.svm, &e.loan_mint.clone(), &l.kp.pubkey(), 0);
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 80 * USD)), ERR_BAD_ACCOUNT);
    e.loan_vault = loan_vault;
    liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 80 * USD).unwrap();
}

#[test]
fn a_riskier_entry_today_brings_liquidation_sooner() {
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    borrow(&mut e, &u, MAX).unwrap();
    let l = liquidator(&mut e, 1_000);
    fall_to(&mut e, &[250_000, 200_000]);
    // At $0.20, $163.80 owed on $200 is 81.9%: under the 83.5% threshold the borrow read.
    assert_eq!(custom(liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, USD)), ERR_HEALTHY);
    // The keeper re-measures: a 30% maintenance margin, so a 70% threshold, and a 5% fee.
    let mut riskier = market_entry(50_000, 126_000, 5460);
    riskier.initial_margin_bps = 3500;
    riskier.maintenance_margin_bps = 3000;
    riskier.liquidation_fee_bps = 500;
    let mint = e.coll_mint;
    set_time(&mut e.svm, T0 + 60);
    write_feed(&mut e, &mint, &riskier);
    liquidate(&mut e, &l, &u.kp.pubkey(), &u.position, 80 * USD).unwrap();
    assert_eq!(balance(&e.svm, &l.coll), 420 * TOK); // $80 x 1.05 at $0.20
}

// ---- the live exit, from real pump AMM pools ----

const TOKEN_2022: Pubkey = solana_pubkey::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const PUMP: Pubkey = Pubkey::new_from_array(PUMP_AMM);

/// A mainnet pump AMM pool and its token vault, as read at slot 486132493 (tests/fixtures/).
struct RealPool {
    pool: Pubkey,
    vault: Pubkey,
    mint: Pubkey,
    pool_bytes: &'static [u8],
    vault_bytes: &'static [u8],
}

const CLAUDIA: RealPool = RealPool {
    pool: solana_pubkey::pubkey!("Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr"),
    vault: solana_pubkey::pubkey!("BrJJqWdyXtHHocPZuVwRdNSwJraNEc3VmGjguTpSGy5A"),
    mint: solana_pubkey::pubkey!("2j5SaS7xy776qCBpyPQbZjyQSAtKiFgrwjfErthnW2ZM"),
    pool_bytes: include_bytes!("fixtures/claudia_pool.bin"),
    vault_bytes: include_bytes!("fixtures/claudia_base_vault.bin"),
};
const TWO: RealPool = RealPool {
    pool: solana_pubkey::pubkey!("HdngvFTYVLFETcmv5ND3G3upH4yNR5r6NLyFUJtYD5mo"),
    vault: solana_pubkey::pubkey!("D7Q3y7gKbQd2F5wtbTLaGVRsUHprgiydGVZumkY83URt"),
    mint: solana_pubkey::pubkey!("7jHGjfwer6d7eMjvPuHJdxpRxsQk7TDZ7BxVyHEFpump"),
    pool_bytes: include_bytes!("fixtures/two_pool.bin"),
    vault_bytes: include_bytes!("fixtures/two_base_vault.bin"),
};
// CLAUDIA's base vault at that slot: 26,638,118.962556 tokens.
const CLAUDIA_X: u64 = 26_638_118_962_556;
// CLAUDIA on Sellable's board at 2026-12-22 23:50 UTC: $0.009579, exit $32,210, LTV 57.82%.
const CLAUDIA_PRICE: u64 = 9_579;

fn put_real(svm: &mut LiteSVM, p: &RealPool) {
    svm.set_account(p.pool, Account { lamports: 2_989_548, data: p.pool_bytes.to_vec(), owner: PUMP, executable: false, rent_epoch: 0 }).unwrap();
    svm.set_account(p.vault, Account { lamports: 2_074_080, data: p.vault_bytes.to_vec(), owner: TOKEN_2022, executable: false, rent_epoch: 0 }).unwrap();
}

fn pools_address(e: &Env) -> Pubkey {
    Pubkey::find_program_address(&[POOLS_SEED, e.market.as_ref()], &e.lend).0
}

fn set_pools_as(e: &mut Env, signer: &Keypair, pools: &[Pubkey]) -> Result<(), TransactionError> {
    let mut data = vec![8u8, pools.len() as u8];
    for p in pools {
        data.extend_from_slice(p.as_ref());
    }
    let i = Instruction::new_with_bytes(e.lend, &data, vec![
        AccountMeta::new(signer.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(pools_address(e), false),
        AccountMeta::new_readonly(SYSTEM, false),
    ]);
    send(&mut e.svm, i, signer)
}

fn set_pools(e: &mut Env, pools: &[Pubkey]) -> Result<(), TransactionError> {
    let a = e.authority.insecure_clone();
    set_pools_as(e, &a, pools)
}

/// Borrow with the pools account and (pool, vault) pairs after the usual seven accounts.
fn borrow_live(e: &mut Env, u: &User, atoms: u64, pools_acc: Pubkey, pairs: &[(Pubkey, Pubkey)]) -> Result<(), TransactionError> {
    let feed = feed_address(e, &e.coll_mint);
    let mut metas = vec![
        AccountMeta::new(u.kp.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(u.position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(e.loan_vault, false),
        AccountMeta::new(u.loan, false),
        AccountMeta::new_readonly(TOKEN, false),
        AccountMeta::new_readonly(pools_acc, false),
    ];
    for (p, v) in pairs {
        metas.push(AccountMeta::new_readonly(*p, false));
        metas.push(AccountMeta::new_readonly(*v, false));
    }
    let i = ix(e, 4, atoms, metas);
    send(&mut e.svm, i, &u.kp)
}

/// A CLAUDIA market whose feed allows more than the pool takes: a $1M cap, a $100K exit and
/// CLAUDIA's 57.82% LTV, with 20M tokens ($191,580) deposited and the board's price.
fn claudia_market() -> (Env, User) {
    let mut e = setup_at(market_entry(1_000_000, 100_000, 5782), Some(CLAUDIA.mint));
    put_real(&mut e.svm, &CLAUDIA);
    post_price(&mut e, CLAUDIA_PRICE, true).unwrap();
    let u = user(&mut e, 20_000_000);
    deposit(&mut e, &u, 20_000_000).unwrap();
    (e, u)
}

/// What the real CLAUDIA pool takes at 5% loss against a small sale, valued at the board's price.
fn claudia_live() -> u64 {
    value_e6(sellable_tokens(CLAUDIA_X, LIVE_LOSS_BPS), CLAUDIA_PRICE, 6)
}

#[test]
fn a_real_pool_caps_the_days_lending_below_the_feeds_exit() {
    let (mut e, u) = claudia_market();
    let live = claudia_live();
    // 26,638,118.962556 tokens · 5/95 = 1,402,006.261187 tokens; at $0.009579, $13,429.817975.
    assert_eq!(live, 13_429_817_975);
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let pair = [(CLAUDIA.pool, CLAUDIA.vault)];
    assert_eq!(custom(borrow_live(&mut e, &u, live + 1, pools, &pair)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, live - 1_000 * USD, pools, &pair).unwrap();
    // The day's lending so far counts: another $1,000 fits, a cent more does not.
    assert_eq!(custom(borrow_live(&mut e, &u, 1_000 * USD + 10_000, pools, &pair)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, 1_000 * USD, pools, &pair).unwrap();
    assert_eq!(debt(&e, &u), live);
}

#[test]
fn a_registered_market_needs_the_pools_in_every_borrow() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    // The seven accounts alone, as before pools were registered.
    assert_eq!(borrow(&mut e, &u, USD), Err(TransactionError::InstructionError(0, InstructionError::NotEnoughAccountKeys)));
    // The pools account without its pools.
    assert_eq!(borrow_live(&mut e, &u, USD, pools, &[]), Err(TransactionError::InstructionError(0, InstructionError::NotEnoughAccountKeys)));
    // Another real pool (TWO's, a genuine pump AMM pool of another token) in place of CLAUDIA's.
    put_real(&mut e.svm, &TWO);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &[(TWO.pool, TWO.vault)])), ERR_BAD_ACCOUNT);
    // CLAUDIA's pool with another vault: TWO's, or the market's own collateral vault.
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &[(CLAUDIA.pool, TWO.vault)])), ERR_BAD_ACCOUNT);
    let cv = e.coll_vault;
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &[(CLAUDIA.pool, cv)])), ERR_BAD_ACCOUNT);
    // A pools account copied to another address, or one owned by another program.
    let real = e.svm.get_account(&pools).unwrap();
    let copy = Pubkey::new_unique();
    e.svm.set_account(copy, real.clone()).unwrap();
    assert_eq!(borrow_live(&mut e, &u, USD, copy, &[(CLAUDIA.pool, CLAUDIA.vault)]), Err(TransactionError::InstructionError(0, InstructionError::InvalidSeeds)));
    let mut foreign = real.clone();
    foreign.owner = Pubkey::new_unique();
    let f = Pubkey::new_unique();
    e.svm.set_account(f, foreign).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, USD, f, &[(CLAUDIA.pool, CLAUDIA.vault)])), ERR_BAD_ACCOUNT);
    // The genuine accounts go through.
    borrow_live(&mut e, &u, USD, pools, &[(CLAUDIA.pool, CLAUDIA.vault)]).unwrap();
}

#[test]
fn each_check_on_the_pool_and_its_vault_refuses_on_its_own() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let pair = [(CLAUDIA.pool, CLAUDIA.vault)];
    let pool0 = e.svm.get_account(&CLAUDIA.pool).unwrap();
    let vault0 = e.svm.get_account(&CLAUDIA.vault).unwrap();
    let pool_with = |f: &dyn Fn(&mut Account)| { let mut a = pool0.clone(); f(&mut a); a };
    let vault_with = |f: &dyn Fn(&mut Account)| { let mut a = vault0.clone(); f(&mut a); a };
    let bad_pools = [
        pool_with(&|a| a.owner = Pubkey::new_unique()),            // not the pump AMM's
        pool_with(&|a| a.data[0] ^= 1),                           // not a Pool
        pool_with(&|a| a.data[50] ^= 1),                          // another base mint
        pool_with(&|a| a.data[80] ^= 1),                          // a quote that is not SOL/USDC/USDT
        pool_with(&|a| a.data[145] ^= 1),                         // another base vault
        pool_with(&|a| a.data.truncate(200)),                     // short
    ];
    for (i, p) in bad_pools.into_iter().enumerate() {
        e.svm.set_account(CLAUDIA.pool, p).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &pair)), ERR_BAD_ACCOUNT, "pool case {i}");
    }
    e.svm.set_account(CLAUDIA.pool, pool0.clone()).unwrap();
    let bad_vaults = [
        vault_with(&|a| a.owner = Pubkey::new_unique()),           // not a token program's
        vault_with(&|a| a.data[3] ^= 1),                          // another mint
        vault_with(&|a| a.data[40] ^= 1),                         // not owned by the pool
        vault_with(&|a| a.data[108] = 0),                         // uninitialized
        vault_with(&|a| a.data.truncate(160)),                    // short
    ];
    for (i, v) in bad_vaults.into_iter().enumerate() {
        e.svm.set_account(CLAUDIA.vault, v).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &pair)), ERR_BAD_ACCOUNT, "vault case {i}");
    }
    // A frozen vault sells nothing: no new loan, but it is the pool's real vault.
    e.svm.set_account(CLAUDIA.vault, vault_with(&|a| a.data[108] = 2)).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &pair)), ERR_OVER_LIVE);
    e.svm.set_account(CLAUDIA.vault, vault0).unwrap();
    borrow_live(&mut e, &u, USD, pools, &pair).unwrap();
}

#[test]
fn liquidity_pulled_between_the_keepers_writes_stops_lending_at_once_and_only_while_it_lasts() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let pair = [(CLAUDIA.pool, CLAUDIA.vault)];
    borrow_live(&mut e, &u, 1_000 * USD, pools, &pair).unwrap();
    // The pool loses 95% of its tokens (an LP pulls out): the feed, written an hour ago, still
    // allows $100K a day, but the pool now takes $671; with $1,000 lent today, nothing more.
    let mut v = e.svm.get_account(&CLAUDIA.vault).unwrap();
    let full = v.clone();
    v.data[64..72].copy_from_slice(&(CLAUDIA_X / 20).to_le_bytes());
    e.svm.set_account(CLAUDIA.vault, v).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &pair)), ERR_OVER_LIVE);
    // Liquidity back: lending resumes at once, the day's limit stored in the market untouched.
    e.svm.set_account(CLAUDIA.vault, full).unwrap();
    borrow_live(&mut e, &u, 1_000 * USD, pools, &pair).unwrap();
    // Repaying never reads the pools.
    repay(&mut e, &u, 2_000 * USD).unwrap();
}

#[test]
fn a_deeper_pool_than_the_feed_lends_no_more_than_the_feed() {
    // The feed's exit ($5,000) under the pool's $13,429: the feed's daily limit holds.
    let mut e = setup_at(market_entry(1_000_000, 5_000, 5782), Some(CLAUDIA.mint));
    put_real(&mut e.svm, &CLAUDIA);
    post_price(&mut e, CLAUDIA_PRICE, true).unwrap();
    let u = user(&mut e, 20_000_000);
    deposit(&mut e, &u, 20_000_000).unwrap();
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let pair = [(CLAUDIA.pool, CLAUDIA.vault)];
    assert_eq!(custom(borrow_live(&mut e, &u, 5_000 * USD + 1, pools, &pair)), ERR_OVER_DAILY);
    borrow_live(&mut e, &u, 5_000 * USD, pools, &pair).unwrap();
}

#[test]
fn two_pools_add_up_in_their_registered_order() {
    let (mut e, u) = claudia_market();
    // A second CLAUDIA pool: the real pool's bytes at another address, pointing at its own vault
    // holding half as many tokens.
    let (p2, v2) = (Pubkey::new_unique(), Pubkey::new_unique());
    let mut pool = e.svm.get_account(&CLAUDIA.pool).unwrap();
    pool.data[139..171].copy_from_slice(v2.as_ref());
    e.svm.set_account(p2, pool).unwrap();
    let mut vault = e.svm.get_account(&CLAUDIA.vault).unwrap();
    vault.data[32..64].copy_from_slice(p2.as_ref());
    vault.data[64..72].copy_from_slice(&(CLAUDIA_X / 2).to_le_bytes());
    e.svm.set_account(v2, vault).unwrap();
    set_pools(&mut e, &[CLAUDIA.pool, p2]).unwrap();
    let pools = pools_address(&e);
    let both = [(CLAUDIA.pool, CLAUDIA.vault), (p2, v2)];
    let live = value_e6(sellable_tokens(CLAUDIA_X, LIVE_LOSS_BPS) + sellable_tokens(CLAUDIA_X / 2, LIVE_LOSS_BPS), CLAUDIA_PRICE, 6);
    assert_eq!(custom(borrow_live(&mut e, &u, live + 1, pools, &both)), ERR_OVER_LIVE);
    // Out of order, or the first pool given twice: refused.
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &[(p2, v2), (CLAUDIA.pool, CLAUDIA.vault)])), ERR_BAD_ACCOUNT);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &[(CLAUDIA.pool, CLAUDIA.vault), (CLAUDIA.pool, CLAUDIA.vault)])), ERR_BAD_ACCOUNT);
    borrow_live(&mut e, &u, live, pools, &both).unwrap();
}

#[test]
fn only_the_authority_registers_distinct_pools() {
    let (mut e, _u) = claudia_market();
    let s = Keypair::new();
    e.svm.airdrop(&s.pubkey(), 1_000_000_000).unwrap();
    assert_eq!(set_pools_as(&mut e, &s, &[CLAUDIA.pool]), Err(TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)));
    assert_eq!(set_pools(&mut e, &[CLAUDIA.pool, CLAUDIA.pool]), Err(TransactionError::InstructionError(0, InstructionError::InvalidInstructionData)));
    assert_eq!(set_pools(&mut e, &[]), Err(TransactionError::InstructionError(0, InstructionError::InvalidInstructionData)));
    let five: Vec<Pubkey> = (0..5).map(|_| Pubkey::new_unique()).collect();
    assert_eq!(set_pools(&mut e, &five), Err(TransactionError::InstructionError(0, InstructionError::InvalidInstructionData)));
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    // Registering again replaces the list.
    set_pools(&mut e, &[TWO.pool]).unwrap();
    let d = e.svm.get_account(&pools_address(&e)).unwrap().data;
    assert_eq!(&d[48..80], TWO.pool.as_ref());
    assert_eq!(d[10], 1);
}

#[test]
fn a_market_reading_another_tokens_entry_cannot_register_pools() {
    // The devnet set-up: a test mint reading a mainnet token's entry. Its pools would trade the
    // entry's token, not the collateral, so they are refused.
    let mut e = setup(market_entry(50_000, 126_000, 5460));
    let other = Pubkey::new_unique();
    let mut d = e.svm.get_account(&e.market).unwrap();
    d.data[144..176].copy_from_slice(other.as_ref()); // feed mint
    e.svm.set_account(e.market, d).unwrap();
    assert_eq!(custom(set_pools(&mut e, &[CLAUDIA.pool])), ERR_BAD_ACCOUNT);
}

#[test]
fn counting_the_pools_costs_a_few_thousand_compute_units() {
    let (mut e, u) = claudia_market();
    let cu = |e: &mut Env, i: Instruction, kp: &Keypair| {
        e.svm.expire_blockhash();
        let tx = Transaction::new(&[kp], Message::new(&[i], Some(&kp.pubkey())), e.svm.latest_blockhash());
        e.svm.send_transaction(tx).unwrap().compute_units_consumed
    };
    let feed = feed_address(&e, &e.coll_mint);
    let base = vec![
        AccountMeta::new(u.kp.pubkey(), true),
        AccountMeta::new(e.market, false),
        AccountMeta::new(u.position, false),
        AccountMeta::new_readonly(feed, false),
        AccountMeta::new(e.loan_vault, false),
        AccountMeta::new(u.loan, false),
        AccountMeta::new_readonly(TOKEN, false),
    ];
    let i = ix(&e, 4, USD, base.clone());
    let kp = u.kp.insecure_clone();
    let without = cu(&mut e, i, &kp);
    set_pools(&mut e, &[CLAUDIA.pool]).unwrap();
    let mut metas = base;
    metas.push(AccountMeta::new_readonly(pools_address(&e), false));
    metas.push(AccountMeta::new_readonly(CLAUDIA.pool, false));
    metas.push(AccountMeta::new_readonly(CLAUDIA.vault, false));
    let i = ix(&e, 4, USD, metas);
    let with = cu(&mut e, i, &kp);
    println!("borrow: {without} CU without pools, {with} CU with one pool");
    assert!(with < without + 10_000, "{without} -> {with}");
}
