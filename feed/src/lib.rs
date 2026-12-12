//! Sellable's feed: per-token risk settings on Solana, so that a perp venue, a lending market or a
//! matcher can read them in a transaction without calling an API.
//!
//! One account per token, at the address `["feed", keeper, mint]` under this program: the keeper
//! (the only signer that can write it) is part of the address, so nobody else can take a token's
//! address first, and a reader that knows the keeper's key finds the account without asking. The
//! keeper measures Solana's trending tokens every hour (how much can be sold through Jupiter for
//! at most 5% loss, CoinGecko's onchain data) and writes the tokens that get a market. A token
//! that later gets none is written again with its verdict and every setting at zero.
//!
//! For readers: **no account means no market**, and so does a verdict other than 0. Check the
//! owner (this program), the address (derived from the keeper's key and the mint), the magic and
//! the version, and how old `updated_slot` is: a stale entry should stop growth, not allow it.
//!
//! Instructions (first byte):
//! - 0 write: [keeper (signer, writable: pays the account's rent), feed (writable), system program]
//!   data: mint (32), verdict (u8), open-interest cap in USD e6 (u64), exit in USD e6 (u64), then
//!   max LTV, initial margin, maintenance margin, liquidation fee and max price move per slot, each
//!   u16 in bps. Creates the account on the first write.
//! - 1 close: [keeper (signer, writable: gets the rent back), feed (writable)]

#![allow(unexpected_cfgs)]
#![cfg_attr(all(not(test), not(feature = "no-entrypoint")), no_std)]

use pinocchio::{
    account_info::AccountInfo,
    instruction::{Seed, Signer},
    program_error::ProgramError,
    pubkey::{find_program_address, Pubkey},
    sysvars::{clock::Clock, rent::Rent, Sysvar},
    ProgramResult,
};
use pinocchio_system::instructions::{Allocate, Assign, CreateAccount, Transfer};

#[cfg(not(feature = "no-entrypoint"))]
mod entry {
    pinocchio::program_entrypoint!(crate::process);
    pinocchio::default_allocator!();
    pinocchio::nostd_panic_handler!();
}

pub const MAGIC: [u8; 8] = *b"SELLFEED";
pub const VERSION: u8 = 1;
pub const LEN: usize = 128;
pub const SEED: &[u8] = b"feed";
const SYSTEM_PROGRAM: Pubkey = [0u8; 32];

/// Why a token gets no market; 0 means it gets one.
pub mod verdict {
    pub const MARKET: u8 = 0;
    pub const NO_POOL: u8 = 1; // no pool deeper than $100K
    pub const THIN: u8 = 2; // under $10K sellable at 5% loss
    pub const MINT_AUTHORITY: u8 = 3;
    pub const FREEZE_AUTHORITY: u8 = 4;
    pub const HOLDERS: u8 = 5; // the top 10 holders own more than half
    pub const LAST: u8 = HOLDERS;
}

// Byte offsets in the account.
const O_MAGIC: usize = 0;
const O_VERSION: usize = 8;
const O_BUMP: usize = 9;
const O_VERDICT: usize = 10;
const O_KEEPER: usize = 16;
const O_MINT: usize = 48;
const O_SLOT: usize = 80;
const O_UNIX: usize = 88;
const O_OI_CAP: usize = 96;
const O_EXIT: usize = 104;
const O_LTV: usize = 112;
const O_IM: usize = 114;
const O_MM: usize = 116;
const O_FEE: usize = 118;
const O_MOVE: usize = 120;

/// Custom errors.
pub const ERR_BAD_SETTINGS: u32 = 0x5e21;
pub const ERR_NOT_KEEPER: u32 = 0x5e22;

/// One token's entry, as written by the keeper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub verdict: u8,
    pub oi_cap_usd_e6: u64,
    pub exit_usd_e6: u64,
    pub max_ltv_bps: u16,
    pub initial_margin_bps: u16,
    pub maintenance_margin_bps: u16,
    pub liquidation_fee_bps: u16,
    pub max_price_move_bps_per_slot: u16,
}

/// An entry as read back, with who wrote it and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feed {
    pub keeper: Pubkey,
    pub mint: Pubkey,
    pub updated_slot: u64,
    pub updated_unix: i64,
    pub entry: Entry,
}

