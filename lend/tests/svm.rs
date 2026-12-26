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
    /// The collateral's token program: TOKEN, or TOKEN_2022 for a Token-2022 mint.
    coll_program: Pubkey,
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
    // The amount at 64, in a classic account and a Token-2022 one alike.
    u64::from_le_bytes(svm.get_account(k).unwrap().data[64..72].try_into().unwrap())
}

fn send(svm: &mut LiteSVM, ix: Instruction, signer: &Keypair) -> Result<(), TransactionError> {
    svm.expire_blockhash();
    let tx = Transaction::new(&[signer], Message::new(&[ix], Some(&signer.pubkey())), svm.latest_blockhash());
    svm.send_transaction(tx).map(|_| ()).map_err(|e| { if std::env::var("LEND_LOGS").is_ok() { eprintln!("{:#?}", e.meta.logs); } e.err })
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
    setup_with(entry, coll_mint, None)
}

/// A Token-2022 account: the classic 165 bytes, its type byte (2) and an ImmutableOwner extension,
/// as an associated token account has.
fn put_t22_token(svm: &mut LiteSVM, mint: &Pubkey, owner: &Pubkey, amount: u64) -> Pubkey {
    let k = Pubkey::new_unique();
    let mut data = vec![0u8; TokenAccount::LEN];
    TokenAccount { mint: *mint, owner: *owner, amount, delegate: None.into(), state: AccountState::Initialized, is_native: None.into(), delegated_amount: 0, close_authority: None.into() }.pack_into_slice(&mut data);
    data.extend_from_slice(&[2, 7, 0, 0, 0]);
    svm.set_account(k, Account { lamports: 1_000_000_000, data, owner: TOKEN_2022, executable: false, rent_epoch: 0 }).unwrap();
    k
}

fn put_coll_token(e: &mut Env, owner: &Pubkey, amount: u64) -> Pubkey {
    let mint = e.coll_mint;
    if e.coll_program == TOKEN_2022 { put_t22_token(&mut e.svm, &mint, owner, amount) } else { put_token(&mut e.svm, &mint, owner, amount) }
}

