//! The feed program's compiled SBF (target/deploy/sellable_feed.so, from `cargo build-sbf`) in
//! LiteSVM: the first write creates the account, the keeper updates it, nobody else can, bad
//! settings and malformed writes are refused, a stranger's lamports at the address do not block
//! it, and close returns the rent, to the keeper only and only with its signature.

use litesvm::LiteSVM;
use solana_account::Account;
use sellable_feed::{verdict, Entry, ERR_BAD_SETTINGS, LEN, SEED};
use solana_instruction::{error::InstructionError, AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_pubkey::Pubkey;
use solana_signer::Signer;
use solana_transaction::{Transaction, TransactionError};

const SYSTEM: Pubkey = Pubkey::new_from_array([0; 32]);

fn setup() -> (LiteSVM, Pubkey, Keypair) {
    let mut svm = LiteSVM::new();
    let program = Pubkey::new_unique();
    svm.add_program_from_file(program, concat!(env!("CARGO_MANIFEST_DIR"), "/target/deploy/sellable_feed.so")).unwrap();
    let keeper = Keypair::new();
    svm.airdrop(&keeper.pubkey(), 10_000_000_000).unwrap();
    (svm, program, keeper)
}

fn feed_address(program: &Pubkey, keeper: &Pubkey, mint: &Pubkey) -> Pubkey {
    Pubkey::find_program_address(&[SEED, keeper.as_ref(), mint.as_ref()], program).0
}

fn write_ix(program: &Pubkey, keeper: &Pubkey, feed: &Pubkey, mint: &Pubkey, e: &Entry) -> Instruction {
    let mut data = vec![0u8];
    data.extend_from_slice(mint.as_ref());
    data.extend_from_slice(&e.encode());
    Instruction::new_with_bytes(*program, &data, vec![AccountMeta::new(*keeper, true), AccountMeta::new(*feed, false), AccountMeta::new_readonly(SYSTEM, false)])
}

fn send(svm: &mut LiteSVM, ix: Instruction, signer: &Keypair) -> Result<(), TransactionError> {
    svm.expire_blockhash();
    let tx = Transaction::new(&[signer], Message::new(&[ix], Some(&signer.pubkey())), svm.latest_blockhash());
    svm.send_transaction(tx).map(|_| ()).map_err(|e| e.err)
}

fn market(cap: u64) -> Entry {
    Entry { verdict: verdict::MARKET, oi_cap_usd_e6: cap, exit_usd_e6: 412_000_000_000, max_ltv_bps: 7855, initial_margin_bps: 2225, maintenance_margin_bps: 1796, liquidation_fee_bps: 306, max_price_move_bps_per_slot: 2 }
}

#[test]
fn write_update_and_read_back() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000)), &keeper).unwrap();
    let acc = svm.get_account(&feed).unwrap();
    assert_eq!(acc.owner, program);
    assert_eq!(acc.data.len(), LEN);
    let f = sellable_feed::read(&acc.data).unwrap();
    assert_eq!(f.keeper, keeper.pubkey().to_bytes());
    assert_eq!(f.mint, mint.to_bytes());
    assert_eq!(f.entry, market(50_000_000_000));

    // the token loses its market: written again with every setting at zero
    let none = Entry { verdict: verdict::THIN, oi_cap_usd_e6: 0, exit_usd_e6: 7_000_000_000, max_ltv_bps: 0, initial_margin_bps: 0, maintenance_margin_bps: 0, liquidation_fee_bps: 0, max_price_move_bps_per_slot: 0 };
    svm.warp_to_slot(500);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &none), &keeper).unwrap();
    let f = sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap();
    assert_eq!(f.entry, none);
    assert_eq!(f.updated_slot, 500);
}

#[test]
fn only_the_keeper_writes_its_own_address() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000)), &keeper).unwrap();

    // a stranger signing for the keeper's address: the address does not derive from the stranger
    let stranger = Keypair::new();
    svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let err = send(&mut svm, write_ix(&program, &stranger.pubkey(), &feed, &mint, &market(1)), &stranger).unwrap_err();
    assert_eq!(err, TransactionError::InstructionError(0, InstructionError::InvalidSeeds));

    // the keeper's address for another mint is not this one
    let other = Pubkey::new_unique();
    let err = send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &other, &market(1)), &keeper).unwrap_err();
    assert_eq!(err, TransactionError::InstructionError(0, InstructionError::InvalidSeeds));

    // unsigned keeper
    let mut ix = write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(1));
    ix.accounts[0].is_signer = false;
    let err = send(&mut svm, ix, &stranger).unwrap_err();
    assert_eq!(err, TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature));
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().entry, market(50_000_000_000));
}