fn u16_at(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn u64_at(d: &[u8], o: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&d[o..o + 8]);
    u64::from_le_bytes(b)
}
fn key_at(d: &[u8], o: usize) -> Pubkey {
    let mut k = [0u8; 32];
    k.copy_from_slice(&d[o..o + 32]);
    k
}

impl Entry {
    /// A market needs margins that make sense; no market means every setting at zero.
    pub fn check(&self) -> Result<(), u32> {
        let bps_ok = |x: u16| x <= 10_000;
        if self.verdict > verdict::LAST {
            return Err(ERR_BAD_SETTINGS);
        }
        if self.verdict == verdict::MARKET {
            let ok = self.oi_cap_usd_e6 > 0
                && self.maintenance_margin_bps > 0
                && self.maintenance_margin_bps <= self.initial_margin_bps
                && bps_ok(self.initial_margin_bps)
                && bps_ok(self.max_ltv_bps)
                && bps_ok(self.liquidation_fee_bps)
                && self.max_price_move_bps_per_slot > 0;
            return if ok { Ok(()) } else { Err(ERR_BAD_SETTINGS) };
        }
        let zero = self.oi_cap_usd_e6 == 0
            && self.max_ltv_bps == 0
            && self.initial_margin_bps == 0
            && self.maintenance_margin_bps == 0
            && self.liquidation_fee_bps == 0
            && self.max_price_move_bps_per_slot == 0;
        if zero { Ok(()) } else { Err(ERR_BAD_SETTINGS) }
    }

    /// Reads the instruction data's entry part (27 bytes), as `encode` writes it.
    pub fn decode(d: &[u8]) -> Self {
        Entry {
            verdict: d[0],
            oi_cap_usd_e6: u64_at(d, 1),
            exit_usd_e6: u64_at(d, 9),
            max_ltv_bps: u16_at(d, 17),
            initial_margin_bps: u16_at(d, 19),
            maintenance_margin_bps: u16_at(d, 21),
            liquidation_fee_bps: u16_at(d, 23),
            max_price_move_bps_per_slot: u16_at(d, 25),
        }
    }

    pub fn encode(&self) -> [u8; 27] {
        let mut d = [0u8; 27];
        d[0] = self.verdict;
        d[1..9].copy_from_slice(&self.oi_cap_usd_e6.to_le_bytes());
        d[9..17].copy_from_slice(&self.exit_usd_e6.to_le_bytes());
        d[17..19].copy_from_slice(&self.max_ltv_bps.to_le_bytes());
        d[19..21].copy_from_slice(&self.initial_margin_bps.to_le_bytes());
        d[21..23].copy_from_slice(&self.maintenance_margin_bps.to_le_bytes());
        d[23..25].copy_from_slice(&self.liquidation_fee_bps.to_le_bytes());
        d[25..27].copy_from_slice(&self.max_price_move_bps_per_slot.to_le_bytes());
        d
    }
}

/// Reads an account's data as a feed entry; `None` if it is not one (wrong length, magic or
/// version). Owner and address are the caller's to check.
pub fn read(d: &[u8]) -> Option<Feed> {
    if d.len() < LEN || d[O_MAGIC..O_MAGIC + 8] != MAGIC || d[O_VERSION] != VERSION {
        return None;
    }
    Some(Feed {
        keeper: key_at(d, O_KEEPER),
        mint: key_at(d, O_MINT),
        updated_slot: u64_at(d, O_SLOT),
        updated_unix: u64_at(d, O_UNIX) as i64,
        entry: Entry {
            verdict: d[O_VERDICT],
            oi_cap_usd_e6: u64_at(d, O_OI_CAP),
            exit_usd_e6: u64_at(d, O_EXIT),
            max_ltv_bps: u16_at(d, O_LTV),
            initial_margin_bps: u16_at(d, O_IM),
            maintenance_margin_bps: u16_at(d, O_MM),
            liquidation_fee_bps: u16_at(d, O_FEE),
            max_price_move_bps_per_slot: u16_at(d, O_MOVE),
        },
    })
}