/// `t22_mint`: the bytes of a Token-2022 mint (a mainnet one, tests/fixtures/) put at `coll_mint`.
fn setup_with(entry: Entry, coll_mint: Option<Pubkey>, t22_mint: Option<&[u8]>) -> Env {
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
    let coll_mint = match (coll_mint, t22_mint) {
        (Some(k), Some(bytes)) => {
            svm.set_account(k, Account { lamports: 1_000_000_000, data: bytes.to_vec(), owner: TOKEN_2022, executable: false, rent_epoch: 0 }).unwrap();
            k
        }
        (Some(k), None) => {
            let mut data = vec![0u8; Mint::LEN];
            Mint { mint_authority: None.into(), supply: u64::MAX / 2, decimals: 6, is_initialized: true, freeze_authority: None.into() }.pack_into_slice(&mut data);
            svm.set_account(k, Account { lamports: 1_000_000_000, data, owner: TOKEN, executable: false, rent_epoch: 0 }).unwrap();
            k
        }
        (None, _) => put_mint(&mut svm, 6),
    };
    let loan_mint = put_mint(&mut svm, 6);
    let market = Pubkey::find_program_address(&[MARKET_SEED, authority.pubkey().as_ref(), coll_mint.as_ref()], &lend).0;
    let coll_vault = if t22_mint.is_some() { put_t22_token(&mut svm, &coll_mint, &market, 0) } else { put_token(&mut svm, &coll_mint, &market, 0) };
    let loan_vault = put_token(&mut svm, &loan_mint, &market, 1_000_000 * USD);
    let coll_program = if t22_mint.is_some() { TOKEN_2022 } else { TOKEN };
    let mut e = Env { svm, lend, feed_program, authority, keeper, coll_mint, loan_mint, market, coll_vault, loan_vault, coll_program };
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
    let coll = put_coll_token(e, &kp.pubkey(), tokens * TOK);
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
        AccountMeta::new_readonly(e.coll_program, false),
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
        AccountMeta::new_readonly(e.coll_program, false),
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
        AccountMeta::new_readonly(e.coll_program, false), // the collateral's (the same, or Token-2022)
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

// ---- the live exit, from real pump AMM pools and DLMM pairs ----

const TOKEN_2022: Pubkey = solana_pubkey::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");
const PUMP: Pubkey = Pubkey::new_from_array(PUMP_AMM);
/// CLAUDIA's mint on mainnet (Token-2022: MetadataPointer and TokenMetadata), slot 486208644.
const CLAUDIA_MINT: &[u8] = include_bytes!("fixtures/claudia_mint.bin");
/// ZOGE's mint on mainnet (Token-2022 with a TransferFeeConfig), slot 486208644.
const ZOGE_MINT: &[u8] = include_bytes!("fixtures/zoge_mint.bin");
const METEORA: Pubkey = Pubkey::new_from_array(DLMM);
const RAYDIUM: Pubkey = Pubkey::new_from_array(CLMM);

/// A mainnet pump AMM pool with its vaults, as read at slot 486132493 (tests/fixtures/).
struct RealPool {
    pool: Pubkey,
    vault: Pubkey,
    quote_vault: Pubkey,
    mint: Pubkey,
    pool_bytes: &'static [u8],
    vault_bytes: &'static [u8],
    quote_bytes: &'static [u8],
}

const CLAUDIA: RealPool = RealPool {
    pool: solana_pubkey::pubkey!("Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr"),
    vault: solana_pubkey::pubkey!("BrJJqWdyXtHHocPZuVwRdNSwJraNEc3VmGjguTpSGy5A"),
    quote_vault: solana_pubkey::pubkey!("9z96dHZQS2UYNxfdFTfcgL9C5K33JSPB7F8VYAgqeiTN"),
    mint: solana_pubkey::pubkey!("2j5SaS7xy776qCBpyPQbZjyQSAtKiFgrwjfErthnW2ZM"),
    pool_bytes: include_bytes!("fixtures/claudia_pool.bin"),
    vault_bytes: include_bytes!("fixtures/claudia_base_vault.bin"),
    quote_bytes: include_bytes!("fixtures/claudia_quote_vault.bin"),
};
const TWO: RealPool = RealPool {
    pool: solana_pubkey::pubkey!("HdngvFTYVLFETcmv5ND3G3upH4yNR5r6NLyFUJtYD5mo"),
    vault: solana_pubkey::pubkey!("D7Q3y7gKbQd2F5wtbTLaGVRsUHprgiydGVZumkY83URt"),
    quote_vault: solana_pubkey::pubkey!("F5spjBNLpjU33DGcbvFSFmwJ5zGUwDvoqtn12dmMVNex"),
    mint: solana_pubkey::pubkey!("7jHGjfwer6d7eMjvPuHJdxpRxsQk7TDZ7BxVyHEFpump"),
    pool_bytes: include_bytes!("fixtures/two_pool.bin"),
    vault_bytes: include_bytes!("fixtures/two_base_vault.bin"),
    quote_bytes: include_bytes!("fixtures/two_quote_vault.bin"),
};
// CLAUDIA's base vault at that slot: 26,638,118.962556 tokens.
const CLAUDIA_X: u64 = 26_638_118_962_556;
// CLAUDIA on Sellable's board at 2026-12-22 23:50 UTC: $0.009579, exit $32,210, LTV 57.82%.
const CLAUDIA_PRICE: u64 = 9_579;

fn put_real(svm: &mut LiteSVM, p: &RealPool) {
    svm.set_account(p.pool, Account { lamports: 2_989_548, data: p.pool_bytes.to_vec(), owner: PUMP, executable: false, rent_epoch: 0 }).unwrap();
    svm.set_account(p.vault, Account { lamports: 2_074_080, data: p.vault_bytes.to_vec(), owner: TOKEN_2022, executable: false, rent_epoch: 0 }).unwrap();
    svm.set_account(p.quote_vault, Account { lamports: 2_039_280, data: p.quote_bytes.to_vec(), owner: TOKEN, executable: false, rent_epoch: 0 }).unwrap();
}

fn pump_accounts(p: &RealPool) -> Vec<Pubkey> {
    vec![p.pool, p.vault, p.quote_vault]
}

fn pools_address(e: &Env) -> Pubkey {
    Pubkey::find_program_address(&[POOLS_SEED, e.market.as_ref()], &e.lend).0
}

fn set_pools_as(e: &mut Env, signer: &Keypair, pump_fee_bps: u16, pools: &[Pubkey]) -> Result<(), TransactionError> {
    let mut data = vec![8u8];
    data.extend_from_slice(&pump_fee_bps.to_le_bytes());
    data.push(pools.len() as u8);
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

fn set_pools(e: &mut Env, pump_fee_bps: u16, pools: &[Pubkey]) -> Result<(), TransactionError> {
    let a = e.authority.insecure_clone();
    set_pools_as(e, &a, pump_fee_bps, pools)
}

fn borrow_metas(e: &Env, u: &User, pools_acc: Pubkey, extra: &[Pubkey]) -> Vec<AccountMeta> {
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
    metas.extend(extra.iter().map(|k| AccountMeta::new_readonly(*k, false)));
    metas
}

/// Pyth's SOL/USD account (tests/fixtures/pyth_sol_usd.bin, mainnet slot 486371487) with its price
/// set to `usd_e8` (exponent -8) and published at `unix`.
const PYTH_SOL: Pubkey = solana_pubkey::pubkey!("7UVimffxr9ow1uXYxsr4LHAcV58mLzhmwaeKvJ1pjLiE");
/// The SOL price at which CLAUDIA's pump pool (tests/fixtures/) is worth its posted price, $0.009579.
const SOL_E8: i64 = 6_926_000_000;
fn put_pyth(svm: &mut LiteSVM, usd_e8: i64, unix: i64) {
    put_pyth_at(svm, PYTH_SOL, usd_e8, unix);
}
fn put_pyth_at(svm: &mut LiteSVM, k: Pubkey, usd_e8: i64, unix: i64) {
    let mut d = include_bytes!("fixtures/pyth_sol_usd.bin").to_vec();
    d[73..81].copy_from_slice(&usd_e8.to_le_bytes());
    d[89..93].copy_from_slice(&(-8i32).to_le_bytes());
    d[93..101].copy_from_slice(&unix.to_le_bytes());
    svm.set_account(k, Account { lamports: 1_000_000_000, data: d, owner: Pubkey::new_from_array(PYTH_RECEIVER), executable: false, rent_epoch: 0 }).unwrap();
}


/// Borrow with the pools account and each pool's accounts after the usual seven.
/// A borrow over pools, with Pyth's SOL/USD account after the pools' (read when they are quoted in
/// SOL), published now.
fn borrow_live(e: &mut Env, u: &User, atoms: u64, pools_acc: Pubkey, extra: &[Pubkey]) -> Result<(), TransactionError> {
    let mut acc = extra.to_vec();
    acc.push(PYTH_SOL);
    borrow_live_as_given(e, u, atoms, pools_acc, &acc)
}

/// The same with exactly the accounts given after the pools account.
fn borrow_live_as_given(e: &mut Env, u: &User, atoms: u64, pools_acc: Pubkey, extra: &[Pubkey]) -> Result<(), TransactionError> {
    // PYTH_SOL published now, at the price a test set (SOL_E8 if none).
    let now = e.svm.get_sysvar::<Clock>().unix_timestamp;
    match e.svm.get_account(&PYTH_SOL) {
        Some(a) if a.owner == Pubkey::new_from_array(PYTH_RECEIVER) => put_pyth(&mut e.svm, i64::from_le_bytes(a.data[73..81].try_into().unwrap()), now),
        Some(_) => {}
        None => put_pyth(&mut e.svm, SOL_E8, now),
    }
    let i = ix(e, 4, atoms, borrow_metas(e, u, pools_acc, extra));
    e.svm.expire_blockhash();
    let tx = Transaction::new(&[&u.kp], Message::new(&[cu_limit(LIVE_CU), i], Some(&u.kp.pubkey())), e.svm.latest_blockhash());
    e.svm.send_transaction(tx).map(|m| { if std::env::var("LEND_CU").is_ok() { eprintln!("borrow: {} CU", m.compute_units_consumed); } }).map_err(|e| {
        if std::env::var("LEND_LOGS").is_ok() { eprintln!("{:#?}", e.meta.logs); }
        // The compute budget instruction comes first: the borrow is the second.
        match e.err { TransactionError::InstructionError(1, x) => TransactionError::InstructionError(0, x), x => x }
    })
}

/// The compute units a borrow over registered pools asks for.
const LIVE_CU: u32 = 1_400_000;

fn cu_limit(units: u32) -> Instruction {
    let mut data = vec![2u8];
    data.extend(units.to_le_bytes());
    Instruction { program_id: solana_pubkey::pubkey!("ComputeBudget111111111111111111111111111111"), accounts: vec![], data }
}

/// A CLAUDIA market whose feed allows more than the pools take: a $1M cap, a $100K exit and
/// CLAUDIA's 57.82% LTV, with 20M tokens ($191,580) deposited and the board's price.
fn claudia_market() -> (Env, User) {
    let mut e = setup_with(market_entry(1_000_000, 100_000, 5782), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    put_real(&mut e.svm, &CLAUDIA);
    post_price(&mut e, CLAUDIA_PRICE, true).unwrap();
    let u = user(&mut e, 20_000_000);
    deposit(&mut e, &u, 20_000_000).unwrap();
    (e, u)
}

/// What CLAUDIA's pump AMM pool alone takes at 5% loss against its own price, at the board's
/// price, with no fee: x·5/95, the model's reserve rule (tests/fixtures/README.md).
const CLAUDIA_PUMP_LIVE: u64 = 13_429_817_975; // 1,402,006.261187 tokens at $0.009579

#[test]
fn a_real_pool_caps_the_days_lending_below_the_feeds_exit() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 0, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let acc = pump_accounts(&CLAUDIA);
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_PUMP_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, CLAUDIA_PUMP_LIVE - 1_000 * USD, pools, &acc).unwrap();
    // The day's lending so far counts: another $1,000 fits, a cent more does not.
    assert_eq!(custom(borrow_live(&mut e, &u, 1_000 * USD + 10_000, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, 1_000 * USD, pools, &acc).unwrap();
    assert_eq!(debt(&e, &u), CLAUDIA_PUMP_LIVE);
}

#[test]
fn a_pump_pools_fee_lowers_what_it_takes() {
    // With a 1% fee: y_eff·0.99/k − x = 1,121,605.008945 tokens, $10,743.854380.
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 100, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let acc = pump_accounts(&CLAUDIA);
    assert_eq!(custom(borrow_live(&mut e, &u, 10_743_854_381, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, 10_743_854_380, pools, &acc).unwrap();
}

#[test]
fn a_registered_market_needs_the_pools_in_every_borrow() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 0, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let nek = Err(TransactionError::InstructionError(0, InstructionError::NotEnoughAccountKeys));
    // The seven accounts alone, as before pools were registered; the pools account alone; the
    // pool without its quote vault.
    assert_eq!(borrow(&mut e, &u, USD), nek);
    assert_eq!(borrow_live_as_given(&mut e, &u, USD, pools, &[]), nek);
    assert_eq!(borrow_live_as_given(&mut e, &u, USD, pools, &[CLAUDIA.pool, CLAUDIA.vault]), nek);
    // All the pool's accounts but not Pyth's SOL/USD after them (the pool is quoted in SOL).
    assert_eq!(borrow_live_as_given(&mut e, &u, USD, pools, &pump_accounts(&CLAUDIA)), nek);
    // Another real pool (TWO's, a genuine pump AMM pool of another token) in place of CLAUDIA's.
    put_real(&mut e.svm, &TWO);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &pump_accounts(&TWO))), ERR_BAD_ACCOUNT);
    // CLAUDIA's pool with other vaults: TWO's, the market's own, or the two swapped.
    for acc in [
        vec![CLAUDIA.pool, TWO.vault, CLAUDIA.quote_vault],
        vec![CLAUDIA.pool, CLAUDIA.vault, TWO.quote_vault],
        vec![CLAUDIA.pool, e.coll_vault, CLAUDIA.quote_vault],
        vec![CLAUDIA.pool, CLAUDIA.quote_vault, CLAUDIA.vault],
    ] {
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT);
    }
    // A pools account copied to another address, or one owned by another program.
    let real = e.svm.get_account(&pools).unwrap();
    let copy = Pubkey::new_unique();
    e.svm.set_account(copy, real.clone()).unwrap();
    assert_eq!(borrow_live(&mut e, &u, USD, copy, &pump_accounts(&CLAUDIA)), Err(TransactionError::InstructionError(0, InstructionError::InvalidSeeds)));
    let mut foreign = real.clone();
    foreign.owner = Pubkey::new_unique();
    let f = Pubkey::new_unique();
    e.svm.set_account(f, foreign).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, USD, f, &pump_accounts(&CLAUDIA))), ERR_BAD_ACCOUNT);
    // The genuine accounts go through.
    borrow_live(&mut e, &u, USD, pools, &pump_accounts(&CLAUDIA)).unwrap();
}