#[test]
fn bad_settings_are_refused() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    let none = Entry { verdict: verdict::THIN, oi_cap_usd_e6: 0, exit_usd_e6: 0, max_ltv_bps: 0, initial_margin_bps: 0, maintenance_margin_bps: 0, liquidation_fee_bps: 0, max_price_move_bps_per_slot: 0 };
    for bad in [
        Entry { maintenance_margin_bps: 3000, ..market(1) }, // above the initial margin
        Entry { liquidation_fee_bps: 10_001, ..market(1) },
        Entry { max_ltv_bps: 10_001, ..market(1) },
        Entry { max_price_move_bps_per_slot: 0, ..market(1) },
        Entry { oi_cap_usd_e6: 0, ..market(1) },
        Entry { verdict: 200, ..none }, // no such verdict
        Entry { max_ltv_bps: 5000, ..none }, // no market, yet a loan-to-value
    ] {
        let err = send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &bad), &keeper).unwrap_err();
        assert_eq!(err, TransactionError::InstructionError(0, InstructionError::Custom(ERR_BAD_SETTINGS)), "{bad:?}");
    }
    assert!(svm.get_account(&feed).map_or(true, |a| a.lamports == 0));
}

#[test]
fn malformed_writes_are_refused() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    let mut long = write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5));
    long.data.push(0);
    assert_eq!(send(&mut svm, long, &keeper).unwrap_err(), TransactionError::InstructionError(0, InstructionError::InvalidInstructionData));
    // another account in the system program's place, on the first write and on an update
    let not_system = |ix: &mut Instruction| ix.accounts[2] = AccountMeta::new_readonly(Pubkey::new_unique(), false);
    for first in [true, false] {
        if !first {
            send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5)), &keeper).unwrap();
        }
        let mut ix = write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(6));
        not_system(&mut ix);
        assert_eq!(send(&mut svm, ix, &keeper).unwrap_err(), TransactionError::InstructionError(0, InstructionError::IncorrectProgramId));
    }
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().entry, market(5));
}

#[test]
fn close_needs_the_keepers_signature() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5)), &keeper).unwrap();
    // a stranger pays and names the keeper without its signature: the entry stays
    let stranger = Keypair::new();
    svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let close = Instruction::new_with_bytes(program, &[1], vec![AccountMeta::new(keeper.pubkey(), false), AccountMeta::new(feed, false)]);
    let err = send(&mut svm, close, &stranger).unwrap_err();
    assert_eq!(err, TransactionError::InstructionError(0, InstructionError::MissingRequiredSignature));
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().entry, market(5));
}

#[test]
fn lamports_sent_to_the_address_first_do_not_block_it() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    svm.airdrop(&feed, 1_000_000).unwrap(); // above the rent minimum of an empty account, below a feed's
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5)), &keeper).unwrap();
    let acc = svm.get_account(&feed).unwrap();
    assert_eq!((acc.owner, acc.data.len()), (program, LEN));
    assert!(acc.lamports >= svm.minimum_balance_for_rent_exemption(LEN));
}

#[test]
fn close_returns_the_rent_to_the_keeper_only() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5)), &keeper).unwrap();
    let close = |k: &Pubkey| Instruction::new_with_bytes(program, &[1], vec![AccountMeta::new(*k, true), AccountMeta::new(feed, false)]);

    let stranger = Keypair::new();
    svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let err = send(&mut svm, close(&stranger.pubkey()), &stranger).unwrap_err();
    assert_eq!(err, TransactionError::InstructionError(0, InstructionError::Custom(sellable_feed::ERR_NOT_KEEPER)));

    let before = svm.get_balance(&keeper.pubkey()).unwrap();
    let rent = svm.get_balance(&feed).unwrap();
    send(&mut svm, close(&keeper.pubkey()), &keeper).unwrap();
    assert!(svm.get_account(&feed).map_or(true, |a| a.lamports == 0));
    assert_eq!(svm.get_balance(&keeper.pubkey()).unwrap(), before + rent - 5000);
    // and it can be written again from scratch
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(6)), &keeper).unwrap();
}