/// Reads a feed account the way a program should: owned by the feed program, at the address that
/// `keeper` and `mint` derive, and a well-formed record of that keeper and mint. Anything else is
/// `None`, which a reader treats as no market.
pub fn read_account(account: &AccountInfo, feed_program: &Pubkey, keeper: &Pubkey, mint: &Pubkey) -> Option<Feed> {
    if !account.is_owned_by(feed_program) {
        return None;
    }
    let d = account.try_borrow_data().ok()?;
    let f = read(&d)?;
    if f.keeper != *keeper || f.mint != *mint {
        return None;
    }
    let bump = [d[O_BUMP]];
    let at = pinocchio::pubkey::create_program_address(&[SEED, keeper, mint, &bump], feed_program).ok()?;
    if at != *account.key() {
        return None;
    }
    Some(f)
}

fn write_entry(d: &mut [u8], e: &Entry, slot: u64, unix: i64) {
    d[O_VERDICT] = e.verdict;
    d[O_SLOT..O_SLOT + 8].copy_from_slice(&slot.to_le_bytes());
    d[O_UNIX..O_UNIX + 8].copy_from_slice(&unix.to_le_bytes());
    d[O_OI_CAP..O_OI_CAP + 8].copy_from_slice(&e.oi_cap_usd_e6.to_le_bytes());
    d[O_EXIT..O_EXIT + 8].copy_from_slice(&e.exit_usd_e6.to_le_bytes());
    d[O_LTV..O_LTV + 2].copy_from_slice(&e.max_ltv_bps.to_le_bytes());
    d[O_IM..O_IM + 2].copy_from_slice(&e.initial_margin_bps.to_le_bytes());
    d[O_MM..O_MM + 2].copy_from_slice(&e.maintenance_margin_bps.to_le_bytes());
    d[O_FEE..O_FEE + 2].copy_from_slice(&e.liquidation_fee_bps.to_le_bytes());
    d[O_MOVE..O_MOVE + 2].copy_from_slice(&e.max_price_move_bps_per_slot.to_le_bytes());
}