#[test]
fn each_check_on_the_pump_pool_and_its_vaults_refuses_on_its_own() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 0, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let acc = pump_accounts(&CLAUDIA);
    let pool0 = e.svm.get_account(&CLAUDIA.pool).unwrap();
    let vault0 = e.svm.get_account(&CLAUDIA.vault).unwrap();
    let quote0 = e.svm.get_account(&CLAUDIA.quote_vault).unwrap();
    let with = |a0: &Account, f: &dyn Fn(&mut Account)| { let mut a = a0.clone(); f(&mut a); a };
    let bad_pools = [
        with(&pool0, &|a| a.owner = Pubkey::new_unique()),  // neither pump AMM's nor DLMM's
        with(&pool0, &|a| a.data[0] ^= 1),                 // not a Pool
        with(&pool0, &|a| a.data[50] ^= 1),                // another base mint
        with(&pool0, &|a| a.data[80] ^= 1),                // another quote mint
        with(&pool0, &|a| a.data[145] ^= 1),               // another base vault
        with(&pool0, &|a| a.data[175] ^= 1),               // another quote vault
        with(&pool0, &|a| a.data.truncate(200)),           // short
    ];
    for (i, p) in bad_pools.into_iter().enumerate() {
        e.svm.set_account(CLAUDIA.pool, p).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT, "pool case {i}");
    }
    e.svm.set_account(CLAUDIA.pool, pool0.clone()).unwrap();
    for (key, a0) in [(CLAUDIA.vault, &vault0), (CLAUDIA.quote_vault, &quote0)] {
        let bad = [
            with(a0, &|a| a.owner = Pubkey::new_unique()),  // not a token program's
            with(a0, &|a| a.data[3] ^= 1),                 // another mint
            with(a0, &|a| a.data[40] ^= 1),                // not owned by the pool
            with(a0, &|a| a.data[108] = 0),                // uninitialized
            with(a0, &|a| a.data.truncate(160)),           // short
        ];
        for (i, v) in bad.into_iter().enumerate() {
            e.svm.set_account(key, v).unwrap();
            assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT, "vault {key} case {i}");
        }
        // A frozen vault sells nothing: no new loan.
        e.svm.set_account(key, with(a0, &|a| a.data[108] = 2)).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_OVER_LIVE);
        e.svm.set_account(key, a0.clone()).unwrap();
    }
    borrow_live(&mut e, &u, USD, pools, &acc).unwrap();
}

#[test]
fn liquidity_pulled_between_the_keepers_writes_stops_lending_at_once_and_only_while_it_lasts() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 0, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let acc = pump_accounts(&CLAUDIA);
    borrow_live(&mut e, &u, 1_000 * USD, pools, &acc).unwrap();
    // The pool loses 95% of both sides (an LP pulls out): the feed, written an hour ago, still
    // allows $100K a day, but the pool now takes $671; with $1,000 lent today, nothing more.
    let (v0, q0) = (e.svm.get_account(&CLAUDIA.vault).unwrap(), e.svm.get_account(&CLAUDIA.quote_vault).unwrap());
    let (mut v, mut q) = (v0.clone(), q0.clone());
    v.data[64..72].copy_from_slice(&(CLAUDIA_X / 20).to_le_bytes());
    let y = u64::from_le_bytes(q0.data[64..72].try_into().unwrap());
    q.data[64..72].copy_from_slice(&(y / 20).to_le_bytes());
    e.svm.set_account(CLAUDIA.vault, v).unwrap();
    e.svm.set_account(CLAUDIA.quote_vault, q).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_OVER_LIVE);
    // Liquidity back: lending resumes at once, the day's limit stored in the market untouched.
    e.svm.set_account(CLAUDIA.vault, v0).unwrap();
    e.svm.set_account(CLAUDIA.quote_vault, q0).unwrap();
    borrow_live(&mut e, &u, 1_000 * USD, pools, &acc).unwrap();
    // Repaying never reads the pools.
    repay(&mut e, &u, 2_000 * USD).unwrap();
}