#[test]
fn a_closed_feed_cannot_be_revived_in_the_same_transaction() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5)), &keeper).unwrap();
    let close = Instruction::new_with_bytes(program, &[1], vec![AccountMeta::new(keeper.pubkey(), true), AccountMeta::new(feed, false)]);

    // close, then send lamports back to the address in the same transaction: an empty system
    // account, not a feed
    let refund = solana_instruction::Instruction {
        program_id: SYSTEM,
        accounts: vec![AccountMeta::new(keeper.pubkey(), true), AccountMeta::new(feed, false)],
        data: { let mut d = vec![2, 0, 0, 0]; d.extend_from_slice(&5_000_000u64.to_le_bytes()); d },
    };
    svm.expire_blockhash();
    let tx = Transaction::new(&[&keeper], Message::new(&[close.clone(), refund], Some(&keeper.pubkey())), svm.latest_blockhash());
    svm.send_transaction(tx).unwrap();
    let acc = svm.get_account(&feed).unwrap();
    assert_eq!((acc.owner, acc.data.len()), (SYSTEM, 0));
    assert!(sellable_feed::read(&acc.data).is_none());

    // close and write again in one transaction: only the keeper can, and it is a fresh record
    let stranger = Keypair::new();
    svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let err = send(&mut svm, write_ix(&program, &stranger.pubkey(), &feed, &mint, &market(9)), &stranger).unwrap_err();
    assert_eq!(err, TransactionError::InstructionError(0, InstructionError::InvalidSeeds));
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(9)), &keeper).unwrap();
    svm.expire_blockhash();
    let tx = Transaction::new(&[&keeper], Message::new(&[close, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(7))], Some(&keeper.pubkey())), svm.latest_blockhash());
    svm.send_transaction(tx).unwrap();
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().entry, market(7));
}

#[test]
fn accounts_the_program_never_writes_are_refused_by_each_check() {
    // Planted straight into the ledger, each passing every check but one, so each check is seen
    // to refuse alone: the program cannot be made to write any of these.
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(5)), &keeper).unwrap();
    let genuine = svm.get_account(&feed).unwrap();
    let other = Pubkey::new_unique();
    let plant = |svm: &mut LiteSVM, at: Pubkey, change: &dyn Fn(&mut Account)| {
        let mut a = genuine.clone();
        change(&mut a);
        svm.set_account(at, a).unwrap();
    };
    let close = |at: Pubkey| Instruction::new_with_bytes(program, &[1], vec![AccountMeta::new(keeper.pubkey(), true), AccountMeta::new(at, false)]);
    let ie = |e: InstructionError| TransactionError::InstructionError(0, e);

    // At the keeper's address for the mint, owned by another program: no write, no close.
    plant(&mut svm, feed, &|a| a.owner = other);
    assert_eq!(send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(6)), &keeper).unwrap_err(), ie(InstructionError::IllegalOwner));
    assert_eq!(send(&mut svm, close(feed), &keeper).unwrap_err(), ie(InstructionError::IllegalOwner));

    // At that address, the program's, but its record names another keeper: no write, no close.
    plant(&mut svm, feed, &|a| a.data[16] ^= 1);
    assert_eq!(send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(6)), &keeper).unwrap_err(), ie(InstructionError::Custom(sellable_feed::ERR_NOT_KEEPER)));
    assert_eq!(send(&mut svm, close(feed), &keeper).unwrap_err(), ie(InstructionError::Custom(sellable_feed::ERR_NOT_KEEPER)));

    // Or another mint: no write.
    plant(&mut svm, feed, &|a| a.data[48] ^= 1);
    assert_eq!(send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(6)), &keeper).unwrap_err(), ie(InstructionError::Custom(sellable_feed::ERR_NOT_KEEPER)));

    // The keeper's own record, but at an address its seeds do not give: no close.
    let elsewhere = Pubkey::new_unique();
    plant(&mut svm, elsewhere, &|_| {});
    assert_eq!(send(&mut svm, close(elsewhere), &keeper).unwrap_err(), ie(InstructionError::Custom(sellable_feed::ERR_NOT_KEEPER)));

    // The genuine account put back: both go through.
    plant(&mut svm, feed, &|_| {});
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(7)), &keeper).unwrap();
    send(&mut svm, close(feed), &keeper).unwrap();
}