pub fn process(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    match data.first() {
        Some(&0) => process_write(program_id, accounts, data),
        Some(&1) => process_close(program_id, accounts, data),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn process_write(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() != 1 + 32 + 27 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let [keeper, feed, system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !keeper.is_signer() || !keeper.is_writable() || !feed.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if *system.key() != SYSTEM_PROGRAM {
        return Err(ProgramError::IncorrectProgramId);
    }
    let mint = key_at(data, 1);
    let entry = Entry::decode(&data[33..]);
    entry.check().map_err(ProgramError::Custom)?;
    let (expected, bump) = find_program_address(&[SEED, keeper.key(), &mint], program_id);
    if expected != *feed.key() {
        return Err(ProgramError::InvalidSeeds);
    }

    if feed.data_len() == 0 {
        // First write: create the account at its address, owned by this program. If someone sent
        // lamports to the address beforehand, create_account would fail, so top it up instead.
        let rent = Rent::get()?.minimum_balance(LEN);
        let bump_seed = [bump];
        let seeds = [Seed::from(SEED), Seed::from(keeper.key()), Seed::from(&mint), Seed::from(&bump_seed)];
        let signer = Signer::from(&seeds);
        if feed.lamports() == 0 {
            CreateAccount { from: keeper, to: feed, lamports: rent, space: LEN as u64, owner: program_id }.invoke_signed(&[signer])?;
        } else {
            let short = rent.saturating_sub(feed.lamports());
            if short > 0 {
                Transfer { from: keeper, to: feed, lamports: short }.invoke()?;
            }
            Allocate { account: feed, space: LEN as u64 }.invoke_signed(&[Signer::from(&seeds)])?;
            Assign { account: feed, owner: program_id }.invoke_signed(&[Signer::from(&seeds)])?;
        }
        let mut d = feed.try_borrow_mut_data()?;
        d[O_MAGIC..O_MAGIC + 8].copy_from_slice(&MAGIC);
        d[O_VERSION] = VERSION;
        d[O_BUMP] = bump;
        d[O_KEEPER..O_KEEPER + 32].copy_from_slice(keeper.key());
        d[O_MINT..O_MINT + 32].copy_from_slice(&mint);
    } else if !feed.is_owned_by(program_id) {
        return Err(ProgramError::IllegalOwner);
    }

    let mut d = feed.try_borrow_mut_data()?;
    // The address already ties the account to this keeper and mint; check the record says so too.
    match read(&d) {
        Some(f) if f.keeper == *keeper.key() && f.mint == mint => {}
        Some(_) => return Err(ProgramError::Custom(ERR_NOT_KEEPER)),
        None => return Err(ProgramError::InvalidAccountData),
    }
    let clock = Clock::get()?;
    write_entry(&mut d, &entry, clock.slot, clock.unix_timestamp);
    Ok(())
}

fn process_close(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() != 1 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let [keeper, feed, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !keeper.is_signer() || !keeper.is_writable() || !feed.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if !feed.is_owned_by(program_id) {
        return Err(ProgramError::IllegalOwner);
    }
    {
        let d = feed.try_borrow_data()?;
        let f = read(&d).ok_or(ProgramError::InvalidAccountData)?;
        if f.keeper != *keeper.key() || find_program_address(&[SEED, keeper.key(), &f.mint], program_id).0 != *feed.key() {
            return Err(ProgramError::Custom(ERR_NOT_KEEPER));
        }
    }
    let lamports = feed.lamports();
    *keeper.try_borrow_mut_lamports()? = keeper.lamports().checked_add(lamports).ok_or(ProgramError::ArithmeticOverflow)?;
    *feed.try_borrow_mut_lamports()? = 0;
    feed.close()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn market() -> Entry {
        Entry {
            verdict: verdict::MARKET,
            oi_cap_usd_e6: 50_000_000_000,
            exit_usd_e6: 412_000_000_000,
            max_ltv_bps: 7855,
            initial_margin_bps: 2225,
            maintenance_margin_bps: 1796,
            liquidation_fee_bps: 306,
            max_price_move_bps_per_slot: 2,
        }
    }

    #[test]
    fn encode_decode_round_trip() {
        let e = market();
        assert_eq!(Entry::decode(&e.encode()), e);
    }

    #[test]
    fn a_market_needs_sane_margins() {
        assert!(market().check().is_ok());
        assert!(Entry { maintenance_margin_bps: 0, ..market() }.check().is_err());
        assert!(Entry { maintenance_margin_bps: 3000, ..market() }.check().is_err(), "mm above im");
        assert!(Entry { initial_margin_bps: 10_001, maintenance_margin_bps: 1, ..market() }.check().is_err());
        assert!(Entry { oi_cap_usd_e6: 0, ..market() }.check().is_err());
        assert!(Entry { max_ltv_bps: 10_001, ..market() }.check().is_err());
        assert!(Entry { verdict: verdict::LAST + 1, ..market() }.check().is_err());
    }

    #[test]
    fn no_market_means_every_setting_at_zero() {
        let none = Entry {
            verdict: verdict::THIN,
            oi_cap_usd_e6: 0,
            exit_usd_e6: 7_000_000_000, // the exit may still be reported
            max_ltv_bps: 0,
            initial_margin_bps: 0,
            maintenance_margin_bps: 0,
            liquidation_fee_bps: 0,
            max_price_move_bps_per_slot: 0,
        };
        assert!(none.check().is_ok());
        assert!(Entry { max_ltv_bps: 1, ..none }.check().is_err());
        assert!(Entry { oi_cap_usd_e6: 1, ..none }.check().is_err());
    }

    #[test]
    fn read_checks_magic_version_and_length() {
        let mut d = [0u8; LEN];
        assert!(read(&d).is_none());
        d[..8].copy_from_slice(&MAGIC);
        d[O_VERSION] = VERSION;
        let k: Pubkey = [7u8; 32];
        let m: Pubkey = [9u8; 32];
        d[O_KEEPER..O_KEEPER + 32].copy_from_slice(&k);
        d[O_MINT..O_MINT + 32].copy_from_slice(&m);
        write_entry(&mut d, &market(), 42, 1_800_000_000);
        let f = read(&d).unwrap();
        assert_eq!((f.keeper, f.mint, f.updated_slot, f.updated_unix, f.entry), (k, m, 42, 1_800_000_000, market()));
        assert!(read(&d[..LEN - 1]).is_none());
        let mut other = d;
        other[0] ^= 0xff;
        assert!(read(&other).is_none());
        d[O_VERSION] = 2;
        assert!(read(&d).is_none());
    }
}