#[test]
fn a_deeper_pool_than_the_feed_lends_no_more_than_the_feed() {
    // The feed's exit ($5,000) under the pool's $13,429: the feed's daily limit holds.
    let mut e = setup_with(market_entry(1_000_000, 5_000, 5782), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    put_real(&mut e.svm, &CLAUDIA);
    post_price(&mut e, CLAUDIA_PRICE, true).unwrap();
    let u = user(&mut e, 20_000_000);
    deposit(&mut e, &u, 20_000_000).unwrap();
    set_pools(&mut e, 0, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let acc = pump_accounts(&CLAUDIA);
    assert_eq!(custom(borrow_live(&mut e, &u, 5_000 * USD + 1, pools, &acc)), ERR_OVER_DAILY);
    borrow_live(&mut e, &u, 5_000 * USD, pools, &acc).unwrap();
}

#[test]
fn only_the_authority_registers_distinct_pools() {
    let (mut e, _u) = claudia_market();
    let s = Keypair::new();
    e.svm.airdrop(&s.pubkey(), 1_000_000_000).unwrap();
    let bad = Err(TransactionError::InstructionError(0, InstructionError::InvalidInstructionData));
    assert_eq!(set_pools_as(&mut e, &s, 0, &[CLAUDIA.pool]), Err(TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature)));
    assert_eq!(set_pools(&mut e, 0, &[CLAUDIA.pool, CLAUDIA.pool]), bad);
    assert_eq!(set_pools(&mut e, 0, &[]), bad);
    assert_eq!(set_pools(&mut e, 10_000, &[CLAUDIA.pool]), bad);
    let seven: Vec<Pubkey> = (0..7).map(|_| Pubkey::new_unique()).collect();
    assert_eq!(set_pools(&mut e, 0, &seven), bad);
    set_pools(&mut e, 0, &[CLAUDIA.pool]).unwrap();
    // Registering again replaces the list.
    set_pools(&mut e, 25, &[TWO.pool]).unwrap();
    let d = e.svm.get_account(&pools_address(&e)).unwrap().data;
    assert_eq!(&d[48..80], TWO.pool.as_ref());
    assert_eq!(d[10], 1);
    assert_eq!(u16::from_le_bytes([d[12], d[13]]), 25);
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
    assert_eq!(custom(set_pools(&mut e, 0, &[CLAUDIA.pool])), ERR_BAD_ACCOUNT);
}

// ---- CLAUDIA's pump AMM pool and three DLMM pairs, read together at slot 486141941 ----

struct Snapshot {
    pump: [Pubkey; 3],
    /// (pair, its x and y reserves, its bin arrays)
    pairs: Vec<(Pubkey, [Pubkey; 2], Vec<Pubkey>)>,
    /// The Raydium CLMM pool, its config and two vaults, and its tick arrays: the one holding the
    /// price (start 14400), then the one below it (7200, behind the sale: never read).
    clmm: [Pubkey; 4],
    ticks: [Pubkey; 2],
}

fn key(s: &str) -> Pubkey {
    s.parse().unwrap()
}

/// Loads tests/fixtures/claudia_all into the SVM (pool and vaults, pairs and bin arrays).
fn put_snapshot(svm: &mut LiteSVM) -> Snapshot {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/claudia_all");
    let put = |svm: &mut LiteSVM, k: &str, owner: Pubkey| {
        let data = std::fs::read(format!("{dir}/{k}.bin")).unwrap();
        svm.set_account(key(k), Account { lamports: 1_000_000_000, data, owner, executable: false, rent_epoch: 0 }).unwrap();
    };
    let pump = ["Fe7bpDYCs74GqiCUF14HwgUMToPKV1d9mDYVX5BTohFr", "BrJJqWdyXtHHocPZuVwRdNSwJraNEc3VmGjguTpSGy5A", "9z96dHZQS2UYNxfdFTfcgL9C5K33JSPB7F8VYAgqeiTN"];
    put(svm, pump[0], PUMP);
    put(svm, pump[1], TOKEN_2022);
    put(svm, pump[2], TOKEN);
    let pairs: [(&str, [&str; 2], &[&str]); 3] = [
        ("4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116", ["9pftc4BgA3sGp7B6RMZX8PXqhbG7b7fFEwoV4zUCY52s", "F9GhaHpcCTTXVBWrkAB14AA4DxtU6MturL4sZCbdM2Xk"], &["3dnpvXcNXNzeixvZz8HBywApo7zYgkMb24BAEXw9kFwp", "3tJQ4oGY8ngtsvKydUgZQSbKobfTt2NsezmNFTttTWeR", "24NdCaZiXHkvU3oQqX19m4Sr4PhDTwqy4phUGtYw6wg6", "79GFoRtjL4WHif3vPdr7hfBZVyQUpv8LTGvVXpE8ceyH", "2RfKkQvVH5f55E8yDs1PbJwvq1QCJyQFfjmR7j3J3W5L", "As3xGnVQGi8qgjpFxTeCHeB8JmwWrTCKHrzpZ1iDSYsv"]),
        ("GvR6ZGhxFrh2MDdzX2wLtEhCwaFKZPCRE1e2Hn4gFhtr", ["2pr34g1xTeQhfkd7955kMjYGMNFqaZ5mqw66jW2kTnxu", "AiiTyzbNSSSHzLidtzUcFCu549KuLAS2rNfHAnmxWbnH"], &["FadRFePGxuRebfTQRhWAZyz5NgwV8ERotBzpfzGgyY6a", "35HnCytHyijHU69PtPxXpHyFTfPM6pwSCMoHqw9362B6", "DtVrwAs65ZCQw8aF2vXVjx3T65EaKLrt8XTMZzojz1mB", "6QnHGWcZBsVoohqMBPKpKigh7GVMHhj2Autv2uYYH8cC", "2yRFvUQgG1N7XrR9KZxoYYQR1dKuJD15X4XWWhSY5gaS", "8gSazocaznx5tyhV5RFESkmbCZxccda3c1ioC3LbRFeY"]),
        ("7zEvbdNAVVCok2o37XGzo49Ub2rZfyaGy1xYV9F5rt47", ["DmaVxcufsWGjNHCWecqsk2uLd1UYakSTMEzXeLbRm7nG", "ACPcWbscdosn48o5dXUHX7vSrPFXZh4W8SbFSyoq4YGm"], &["Ar1TpwFeLTuTnAZWcHD7bydqNbSj8NC3gk8WwKQTopGE", "29FNsL9ZnwY7faPAYXdWhyi6X8xkrGzpS166jCkdE6P7"]),
    ];
    let mut out = vec![];
    for (p, r, arrays) in pairs {
        put(svm, p, METEORA);
        put(svm, r[0], TOKEN_2022);
        put(svm, r[1], TOKEN);
        for a in arrays {
            put(svm, a, METEORA);
        }
        out.push((key(p), r.map(key), arrays.iter().map(|a| key(a)).collect()));
    }
    let clmm = ["Cn3A8CjrTqbAZ9drYkE2KBkCdnorSNdCg4rrmjtWqF4j", "A1BBtTYJd4i3xU8D6Tc2FzU6ZN4oXZWXKZnCxwbHXr8x", "HE9GY7zLypxXCPPdqe9ULtKnUQG4oVQTXsHciDNNZEt4", "37SARvNg7EJpjVW442ajW1eYVZP4MfWYWiDmCc7JD1P5"];
    let ticks = ["Bpii3A1prg5AcWxBMkpS213RHuHCG1ktgEbRtoEoV2KM", "9hdZkj232GRUbuJBPm9H8tHrNELzMigMHF1dChhNdA9F"];
    put(svm, clmm[0], RAYDIUM);
    put(svm, clmm[1], RAYDIUM);
    put(svm, clmm[2], TOKEN);
    put(svm, clmm[3], TOKEN_2022);
    for t in ticks {
        put(svm, t, RAYDIUM);
    }
    Snapshot { pump: pump.map(key), pairs: out, clmm: clmm.map(key), ticks: ticks.map(key) }
}

impl Snapshot {
    fn pool_keys(&self) -> Vec<Pubkey> {
        std::iter::once(self.pump[0]).chain(self.pairs.iter().map(|p| p.0)).chain([self.clmm[0]]).collect()
    }
    /// The CLMM pool's accounts, with the tick array the sale needs.
    fn clmm_accounts(&self) -> Vec<Pubkey> {
        let mut v = self.clmm.to_vec();
        v.push(self.ticks[0]);
        v
    }
    fn accounts(&self) -> Vec<Pubkey> {
        let mut v = self.pump.to_vec();
        for (p, r, arrays) in &self.pairs {
            v.push(*p);
            v.extend(r);
            v.extend(arrays);
        }
        v.extend(self.clmm_accounts());
        v
    }
}

/// What the five pools take at T0 with a 1% pump AMM fee, by the integer reference in
/// tests/fixtures/ref_fixture.py: 4,362,963.147763 tokens (pump 1,123,389.918274, the DLMM pairs
/// 2,144,461.999671, 665,414.293457 and 252,579.381694, the CLMM pool 177,117.554667), at
/// $0.009579.
const CLAUDIA_ALL_LIVE: u64 = 41_792_823_992;
/// The same without the CLMM pool's tokens (4,185,845.593096): P* is the pump AMM pool's either way.
const CLAUDIA_NO_CLMM_LIVE: u64 = 40_096_214_936;

fn claudia_all_market() -> (Env, User, Snapshot) {
    let mut e = setup_with(market_entry(1_000_000, 100_000, 5782), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    let snap = put_snapshot(&mut e.svm);
    post_price(&mut e, CLAUDIA_PRICE, true).unwrap();
    let u = user(&mut e, 20_000_000);
    deposit(&mut e, &u, 20_000_000).unwrap();
    let keys = snap.pool_keys();
    set_pools(&mut e, 100, &keys).unwrap();
    (e, u, snap)
}

#[test]
fn a_pump_pool_three_dlmm_pairs_and_a_clmm_pool_count_to_the_reference() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    let acc = snap.accounts();
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc).unwrap();
    assert_eq!(debt(&e, &u), CLAUDIA_ALL_LIVE);
}