fn write_table_ix(program: &Pubkey, keeper: &Pubkey, feed: &Pubkey, mint: &Pubkey, e: &Entry, t: &[u16; 10]) -> Instruction {
    let mut ix = write_ix(program, keeper, feed, mint, e);
    for v in t {
        ix.data.extend_from_slice(&v.to_le_bytes());
    }
    ix
}

const TABLE: [u16; 10] = [7_700, 7_500, 7_300, 7_100, 6_700, 6_200, 5_600, 4_900, 4_000, 2_800];

#[test]
fn the_ltv_table_is_written_read_back_and_dropped_by_a_write_without_it() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_table_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000), &TABLE), &keeper).unwrap();
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().ltv_by_exit, Some(TABLE));
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(40_000_000_000)), &keeper).unwrap();
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().ltv_by_exit, None);
}

#[test]
fn a_table_that_rises_or_passes_the_max_ltv_or_comes_with_no_market_is_refused() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    let bad = Err(TransactionError::InstructionError(0, InstructionError::Custom(ERR_BAD_SETTINGS)));
    let mut rising = TABLE;
    rising[3] = 7_400;
    let mut over = TABLE;
    over[0] = 7_856;
    for t in [rising, over] {
        assert_eq!(send(&mut svm, write_table_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000), &t), &keeper), bad);
    }
    let none = Entry { verdict: verdict::THIN, oi_cap_usd_e6: 0, exit_usd_e6: 7_000_000_000, max_ltv_bps: 0, initial_margin_bps: 0, maintenance_margin_bps: 0, liquidation_fee_bps: 0, max_price_move_bps_per_slot: 0 };
    assert_eq!(send(&mut svm, write_table_ix(&program, &keeper.pubkey(), &feed, &mint, &none, &[0; 10]), &keeper), bad);
    // A length that is neither form.
    let mut ix = write_table_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000), &TABLE);
    ix.data.pop();
    assert_eq!(send(&mut svm, ix, &keeper), Err(TransactionError::InstructionError(0, InstructionError::InvalidInstructionData)));
}

#[test]
fn an_entry_written_before_the_table_is_lengthened_by_its_keeper_only() {
    let (mut svm, program, keeper) = setup();
    let mint = Pubkey::new_unique();
    let feed = feed_address(&program, &keeper.pubkey(), &mint);
    send(&mut svm, write_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000)), &keeper).unwrap();
    // As the old program left it: 128 bytes, rent for 128.
    let mut acc = svm.get_account(&feed).unwrap();
    acc.data.truncate(sellable_feed::MIN_LEN);
    acc.lamports = svm.minimum_balance_for_rent_exemption(sellable_feed::MIN_LEN);
    svm.set_account(feed, acc).unwrap();
    assert_eq!(sellable_feed::read(&svm.get_account(&feed).unwrap().data).unwrap().ltv_by_exit, None);
    // Another signer's table at that address: refused (the address is the keeper's).
    let other = Keypair::new();
    svm.airdrop(&other.pubkey(), 1_000_000_000).unwrap();
    assert!(send(&mut svm, write_table_ix(&program, &other.pubkey(), &feed, &mint, &market(50_000_000_000), &TABLE), &other).is_err());
    // Its keeper's: lengthened, rent topped up.
    send(&mut svm, write_table_ix(&program, &keeper.pubkey(), &feed, &mint, &market(50_000_000_000), &TABLE), &keeper).unwrap();
    let acc = svm.get_account(&feed).unwrap();
    assert_eq!(acc.data.len(), LEN);
    assert!(acc.lamports >= svm.minimum_balance_for_rent_exemption(LEN));
    assert_eq!(sellable_feed::read(&acc.data).unwrap().ltv_by_exit, Some(TABLE));
}