#[test]
fn fewer_bin_arrays_never_count_more() {
    // Only each pair's first array. P* is unchanged (the active bin is always read), so nothing
    // can be lifted; here the count is even the same, because against P* (the pump AMM pool's
    // price, 0.5-1.5% above the pairs' active bins) each pair reaches 5% within its first array.
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    let mut acc = snap.pump.to_vec();
    for (p, r, arrays) in &snap.pairs {
        acc.extend([*p, r[0], r[1], arrays[0]]);
    }
    acc.extend(snap.clmm_accounts());
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc).unwrap();
}

#[test]
fn a_pair_without_its_active_bins_array_is_refused() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // 4Xtav's arrays from its second on: the active bin is not in them.
    let mut acc = snap.pump.to_vec();
    acc.push(snap.pairs[0].0);
    acc.extend(snap.pairs[0].1);
    acc.extend(&snap.pairs[0].2[1..]);
    for (p, r, arrays) in &snap.pairs[1..] {
        acc.push(*p);
        acc.extend(r);
        acc.extend(arrays);
    }
    acc.extend(snap.clmm_accounts());
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT);
}

#[test]
fn each_check_on_a_dlmm_pair_and_its_bin_arrays_refuses_on_its_own() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    let acc = snap.accounts();
    let (pair, reserves, arrays) = snap.pairs[0].clone();
    let p0 = e.svm.get_account(&pair).unwrap();
    let a0 = e.svm.get_account(&arrays[0]).unwrap();
    let with = |a0: &Account, f: &dyn Fn(&mut Account)| { let mut a = a0.clone(); f(&mut a); a };
    for (i, p) in [
        with(&p0, &|a| a.data[0] ^= 1),           // not an LbPair
        with(&p0, &|a| a.data[90] ^= 1),          // x is not the collateral
        with(&p0, &|a| a.data[125] ^= 1),         // another quote (not shared, not deep)
        with(&p0, &|a| a.data.truncate(900)),     // short
        with(&p0, &|a| a.data[36] = 1),           // the fee taken off y, not the tokens in
        with(&p0, &|a| a.data[160] ^= 1),         // another x reserve
        with(&p0, &|a| a.data[190] ^= 1),         // another y reserve
    ].into_iter().enumerate() {
        e.svm.set_account(pair, p).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT, "pair case {i}");
    }
    e.svm.set_account(pair, p0.clone()).unwrap();
    // Another pair's reserves in place of its own, or its own two swapped.
    for (i, k) in [(4, snap.pairs[1].1[0]), (5, snap.pairs[1].1[1]), (4, reserves[1])] {
        let mut other = acc.clone();
        other[i] = k;
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &other)), ERR_BAD_ACCOUNT);
    }
    // The bin arrays out of order, or one of another pair's in the first place.
    let mut swapped = acc.clone();
    swapped.swap(6, 7);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &swapped)), ERR_BAD_ACCOUNT);
    let mut foreign = acc.clone();
    foreign[6] = snap.pairs[1].2[0]; // GvR6's first array: a genuine array of another pair
    let nek = Err(TransactionError::InstructionError(0, InstructionError::NotEnoughAccountKeys));
    assert_eq!(borrow_live(&mut e, &u, USD, pools, &foreign), nek);
    // An array copied under the pair's name but at another index.
    e.svm.set_account(arrays[0], with(&a0, &|a| a.data[8] ^= 1)).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT);
    e.svm.set_account(arrays[0], a0).unwrap();
    // A frozen reserve, either one (an x reserve frozen before the collateral's freeze authority
    // was revoked stays frozen): the pair cannot trade, so it counts nothing; the rest still count.
    for r in reserves {
        let r0 = e.svm.get_account(&r).unwrap();
        e.svm.set_account(r, with(&r0, &|a| a.data[108] = 2)).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc)), ERR_OVER_LIVE);
        e.svm.set_account(r, r0).unwrap();
    }
    // A disabled pair, or one not yet active, counts nothing; the rest still count.
    e.svm.set_account(pair, with(&p0, &|a| a.data[82] = 1)).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc)), ERR_OVER_LIVE);
    e.svm.set_account(pair, with(&p0, &|a| a.data[816..824].copy_from_slice(&u64::MAX.to_le_bytes()))).unwrap();
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc)), ERR_OVER_LIVE);
    e.svm.set_account(pair, p0).unwrap();
    borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc).unwrap();
}

#[test]
fn counting_five_pools_fits_one_transaction() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // Each pair's first bin array only (here the same count): a legacy transaction.
    let mut first = snap.pump.to_vec();
    for (p, r, arrays) in &snap.pairs {
        first.extend([*p, r[0], r[1], arrays[0]]);
    }
    first.extend(snap.clmm_accounts());
    first.push(PYTH_SOL);
    let mut all = snap.accounts();
    all.push(PYTH_SOL);
    let now = e.svm.get_sysvar::<Clock>().unix_timestamp;
    put_pyth(&mut e.svm, SOL_E8, now);
    for (name, acc) in [("first arrays", first), ("all arrays", all)] {
        let i = ix(&e, 4, USD, borrow_metas(&e, &u, pools, &acc));
        e.svm.expire_blockhash();
        let tx = Transaction::new(&[&u.kp], Message::new(&[cu_limit(LIVE_CU), i], Some(&u.kp.pubkey())), e.svm.latest_blockhash());
        let size = bincode_len(&tx);
        let cu = e.svm.send_transaction(tx).unwrap().compute_units_consumed;
        println!("borrow over five pools, {name}: {cu} CU, {} accounts, {size} bytes as a legacy transaction", 8 + acc.len());
        assert!(cu < 400_000);
        if name == "first arrays" {
            assert!(size <= 1232, "{size}");
        }
    }
}

fn bincode_len(tx: &Transaction) -> usize {
    // signatures (shortvec + 64 each) and the message's serialized bytes
    1 + 64 * tx.signatures.len() + tx.message.serialize().len()
}

/// Accounts with each pair's first bin array and the CLMM pool's accounts as given.
fn with_clmm(snap: &Snapshot, clmm: &[Pubkey]) -> Vec<Pubkey> {
    let mut acc = snap.pump.to_vec();
    for (p, r, arrays) in &snap.pairs {
        acc.extend([*p, r[0], r[1], arrays[0]]);
    }
    acc.extend(clmm);
    acc
}

#[test]
fn a_clmm_pool_without_its_tick_array_counts_nothing_more() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // No tick array: the price's own array is unknown, so the pool counts nothing; its price
    // still enters P* (here below the pump AMM pool's, so P* is the same).
    let acc = with_clmm(&snap, &snap.clmm);
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_NO_CLMM_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, CLAUDIA_NO_CLMM_LIVE, pools, &acc).unwrap();
}

#[test]
fn a_clmm_pool_with_another_tick_array_first_is_refused() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // The array below the price (7200) where the one holding it (14400) must come first.
    let mut clmm = snap.clmm.to_vec();
    clmm.push(snap.ticks[1]);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &with_clmm(&snap, &clmm))), ERR_BAD_ACCOUNT);
    // Both, in the wrong order.
    clmm.push(snap.ticks[0]);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &with_clmm(&snap, &clmm))), ERR_BAD_ACCOUNT);
}

#[test]
fn each_check_on_a_clmm_pool_refuses_on_its_own() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    let acc = snap.accounts();
    let [pool, config, vault0, vault1] = snap.clmm;
    let p0 = e.svm.get_account(&pool).unwrap();
    let c0 = e.svm.get_account(&config).unwrap();
    let with = |a0: &Account, f: &dyn Fn(&mut Account)| { let mut a = a0.clone(); f(&mut a); a };
    for (i, p) in [
        with(&p0, &|a| a.data[0] ^= 1),        // not a PoolState
        with(&p0, &|a| a.data.truncate(1500)), // short
        with(&p0, &|a| a.data[1100] = 1),      // a fee that moves
        with(&p0, &|a| a.data[110] ^= 1),      // the collateral is neither token
        with(&p0, &|a| a.data[390] = 3),       // no such fee side
        with(&p0, &|a| a.data[12] ^= 1),       // another config
        with(&p0, &|a| a.data[140] ^= 1),      // another vault
    ]
    .into_iter()
    .enumerate()
    {
        e.svm.set_account(pool, p).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT, "pool case {i}");
    }
    e.svm.set_account(pool, p0.clone()).unwrap();
    for (i, c) in [
        with(&c0, &|a| a.data[0] ^= 1),                                         // not an AmmConfig
        with(&c0, &|a| a.data[47..51].copy_from_slice(&1_000_000u32.to_le_bytes())), // a fee of all of it
        with(&c0, &|a| a.owner = TOKEN),                                        // not Raydium's
    ]
    .into_iter()
    .enumerate()
    {
        e.svm.set_account(config, c).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_BAD_ACCOUNT, "config case {i}");
    }
    e.svm.set_account(config, c0).unwrap();
    // Swaps disabled, not yet open, or a frozen vault: the pool counts nothing; the rest still count.
    for (k, a) in [
        (pool, with(&p0, &|a| a.data[389] |= 0x10)),
        (pool, with(&p0, &|a| a.data[1080..1088].copy_from_slice(&(T0 as u64).to_le_bytes()))),
        (vault0, with(&e.svm.get_account(&vault0).unwrap(), &|a| a.data[108] = 2)),
        (vault1, with(&e.svm.get_account(&vault1).unwrap(), &|a| a.data[108] = 2)),
    ] {
        let before = e.svm.get_account(&k).unwrap();
        e.svm.set_account(k, a).unwrap();
        assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_NO_CLMM_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
        e.svm.set_account(k, before).unwrap();
    }
    borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc).unwrap();
}

#[test]
fn a_clmm_price_outside_the_default_bitmap_counts_nothing() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // Tick spacing 1: the default bitmap covers ticks -30,720 to 30,719. At tick 40,000 the price
    // sits in an extension array, which is not read: no tokens from this pool.
    let pool = snap.clmm[0];
    let mut p = e.svm.get_account(&pool).unwrap();
    p.data[235..237].copy_from_slice(&1u16.to_le_bytes());
    p.data[253..269].copy_from_slice(&136_290_397_990_520_901_999u128.to_le_bytes()); // sqrt price at tick 40,000
    p.data[269..273].copy_from_slice(&40_000i32.to_le_bytes());
    e.svm.set_account(pool, p).unwrap();
    let acc = with_clmm(&snap, &snap.clmm);
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_NO_CLMM_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, CLAUDIA_NO_CLMM_LIVE, pools, &acc).unwrap();
}

#[test]
fn initialized_ticks_without_a_liquidity_change_still_end_a_step() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // Ticks 20,280 and 20,520 with liquidity on them but no net change, 20,400 with limit orders
    // only: each ends a swap step. The reference (tests/fixtures/clmm_sim.py) counts the same here,
    // the sale stopping before the first of them.
    let arr = snap.ticks[0];
    let mut a = e.svm.get_account(&arr).unwrap();
    for (t, field) in [(20_280i32, 20usize), (20_400, 124), (20_520, 20)] {
        let o = 44 + 168 * ((t - 14_400) / 120) as usize;
        a.data[o..o + 4].copy_from_slice(&t.to_le_bytes());
        a.data[o + field] = 1;
    }
    e.svm.set_account(arr, a).unwrap();
    let acc = snap.accounts();
    assert_eq!(custom(borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE + 1, pools, &acc)), ERR_OVER_LIVE);
    borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &acc).unwrap();
}

fn write_feed_table(e: &mut Env, mint: &Pubkey, entry: &Entry, table: &[u16; 10]) {
    let feed = feed_address(e, mint);
    let mut data = vec![0u8];
    data.extend_from_slice(mint.as_ref());
    data.extend_from_slice(&entry.encode());
    for v in table {
        data.extend_from_slice(&v.to_le_bytes());
    }
    let ix = Instruction::new_with_bytes(e.feed_program, &data, vec![AccountMeta::new(e.keeper.pubkey(), true), AccountMeta::new(feed, false), AccountMeta::new_readonly(SYSTEM, false)]);
    let keeper = e.keeper.insecure_clone();
    send(&mut e.svm, ix, &keeper).unwrap();
}

/// The feed's max LTV at 95%, 90%, ... 20% of its exit (made up, never rising as the share falls).
const LTV_TABLE: [u16; 10] = [5_600, 5_400, 5_200, 5_000, 4_500, 4_000, 3_400, 2_000, 1_200, 600];

#[test]
fn where_the_pools_take_less_than_the_feeds_exit_the_ltv_is_the_tables_at_that_share() {
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    // The feed's exit is $100,000; the five pools take $41,792.823992 now, 41.79% of it: the 40%
    // row, 20% LTV (the feed's own is 57.82%).
    write_feed_table(&mut e, &CLAUDIA.mint, &market_entry(1_000_000, 100_000, 5782), &LTV_TABLE);
    let value = value_e6(20_000_000 * TOK, CLAUDIA_PRICE, 6);
    let max = max_debt(value, 2_000);
    assert!(max < CLAUDIA_ALL_LIVE); // so the LTV binds before the pools' limit
    let acc = snap.accounts();
    assert_eq!(custom(borrow_live(&mut e, &u, max + 1, pools, &acc)), ERR_OVER_LTV);
    borrow_live(&mut e, &u, max, pools, &acc).unwrap();
}

#[test]
fn without_the_table_or_without_pools_the_feeds_ltv_stands() {
    // No table: the feed's 57.82% (here the pools' $41,792 binds first).
    let (mut e, u, snap) = claudia_all_market();
    let pools = pools_address(&e);
    borrow_live(&mut e, &u, CLAUDIA_ALL_LIVE, pools, &snap.accounts()).unwrap();
    // A table but no pools registered: nothing measures the exit, so the feed's LTV.
    let mut e = setup_with(market_entry(1_000_000, 100_000, 5782), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    put_snapshot(&mut e.svm);
    write_feed_table(&mut e, &CLAUDIA.mint, &market_entry(1_000_000, 100_000, 5782), &LTV_TABLE);
    post_price(&mut e, CLAUDIA_PRICE, true).unwrap();
    let u = user(&mut e, 20_000_000);
    deposit(&mut e, &u, 20_000_000).unwrap();
    let max = max_debt(value_e6(20_000_000 * TOK, CLAUDIA_PRICE, 6), 5_782);
    assert_eq!(custom(borrow(&mut e, &u, max + 1)), ERR_OVER_LTV);
}

fn init_with(e: &mut Env, coll_mint: Pubkey, coll_vault: Pubkey) -> Result<(), TransactionError> {
    init_with_loan_vault(e, coll_mint, coll_vault, &|_| {})
}

/// `loan`: changes made to the new loan vault's bytes before init.
fn init_with_loan_vault(e: &mut Env, coll_mint: Pubkey, coll_vault: Pubkey, loan: &dyn Fn(&mut Vec<u8>)) -> Result<(), TransactionError> {
    let authority = Keypair::new();
    e.svm.airdrop(&authority.pubkey(), 1_000_000_000).unwrap();
    let market = Pubkey::find_program_address(&[MARKET_SEED, authority.pubkey().as_ref(), coll_mint.as_ref()], &e.lend).0;
    // The vault given is re-owned by this market's address.
    if let Some(mut a) = e.svm.get_account(&coll_vault) {
        a.data[32..64].copy_from_slice(market.as_ref());
        e.svm.set_account(coll_vault, a).unwrap();
    }
    let loan_vault = put_token(&mut e.svm, &e.loan_mint.clone(), &market, 0);
    let mut a = e.svm.get_account(&loan_vault).unwrap();
    loan(&mut a.data);
    e.svm.set_account(loan_vault, a).unwrap();
    let mut data = vec![0u8];
    data.extend_from_slice(e.keeper.pubkey().as_ref());
    data.extend_from_slice(coll_mint.as_ref());
    data.extend_from_slice(&3600u64.to_le_bytes());
    data.extend_from_slice(&2000u16.to_le_bytes());
    let ix = Instruction::new_with_bytes(e.lend, &data, vec![
        AccountMeta::new(authority.pubkey(), true),
        AccountMeta::new(market, false),
        AccountMeta::new_readonly(coll_mint, false),
        AccountMeta::new_readonly(e.loan_mint, false),
        AccountMeta::new_readonly(coll_vault, false),
        AccountMeta::new_readonly(loan_vault, false),
        AccountMeta::new_readonly(SYSTEM, false),
    ]);
    send(&mut e.svm, ix, &authority)
}

/// A Token-2022 mint at a new address: `bytes` with `extra` TLV extensions written after its own.
fn put_t22_mint(svm: &mut LiteSVM, bytes: &[u8], extra: &[(u16, &[u8])]) -> Pubkey {
    let k = Pubkey::new_unique();
    let mut data = bytes.to_vec();
    for (t, v) in extra {
        data.extend_from_slice(&t.to_le_bytes());
        data.extend_from_slice(&(v.len() as u16).to_le_bytes());
        data.extend_from_slice(v);
    }
    svm.set_account(k, Account { lamports: 1_000_000_000, data, owner: TOKEN_2022, executable: false, rent_epoch: 0 }).unwrap();
    k
}

#[test]
fn a_token_2022_collateral_deposits_borrows_withdraws_and_is_liquidated_through_token_2022() {
    // CLAUDIA's real mint: Token-2022, its transfers run in the real Token-2022 program.
    let mut e = setup_with(market_entry(50_000, 126_000, 5460), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    assert_eq!(e.svm.get_account(&e.coll_vault).unwrap().owner, TOKEN_2022);
    let u = user(&mut e, 1_000);
    deposit(&mut e, &u, 1_000).unwrap();
    assert_eq!((balance(&e.svm, &u.coll), balance(&e.svm, &e.coll_vault)), (0, 1_000 * TOK));
    borrow(&mut e, &u, MAX).unwrap();
    assert_eq!(custom(borrow(&mut e, &u, 1)), ERR_OVER_LTV);
    repay(&mut e, &u, MAX / 2).unwrap();
    withdraw(&mut e, &u, 400 * TOK).unwrap();
    assert_eq!(balance(&e.svm, &u.coll), 400 * TOK);
    // Half the price: owed 91% of the collateral, past the 83.5% threshold; liquidated, the
    // collateral leaves the vault through Token-2022.
    post_price(&mut e, PRICE / 2, true).unwrap();
    let liq = user(&mut e, 0);
    e.svm.set_account(liq.loan, { let mut a = e.svm.get_account(&liq.loan).unwrap(); a.data[64..72].copy_from_slice(&(MAX).to_le_bytes()); a }).unwrap();
    let owner = u.kp.pubkey();
    liquidate(&mut e, &liq, &owner, &u.position, MAX / 4).unwrap();
    assert!(balance(&e.svm, &liq.coll) > 0);
    assert_eq!(balance(&e.svm, &liq.coll) + balance(&e.svm, &e.coll_vault), 600 * TOK);
}

#[test]
fn a_token_2022_collateral_with_any_other_extension_or_a_wrong_vault_is_refused() {
    let mut e = setup_with(market_entry(50_000, 126_000, 5460), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    // ZOGE: a transfer fee (the vault would get less than deposited).
    let zoge = put_t22_mint(&mut e.svm, ZOGE_MINT, &[]);
    let v = put_t22_token(&mut e.svm, &zoge, &Pubkey::new_unique(), 0);
    assert_eq!(custom(init_with(&mut e, zoge, v)), ERR_BAD_ACCOUNT);
    // CLAUDIA's bytes with one more extension: a permanent delegate (could take the vault's
    // tokens), a transfer hook, pausable, a default frozen state, non-transferable.
    for (t, len) in [(12u16, 32usize), (14, 64), (26, 33), (6, 1), (9, 0)] {
        let m = put_t22_mint(&mut e.svm, CLAUDIA_MINT, &[(t, &vec![0u8; len])]);
        let v = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
        assert_eq!(custom(init_with(&mut e, m, v)), ERR_BAD_ACCOUNT, "extension {t}");
    }
    // An extension's length past the account's end.
    let mut cut = CLAUDIA_MINT.to_vec();
    cut.truncate(CLAUDIA_MINT.len() - 1);
    let m = put_t22_mint(&mut e.svm, &cut, &[]);
    let v = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    assert_eq!(custom(init_with(&mut e, m, v)), ERR_BAD_ACCOUNT);
    // CLAUDIA as it is, but its vault a classic token account, or a Token-2022 one with a memo
    // requirement (MemoTransfer) or not yet initialized.
    let m = put_t22_mint(&mut e.svm, CLAUDIA_MINT, &[]);
    let classic = put_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    assert_eq!(custom(init_with(&mut e, m, classic)), ERR_BAD_ACCOUNT);
    let memo = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    e.svm.set_account(memo, { let mut a = e.svm.get_account(&memo).unwrap(); a.data.extend_from_slice(&[8, 0, 1, 0, 1]); a }).unwrap();
    assert_eq!(custom(init_with(&mut e, m, memo)), ERR_BAD_ACCOUNT);
    let uninit = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    e.svm.set_account(uninit, { let mut a = e.svm.get_account(&uninit).unwrap(); a.data[108] = 0; a }).unwrap();
    assert_eq!(custom(init_with(&mut e, m, uninit)), ERR_BAD_ACCOUNT);
    // The same mint bytes owned by neither token program.
    let fake = Pubkey::new_unique();
    e.svm.set_account(fake, Account { lamports: 1_000_000_000, data: CLAUDIA_MINT.to_vec(), owner: Pubkey::new_unique(), executable: false, rent_epoch: 0 }).unwrap();
    let v = put_t22_token(&mut e.svm, &fake, &Pubkey::new_unique(), 0);
    assert_eq!(custom(init_with(&mut e, fake, v)), ERR_BAD_ACCOUNT);
    // And CLAUDIA's mint as it is, with a Token-2022 vault: accepted.
    let v = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    init_with(&mut e, m, v).unwrap();
}

#[test]
fn a_vault_with_a_close_authority_or_a_delegate_and_a_mint_with_a_freeze_authority_are_refused() {
    let mut e = setup_with(market_entry(50_000, 126_000, 5460), Some(CLAUDIA.mint), Some(CLAUDIA_MINT));
    let set = |e: &mut Env, k: Pubkey, f: &dyn Fn(&mut Vec<u8>)| {
        let mut a = e.svm.get_account(&k).unwrap();
        f(&mut a.data);
        e.svm.set_account(k, a).unwrap();
    };
    let someone = Pubkey::new_unique();
    let with_close = |d: &mut Vec<u8>| { d[129] = 1; d[133..165].copy_from_slice(someone.as_ref()); };
    let with_delegate = |d: &mut Vec<u8>| { d[72] = 1; d[76..108].copy_from_slice(someone.as_ref()); };
    // Token-2022 and classic collateral vaults, each with a close authority or a delegate.
    for f in [&with_close as &dyn Fn(&mut Vec<u8>), &with_delegate] {
        let m = put_t22_mint(&mut e.svm, CLAUDIA_MINT, &[]);
        let v = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
        set(&mut e, v, f);
        assert_eq!(custom(init_with(&mut e, m, v)), ERR_BAD_ACCOUNT);
        let m = put_mint(&mut e.svm, 6);
        let v = put_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
        set(&mut e, v, f);
        assert_eq!(custom(init_with(&mut e, m, v)), ERR_BAD_ACCOUNT);
    }
    // A freeze authority on the collateral mint, Token-2022 or classic.
    let m = put_t22_mint(&mut e.svm, CLAUDIA_MINT, &[]);
    set(&mut e, m, &|d: &mut Vec<u8>| { d[46] = 1; d[50..82].copy_from_slice(someone.as_ref()); });
    let v = put_t22_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    assert_eq!(custom(init_with(&mut e, m, v)), ERR_BAD_ACCOUNT);
    let m = put_mint(&mut e.svm, 6);
    set(&mut e, m, &|d: &mut Vec<u8>| { d[46] = 1; d[50..82].copy_from_slice(someone.as_ref()); });
    let v = put_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    assert_eq!(custom(init_with(&mut e, m, v)), ERR_BAD_ACCOUNT);
    // The loan vault with a close authority or a delegate.
    for f in [&with_close as &dyn Fn(&mut Vec<u8>), &with_delegate] {
        let m = put_mint(&mut e.svm, 6);
        let v = put_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
        assert_eq!(custom(init_with_loan_vault(&mut e, m, v, f)), ERR_BAD_ACCOUNT);
    }
    // All clean: accepted.
    let m = put_mint(&mut e.svm, 6);
    let v = put_token(&mut e.svm, &m, &Pubkey::new_unique(), 0);
    init_with(&mut e, m, v).unwrap();
}

#[test]
fn the_posted_price_must_be_within_ten_percent_of_the_pools() {
    // CLAUDIA's pump pool is worth the posted $0.009579 at SOL $69.26; the posted price is held to
    // within 10% of the pool's at whatever SOL Pyth gives.
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 100, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let acc = pump_accounts(&CLAUDIA);
    let now = e.svm.get_sysvar::<Clock>().unix_timestamp;
    // SOL 12% lower (the posted price 13.6% above the pool's), then 12% higher: refused.
    for sol in [SOL_E8 * 88 / 100, SOL_E8 * 112 / 100] {
        put_pyth(&mut e.svm, sol, now);
        assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_OFF_POOLS, "SOL {sol}");
    }
    // SOL at $0.00000001: the pool is worth under a micro-dollar a token, which cannot be compared
    // with the posted price: refused, whatever was posted.
    put_pyth(&mut e.svm, 1, now);
    assert_eq!(custom(borrow_live(&mut e, &u, USD, pools, &acc)), ERR_OFF_POOLS);
    // 8% either way: lends.
    for sol in [SOL_E8 * 92 / 100, SOL_E8 * 108 / 100] {
        put_pyth(&mut e.svm, sol, now);
        borrow_live(&mut e, &u, USD, pools, &acc).unwrap();
    }
}

#[test]
fn sols_price_must_be_pyths_fresh_and_fully_verified_sol_usd() {
    let (mut e, u) = claudia_market();
    set_pools(&mut e, 100, &[CLAUDIA.pool]).unwrap();
    let pools = pools_address(&e);
    let now = e.svm.get_sysvar::<Clock>().unix_timestamp;
    let with = |k: Pubkey| { let mut a = pump_accounts(&CLAUDIA); a.push(k); a };
    // Published 61 s ago: stale. 60 s ago: fresh.
    let old = Pubkey::new_unique();
    put_pyth_at(&mut e.svm, old, SOL_E8, now - (SOL_PRICE_MAX_AGE as i64 + 1));
    assert_eq!(custom(borrow_live_as_given(&mut e, &u, USD, pools, &with(old))), ERR_OFF_POOLS);
    put_pyth_at(&mut e.svm, old, SOL_E8, now - SOL_PRICE_MAX_AGE as i64);
    borrow_live_as_given(&mut e, &u, USD, pools, &with(old)).unwrap();
    // Published 31 s ahead of the chain's clock: refused. 30 s ahead: taken.
    put_pyth_at(&mut e.svm, old, SOL_E8, now + SOL_PRICE_MAX_AHEAD as i64 + 1);
    assert_eq!(custom(borrow_live_as_given(&mut e, &u, USD, pools, &with(old))), ERR_OFF_POOLS);
    put_pyth_at(&mut e.svm, old, SOL_E8, now + SOL_PRICE_MAX_AHEAD as i64);
    borrow_live_as_given(&mut e, &u, USD, pools, &with(old)).unwrap();
    // Another feed (the id changed), partly verified, another owner, zero or negative: refused.
    let bad = Pubkey::new_unique();
    for (what, f) in [
        ("feed", &(|d: &mut Vec<u8>| d[41] ^= 1) as &dyn Fn(&mut Vec<u8>)),
        ("partial", &|d: &mut Vec<u8>| d[40] = 0),
        ("disc", &|d: &mut Vec<u8>| d[0] ^= 1),
        ("zero", &|d: &mut Vec<u8>| d[73..81].copy_from_slice(&0i64.to_le_bytes())),
        ("negative", &|d: &mut Vec<u8>| d[73..81].copy_from_slice(&(-SOL_E8).to_le_bytes())),
    ] {
        put_pyth_at(&mut e.svm, bad, SOL_E8, now);
        let mut a = e.svm.get_account(&bad).unwrap();
        f(&mut a.data);
        e.svm.set_account(bad, a).unwrap();
        assert_eq!(custom(borrow_live_as_given(&mut e, &u, USD, pools, &with(bad))), ERR_BAD_ACCOUNT, "{what}");
    }
    put_pyth_at(&mut e.svm, bad, SOL_E8, now);
    let mut a = e.svm.get_account(&bad).unwrap();
    a.owner = Pubkey::new_unique();
    e.svm.set_account(bad, a).unwrap();
    assert_eq!(custom(borrow_live_as_given(&mut e, &u, USD, pools, &with(bad))), ERR_BAD_ACCOUNT);
}
