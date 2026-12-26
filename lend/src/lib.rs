//! Sellable's lending market: lends against a token only as far as it can be sold.
//!
//! One market per (authority, collateral mint), lending a USD stablecoin (6 decimals, so one loan
//! atom is one micro-dollar). Every borrow reads the token's entry in Sellable's feed (feed/) and
//! takes three limits from it:
//! - **loan-to-value**: the entry's max LTV; a position may owe at most that share of its
//!   collateral's value.
//! - **collateral cap**: the LTV is priced for a market that takes up to the entry's
//!   open-interest cap of the token (the days it takes to sell that much through the exit). While
//!   the market holds more collateral than that, nothing more is lent.
//! - **daily lending**: no 24 h stretch lends more than the entry's exit (what can be sold at most
//!   5% loss), the refill the model assumes (docs/ltv-model.md). Held with hl-price-guard's
//!   `Rolling` budget.
//! No entry, an entry that is not genuine (owner, address), a token that lost its market, or an
//! entry older than `MAX_FEED_AGE`: no borrowing. Repaying always works.
//!
//! The collateral's price is posted by the market's authority (a keeper, from Jupiter). A price
//! more than `max_jump_bps` from the last accepted one is refused and leaves the anchor where it
//! was (hl-price-guard's `JumpLatch`), so it goes stale and borrowing stops until the authority
//! rearms. A price older than `max_price_age` stops borrowing and withdrawals that leave a debt.
//! The authority is trusted for the price and for which token's entry the market reads, and the
//! feed's keeper for the settings.
//!
//! **Liquidation**: once a position owes more than its collateral's value times the liquidation
//! threshold, anyone may repay part or all of its debt and take collateral worth what they repaid
//! plus the liquidation bonus. The threshold is the higher of the feed's max LTV and one minus its
//! maintenance margin (the margin a perp market on the token gets: the crash over the time to
//! liquidate, plus the fee); the bonus is the feed's liquidation fee, sized to sell through the
//! exit. The market keeps the last terms it read from a genuine, fresh entry with a market, so a
//! stopped keeper or a token that lost its market does not stop liquidation. The price must be fresh.
//! A position whose collateral is worth less than the debt plus the bonus gives all its collateral,
//! and the rest of its debt stays (bad debt, not socialised here).
//!
//! **Live exit (optional, per market)**: the authority may register up to four pump AMM
//! (pumpswap) pools where the token trades against SOL, USDC or USDT. From then on every borrow
//! also counts, from those pools' token vaults in the same transaction, how many tokens they take
//! at no more than `LIVE_LOSS_BPS` average loss (the feed's measure: against a small sale), values
//! them at the market's price, and refuses
//! (`ERR_OVER_LIVE`) once the last 24 h of lending plus this loan would pass that. The live count
//! only ever lowers what the feed allows: liquidity added for the borrow in the same transaction
//! lifts it no higher than the feed's exit, and the day's limit stored in the market is not
//! changed by it, so thinning a pool for a moment does not hold lending down afterwards. What it
//! catches is a pool emptied between the keeper's hourly writes (liquidity pulled).
//!
//! Not here yet: interest. Devnet only, unaudited.
//!
//! Instructions (first byte):
//! - 0 init: [authority (signer, writable), market (writable), collateral mint, loan mint,
//!   collateral vault, loan vault, system program], data: feed keeper (32), feed mint (32: the
//!   token whose entry the market reads; the collateral mint itself on mainnet, a mainnet token's
//!   entry for a devnet test mint), max price age (u64 s), max jump (u16 bps). The vaults are token
//!   accounts owned by the market's address.
//! - 1 post price: [authority (signer), market (writable)], data: USD e6 per whole token (u64).
//! - 2 rearm: [authority (signer), market (writable)], data: the same.
//! - 3 deposit: [owner (signer, writable), market (writable), position (writable), owner's
//!   collateral account (writable), collateral vault (writable), token program, system program],
//!   data: amount (u64). Creates the position on first use.
//! - 4 borrow: [owner (signer), market (writable), position (writable), feed entry, loan vault
//!   (writable), owner's loan account (writable), token program], data: amount (u64).
//! - 5 repay: [owner (signer), market, position (writable), owner's loan account (writable), loan
//!   vault (writable), token program], data: amount (u64).
//! - 6 withdraw: [owner (signer), market (writable), position (writable), feed entry, collateral
//!   vault (writable), owner's collateral account (writable), token program], data: amount (u64).
//!   With no debt the feed entry is not read (pass any account).
//! - 7 liquidate: [liquidator (signer), market (writable), position (writable), feed entry,
//!   liquidator's loan account (writable), loan vault (writable), collateral vault (writable),
//!   liquidator's collateral account (writable), token program], data: amount to repay (u64),
//!   the position's owner (32).
//! - 8 set pools: [authority (signer, writable), market (writable), pools (writable: PDA
//!   ["pools", market]), system program], data: count (u8, 1 to 4), the pool addresses (32 each,
//!   distinct). Only for a market whose feed mint
//!   is its collateral mint. Once set, borrow takes after its seven accounts the pools account and,
//!   for each pool in order, the pool and its token vault.

#![allow(unexpected_cfgs)]

use pinocchio::{
    account_info::AccountInfo,
    instruction::{Seed, Signer},
    program_error::ProgramError,
    pubkey::{find_program_address, Pubkey},
    sysvars::{clock::Clock, rent::Rent, Sysvar},
    ProgramResult,
};
use pinocchio_system::instructions::{Allocate, Assign, CreateAccount, Transfer as SolTransfer};
use pinocchio_token::{
    instructions::Transfer,
    state::{Mint, TokenAccount},
};
use price_guard::{JumpLatch, Rolling};

#[cfg(not(feature = "no-entrypoint"))]
mod entry {
    pinocchio::program_entrypoint!(crate::process);
    pinocchio::default_allocator!();
    pinocchio::default_panic_handler!();
}

/// The pump AMM (pumpswap) program, mainnet and devnet.
pub const PUMP_AMM: Pubkey = pinocchio_pubkey::pubkey!("pAMMBay6oceH9fJKBRHGP5D4bD4sWpmSwMn52FMfXEA");
/// Anchor's discriminator for the pump AMM's `Pool` account.
pub const PUMP_POOL_DISC: [u8; 8] = [0xf1, 0x9a, 0x6d, 0x04, 0x11, 0xb1, 0x6d, 0xbc];
// `Pool` layout after the discriminator: bump (u8), index (u16), creator, base mint, quote mint,
// lp mint, base vault, quote vault (32 each), lp supply (u64), coin creator (32). Read from mainnet
// pool 9qKxzRejsV6Bp2zkefXWCbGvg61c3hHei7ShXJ4FythA (PENGU/SOL), lend/tests/fixtures/.
const PP_BASE_MINT: usize = 43;
const PP_QUOTE_MINT: usize = 75;
const PP_BASE_VAULT: usize = 139;
const PP_QUOTE_VAULT: usize = 171;
const PP_MIN_LEN: usize = 211;
/// `virtual_quote_reserves` (i128, signed), appended after coin creator, is_mayhem_mode and
/// is_cashback_coin; read as 0 on pools written before it. Sales are priced on the vault balance
/// plus this (pump-public-docs, NEGATIVE_VIRTUAL_QUOTE_RESERVES.md).
const PP_VIRTUAL_QUOTE: usize = 245;

/// Meteora DLMM, mainnet and devnet.
pub const DLMM: Pubkey = pinocchio_pubkey::pubkey!("LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo");
pub const DLMM_PAIR_DISC: [u8; 8] = [0x21, 0x0b, 0x31, 0x62, 0xb5, 0x65, 0xb1, 0x0d];
pub const DLMM_ARRAY_DISC: [u8; 8] = [0x5c, 0x8e, 0x5c, 0xdc, 0x05, 0x94, 0x46, 0xb5];
// `LbPair` (904 bytes): static parameters, variable parameters, then the pair. Read from mainnet
// pair 4XtavTkbwQpoTiQWswbyvBF3z4Cj5CjjfGGiDMZFk116 (CLAUDIA/SOL), lend/tests/fixtures/.
const LB_LEN: usize = 904;
const LB_BASE_FACTOR: usize = 8; // u16
const LB_FILTER: usize = 10; // u16 s
const LB_DECAY: usize = 12; // u16 s
const LB_REDUCTION: usize = 14; // u16 bps
const LB_VFC: usize = 16; // u32 variable fee control
const LB_MAX_VA: usize = 20; // u32
const LB_POWER: usize = 34; // u8 base fee power factor
const LB_COLLECT_FEE_MODE: usize = 36; // u8: 0 the fee comes off the input (the only mode counted), 1 off y
const LB_VA: usize = 40; // u32 volatility accumulator
const LB_VREF: usize = 44; // u32 volatility reference
const LB_IREF: usize = 48; // i32 index reference
const LB_LAST: usize = 56; // i64 last update
const LB_ACTIVE: usize = 76; // i32
const LB_BIN_STEP: usize = 80; // u16
const LB_STATUS: usize = 82; // u8, 0 enabled
const LB_ACTIVATION_TYPE: usize = 86; // u8, 0 slot, 1 unix time
const LB_X_MINT: usize = 88;
const LB_Y_MINT: usize = 120;
const LB_RESERVE_X: usize = 152;
const LB_RESERVE_Y: usize = 184;
const LB_ACTIVATION_POINT: usize = 816; // u64
// `BinArray` (10,136 bytes): index (i64), version, lb pair, 70 bins of 144 bytes: amount x, amount
// y (u64 each), price (u128 Q64.64, y atoms per x atom), ...
const BA_LEN: usize = 10_136;
const BA_INDEX: usize = 8;
const BA_PAIR: usize = 24;
const BA_BINS: usize = 56;
const BIN_LEN: usize = 144;
const BINS_PER_ARRAY: i64 = 70;
const DLMM_FEE_PRECISION: u128 = 1_000_000_000;
const DLMM_MAX_FEE: u128 = 100_000_000;

/// Quote tokens deep enough that the token side is what limits a sale (the model's DEEP_QUOTES).
pub const DEEP_QUOTES: [Pubkey; 3] = [
    pinocchio_pubkey::pubkey!("So11111111111111111111111111111111111111112"),
    pinocchio_pubkey::pubkey!("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"),
    pinocchio_pubkey::pubkey!("Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB"),
];
pub const TOKEN_PROGRAMS: [Pubkey; 2] = [
    pinocchio_pubkey::pubkey!("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"),
    pinocchio_pubkey::pubkey!("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb"),
];
/// The live exit is what sells at no more than this average loss, as the feed's exit (5%).
pub const LIVE_LOSS_BPS: u16 = 500;
pub const MAX_POOLS: usize = 4;
/// The most bin arrays read from one DLMM pair (70 bins each).
pub const MAX_BIN_ARRAYS: usize = 8;

/// Sellable's feed program (feed/), devnet.
pub const FEED_PROGRAM: Pubkey = pinocchio_pubkey::pubkey!("8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");
/// The feed's keeper rewrites a token hourly while the board shows it; older than this, no lending.
pub const MAX_FEED_AGE: u64 = 2 * 3600;
/// The daily lending limit's window.
pub const DAY: u64 = 86_400;
/// The loan mint has 6 decimals: one atom is one micro-dollar.
pub const LOAN_DECIMALS: u8 = 6;

pub const MARKET_SEED: &[u8] = b"market";
pub const POSITION_SEED: &[u8] = b"position";
pub const POOLS_SEED: &[u8] = b"pools";
pub const POOLS_MAGIC: [u8; 8] = *b"SELLPOOL";
pub const MARKET_MAGIC: [u8; 8] = *b"SELLLEND";
pub const POSITION_MAGIC: [u8; 8] = *b"SELLPOS\0";
pub const VERSION: u8 = 2;

/// Custom errors.
pub const ERR_NO_FEED: u32 = 0x5e31; // no genuine, fresh entry giving the token a market
pub const ERR_STALE_PRICE: u32 = 0x5e32;
pub const ERR_OVER_LTV: u32 = 0x5e33;
pub const ERR_OVER_CAP: u32 = 0x5e34; // the market holds more collateral than the feed's cap
pub const ERR_OVER_DAILY: u32 = 0x5e35; // past the day's lending limit (the exit)
pub const ERR_JUMP: u32 = 0x5e36;
pub const ERR_BAD_ACCOUNT: u32 = 0x5e37;
pub const ERR_OVER_DEBT: u32 = 0x5e38;
pub const ERR_HEALTHY: u32 = 0x5e39; // the position is within its liquidation threshold
pub const ERR_OVER_LIVE: u32 = 0x5e3a; // past what the registered pools take now

// Market layout.
const M_BUMP: usize = 9;
const M_DECIMALS: usize = 10;
const M_AUTHORITY: usize = 16;
const M_COLL_MINT: usize = 48;
const M_LOAN_MINT: usize = 80;
const M_KEEPER: usize = 112;
const M_FEED_MINT: usize = 144;
const M_COLL_VAULT: usize = 176;
const M_LOAN_VAULT: usize = 208;
const M_PRICE: usize = 240;
const M_PRICE_AT: usize = 248;
const M_MAX_AGE: usize = 256;
const M_MAX_JUMP: usize = 264;
const M_TOTAL: usize = 272;
const M_LATCH: usize = 280;
const M_ROLLING: usize = M_LATCH + JumpLatch::LEN;
const M_LIQ_THRESHOLD: usize = M_ROLLING + Rolling::LEN; // u16 bps, last read from the feed
const M_LIQ_BONUS: usize = M_LIQ_THRESHOLD + 2; // u16 bps, last read from the feed
const M_POOLS: usize = M_LIQ_BONUS + 2; // u8, 1 once pools are registered (was spare, zero)
pub const MARKET_LEN: usize = M_LIQ_BONUS + 6;

// Pools layout (PDA ["pools", market]).
const L_BUMP: usize = 9;
const L_COUNT: usize = 10;
const L_PUMP_FEE: usize = 12; // u16 bps: the most a pump AMM sale pays in all
const L_MARKET: usize = 16;
const L_POOLS: usize = 48;
pub const POOLS_LEN: usize = L_POOLS + 32 * MAX_POOLS;

// Position layout.
const P_BUMP: usize = 9;
const P_MARKET: usize = 16;
const P_OWNER: usize = 48;
const P_COLLATERAL: usize = 80;
const P_DEBT: usize = 88;
pub const POSITION_LEN: usize = 96;

fn u64_at(d: &[u8], o: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&d[o..o + 8]);
    u64::from_le_bytes(b)
}
fn put_u64(d: &mut [u8], o: usize, v: u64) {
    d[o..o + 8].copy_from_slice(&v.to_le_bytes());
}
fn key_at(d: &[u8], o: usize) -> Pubkey {
    let mut k = [0u8; 32];
    k.copy_from_slice(&d[o..o + 32]);
    k
}
fn amount_arg(data: &[u8]) -> Result<u64, ProgramError> {
    if data.len() != 9 {
        return Err(ProgramError::InvalidInstructionData);
    }
    Ok(u64_at(data, 1))
}
fn err(code: u32) -> ProgramError {
    ProgramError::Custom(code)
}

/// The value of `atoms` of the collateral in USD e6, at `price_e6` per whole token.
pub fn value_e6(atoms: u64, price_e6: u64, decimals: u8) -> u64 {
    let v = atoms as u128 * price_e6 as u128 / 10u128.pow(decimals as u32);
    v.min(u64::MAX as u128) as u64
}

/// Most a position may owe: its collateral's value times the max LTV.
pub fn max_debt(value_e6: u64, max_ltv_bps: u16) -> u64 {
    (value_e6 as u128 * max_ltv_bps as u128 / 10_000) as u64
}

/// The market as read from its account.
pub struct Market {
    pub bump: u8,
    pub decimals: u8,
    pub authority: Pubkey,
    pub collateral_mint: Pubkey,
    pub loan_mint: Pubkey,
    pub feed_keeper: Pubkey,
    pub feed_mint: Pubkey,
    pub collateral_vault: Pubkey,
    pub loan_vault: Pubkey,
    pub price_e6: u64,
    pub price_at: u64,
    pub max_price_age: u64,
    pub max_jump_bps: u16,
    pub total_collateral: u64,
    pub latch: JumpLatch,
    pub rolling: Rolling,
    pub liq_threshold_bps: u16,
    pub liq_bonus_bps: u16,
    pub has_pools: bool,
}

pub fn read_market(d: &[u8]) -> Option<Market> {
    if d.len() != MARKET_LEN || d[..8] != MARKET_MAGIC || d[8] != VERSION {
        return None;
    }
    Some(Market {
        bump: d[M_BUMP],
        decimals: d[M_DECIMALS],
        authority: key_at(d, M_AUTHORITY),
        collateral_mint: key_at(d, M_COLL_MINT),
        loan_mint: key_at(d, M_LOAN_MINT),
        feed_keeper: key_at(d, M_KEEPER),
        feed_mint: key_at(d, M_FEED_MINT),
        collateral_vault: key_at(d, M_COLL_VAULT),
        loan_vault: key_at(d, M_LOAN_VAULT),
        price_e6: u64_at(d, M_PRICE),
        price_at: u64_at(d, M_PRICE_AT),
        max_price_age: u64_at(d, M_MAX_AGE),
        max_jump_bps: u16::from_le_bytes([d[M_MAX_JUMP], d[M_MAX_JUMP + 1]]),
        total_collateral: u64_at(d, M_TOTAL),
        latch: JumpLatch::from_bytes(d[M_LATCH..M_ROLLING].try_into().unwrap()),
        rolling: Rolling::from_bytes(d[M_ROLLING..M_LIQ_THRESHOLD].try_into().unwrap()),
        liq_threshold_bps: u16::from_le_bytes([d[M_LIQ_THRESHOLD], d[M_LIQ_THRESHOLD + 1]]),
        liq_bonus_bps: u16::from_le_bytes([d[M_LIQ_BONUS], d[M_LIQ_BONUS + 1]]),
        has_pools: d[M_POOLS] != 0,
    })
}

fn load_market(program_id: &Pubkey, market: &AccountInfo) -> Result<Market, ProgramError> {
    if !market.is_owned_by(program_id) {
        return Err(ProgramError::IllegalOwner);
    }
    let d = market.try_borrow_data()?;
    read_market(&d).ok_or(ProgramError::InvalidAccountData)
}

/// The position for (market, owner), checked by owner, magic, market and owner fields and address.
fn load_position(program_id: &Pubkey, position: &AccountInfo, market: &Pubkey, owner: &Pubkey) -> Result<(u64, u64), ProgramError> {
    if !position.is_owned_by(program_id) {
        return Err(ProgramError::IllegalOwner);
    }
    let d = position.try_borrow_data()?;
    if d.len() != POSITION_LEN || d[..8] != POSITION_MAGIC || key_at(&d, P_MARKET) != *market || key_at(&d, P_OWNER) != *owner {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let at = pinocchio::pubkey::create_program_address(&[POSITION_SEED, market, owner, &[d[P_BUMP]]], program_id)?;
    if at != *position.key() {
        return Err(ProgramError::InvalidSeeds);
    }
    Ok((u64_at(&d, P_COLLATERAL), u64_at(&d, P_DEBT)))
}

fn store_position(position: &AccountInfo, collateral: u64, debt: u64) -> ProgramResult {
    let mut d = position.try_borrow_mut_data()?;
    put_u64(&mut d, P_COLLATERAL, collateral);
    put_u64(&mut d, P_DEBT, debt);
    Ok(())
}

/// What the feed allows now for this market's token, or `ERR_NO_FEED`.
struct Limits {
    ltv: u16,
    cap_e6: u64,
    exit_e6: u64,
    /// Liquidation threshold: the higher of the max LTV and one minus the maintenance margin.
    liq_threshold: u16,
    /// Liquidation bonus: the feed's liquidation fee.
    liq_bonus: u16,
}

fn feed_limits(feed: &AccountInfo, m: &Market, now: u64) -> Result<Limits, ProgramError> {
    let f = sellable_feed::read_account(feed, &FEED_PROGRAM, &m.feed_keeper, &m.feed_mint).ok_or(err(ERR_NO_FEED))?;
    let age = now.saturating_sub(f.updated_unix.max(0) as u64);
    if f.entry.verdict != sellable_feed::verdict::MARKET || age > MAX_FEED_AGE || f.entry.max_ltv_bps == 0 {
        return Err(err(ERR_NO_FEED));
    }
    let e = f.entry;
    Ok(Limits {
        ltv: e.max_ltv_bps,
        cap_e6: e.oi_cap_usd_e6,
        exit_e6: e.exit_usd_e6,
        liq_threshold: e.max_ltv_bps.max(10_000u16.saturating_sub(e.maintenance_margin_bps)).min(10_000),
        liq_bonus: e.liquidation_fee_bps.min(5_000),
    })
}

fn store_liq_terms(market: &AccountInfo, l: &Limits) -> ProgramResult {
    let mut d = market.try_borrow_mut_data()?;
    d[M_LIQ_THRESHOLD..M_LIQ_THRESHOLD + 2].copy_from_slice(&l.liq_threshold.to_le_bytes());
    d[M_LIQ_BONUS..M_LIQ_BONUS + 2].copy_from_slice(&l.liq_bonus.to_le_bytes());
    Ok(())
}

const Q64: u128 = 1 << 64;

/// ceil(a · k / 2^64) for a Q64.64 `k`. (With a and k's high half below 2^64 the sum stays below
/// 2^128; checked all the same.)
fn mul_q64_ceil(a: u64, k: u128) -> Option<u128> {
    let (hi, lo) = (k >> 64, k & (Q64 - 1));
    let low = (a as u128 * lo).div_ceil(Q64);
    (a as u128).checked_mul(hi)?.checked_add(low)
}

/// The token side of a pump AMM pool and its effective quote reserves, or None when it cannot be
/// sold into (a frozen vault, nothing in it). Anything that does not match: refused.
#[inline(never)]
fn pump_pool(pool: &AccountInfo, base: &AccountInfo, quote: &AccountInfo, mint: &Pubkey) -> Result<(Option<(u64, u64)>, Pubkey), ProgramError> {
    let p = pool.try_borrow_data()?;
    if p.len() < PP_MIN_LEN || p[..8] != PUMP_POOL_DISC || key_at(&p, PP_BASE_MINT) != *mint || key_at(&p, PP_BASE_VAULT) != *base.key() || key_at(&p, PP_QUOTE_VAULT) != *quote.key() {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let quote_mint = key_at(&p, PP_QUOTE_MINT);
    let x = vault_amount(base, mint, pool.key())?;
    let y = vault_amount(quote, &quote_mint, pool.key())?;
    let v: i128 = if p.len() >= PP_VIRTUAL_QUOTE + 16 { i128::from_le_bytes(p[PP_VIRTUAL_QUOTE..PP_VIRTUAL_QUOTE + 16].try_into().unwrap()) } else { 0 };
    let y_eff = (y.unwrap_or(0) as i128).saturating_add(v).clamp(0, u64::MAX as i128) as u64;
    Ok((match x {
        Some(x) if x > 0 && y.is_some() && y_eff > 0 => Some((x, y_eff)),
        _ => None,
    }, quote_mint))
}

/// A token account of `mint` owned by `owner` (Token or Token-2022: the same first 165 bytes): its
/// balance, or None when it is frozen.
fn vault_amount(vault: &AccountInfo, mint: &Pubkey, owner: &Pubkey) -> Result<Option<u64>, ProgramError> {
    if !TOKEN_PROGRAMS.iter().any(|t| vault.is_owned_by(t)) {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let v = vault.try_borrow_data()?;
    if v.len() < 165 || key_at(&v, 0) != *mint || key_at(&v, 32) != *owner {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    match v[108] {
        1 => Ok(Some(u64_at(&v, 64))),
        2 => Ok(None),
        _ => Err(err(ERR_BAD_ACCOUNT)),
    }
}

/// Tokens a pump AMM pool takes while its sale averages at least `k` (Q64.64 quote atoms per token
/// atom) after a fee of `fee_bps`: it pays y·dx/(x + dx) less the fee, an average of
/// y(1−f)/(x + dx), so dx ≤ y(1−f)/k − x. Rounded down.
pub fn pump_tokens(x: u64, y_eff: u64, fee_bps: u16, k: u128) -> u64 {
    if k == 0 || fee_bps >= 10_000 {
        return 0;
    }
    let a = y_eff as u128 * (10_000 - fee_bps) as u128 / 10_000;
    ((a << 64) / k).saturating_sub(x as u128).min(u64::MAX as u128) as u64
}

/// A DLMM pair's swap parameters, as its swap reads them.
struct Pair {
    base_factor: u128,
    filter: i64,
    decay: i64,
    reduction: u128,
    vfc: u128,
    max_va: u128,
    power: u32,
    va: u128,
    vref: u128,
    iref: i64,
    last: i64,
    active: i64,
    bin_step: u128,
}

fn read_pair(d: &[u8]) -> Pair {
    let u16_ = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]);
    let u32_ = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    Pair {
        base_factor: u16_(LB_BASE_FACTOR) as u128,
        filter: u16_(LB_FILTER) as i64,
        decay: u16_(LB_DECAY) as i64,
        reduction: u16_(LB_REDUCTION) as u128,
        vfc: u32_(LB_VFC) as u128,
        max_va: u32_(LB_MAX_VA) as u128,
        power: d[LB_POWER] as u32,
        va: u32_(LB_VA) as u128,
        vref: u32_(LB_VREF) as u128,
        iref: i32::from_le_bytes(d[LB_IREF..LB_IREF + 4].try_into().unwrap()) as i64,
        last: i64::from_le_bytes(d[LB_LAST..LB_LAST + 8].try_into().unwrap()),
        active: i32::from_le_bytes(d[LB_ACTIVE..LB_ACTIVE + 4].try_into().unwrap()) as i64,
        bin_step: u16_(LB_BIN_STEP) as u128,
    }
}

impl Pair {
    /// The references a swap starting now uses (DLMM's update_references).
    fn references(&self, now: i64) -> (u128, i64) {
        let elapsed = now.saturating_sub(self.last);
        if elapsed >= self.filter {
            let vref = if elapsed < self.decay { self.va * self.reduction / 10_000 } else { 0 };
            (vref, self.active)
        } else {
            (self.vref, self.iref)
        }
    }

    /// The fee (of 1e9) a swap pays in bin `bin`: base plus variable, the accumulator growing with
    /// each bin crossed (DLMM's update_volatility_accumulator, compute_variable_fee), capped at 10%.
    fn fee(&self, refs: (u128, i64), bin: i64) -> u128 {
        let va = (refs.0 + refs.1.abs_diff(bin) as u128 * 10_000).min(self.max_va);
        let base = self.base_factor * self.bin_step * 10 * 10u128.pow(self.power);
        let var = if self.vfc > 0 { (self.vfc * (va * self.bin_step).pow(2) + 99_999_999_999) / 100_000_000_000 } else { 0 };
        (base + var).min(DLMM_MAX_FEE)
    }
}

/// One pool as read in pass one.
#[derive(Clone, Copy)]
enum Pool {
    Pump { x: u64, y_eff: u64 },
    /// The pair's account, its x and y reserves and its bin arrays: `rest[at]`,
    /// `rest[at + 1 ..= at + 2]`, `rest[at + 3 .. at + 3 + n]`.
    Dlmm { at: usize, n: usize },
    /// Cannot be sold into now (frozen, disabled, not yet active, empty): counts nothing.
    Closed,
}

/// Walks a DLMM pair's bins from the active one down (selling x for y), in the arrays given:
/// `f(bin, amount_y, price, fee)`, until `f` says stop or the arrays end.
#[inline(never)]
fn walk_bins(pair: &Pair, arrays: &[AccountInfo], now: i64, mut f: impl FnMut(u64, u128, u128) -> bool) -> ProgramResult {
    let refs = pair.references(now);
    let mut bin = pair.active;
    for a in arrays {
        let d = a.try_borrow_data()?;
        let start = i64::from_le_bytes(d[BA_INDEX..BA_INDEX + 8].try_into().unwrap()) * BINS_PER_ARRAY;
        while bin >= start {
            let o = BA_BINS + BIN_LEN * (bin - start) as usize;
            let ay = u64_at(&d, o + 8);
            let price = u128::from_le_bytes(d[o + 16..o + 32].try_into().unwrap());
            if !f(ay, price, pair.fee(refs, bin)) {
                return Ok(());
            }
            bin -= 1;
        }
    }
    Ok(())
}

/// The DLMM pair at `rest[at]`, its x and y reserves at `rest[at + 1]` and `rest[at + 2]`, and the
/// bin arrays after them: checked, and counted as `Pool`. Both reserves are read: a reserve frozen
/// before its mint's freeze authority was revoked stays frozen, so a revoked authority proves
/// nothing.
#[inline(never)]
fn dlmm_pool(rest: &[AccountInfo], at: usize, mint: &Pubkey, clock: &Clock) -> Result<(Pool, Pubkey, usize), ProgramError> {
    let pair_acc = &rest[at];
    let d = pair_acc.try_borrow_data()?;
    // The collateral must be the pair's x token, and the fee must come off the tokens in (a pair
    // taking it off y pays less than counted here).
    if d.len() != LB_LEN || d[..8] != DLMM_PAIR_DISC || key_at(&d, LB_X_MINT) != *mint || d[LB_COLLECT_FEE_MODE] != 0 {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let quote = key_at(&d, LB_Y_MINT);
    let reserve_x = rest.get(at + 1).ok_or(ProgramError::NotEnoughAccountKeys)?;
    let reserve_y = rest.get(at + 2).ok_or(ProgramError::NotEnoughAccountKeys)?;
    if *reserve_x.key() != key_at(&d, LB_RESERVE_X) || *reserve_y.key() != key_at(&d, LB_RESERVE_Y) {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let reserves_open = vault_amount(reserve_x, mint, pair_acc.key())?.is_some() && vault_amount(reserve_y, &quote, pair_acc.key())?.is_some();
    let pair = read_pair(&d);
    let first = pair.active.div_euclid(BINS_PER_ARRAY);
    // The bin arrays of this pair that follow, consecutive from the active bin's down.
    let mut n = 0;
    while at + 3 + n < rest.len() && n < MAX_BIN_ARRAYS {
        let a = &rest[at + 3 + n];
        if !a.is_owned_by(&DLMM) {
            break;
        }
        let ad = a.try_borrow_data()?;
        if ad.len() != BA_LEN || ad[..8] != DLMM_ARRAY_DISC || key_at(&ad, BA_PAIR) != *pair_acc.key() {
            break;
        }
        if i64::from_le_bytes(ad[BA_INDEX..BA_INDEX + 8].try_into().unwrap()) != first - n as i64 {
            return Err(err(ERR_BAD_ACCOUNT));
        }
        n += 1;
    }
    if n == 0 {
        return Err(ProgramError::NotEnoughAccountKeys); // at least the active bin's array
    }
    let point = u64_at(&d, LB_ACTIVATION_POINT);
    let now_point = if d[LB_ACTIVATION_TYPE] == 0 { clock.slot } else { clock.unix_timestamp.max(0) as u64 };
    let open = d[LB_STATUS] == 0 && now_point >= point && reserves_open;
    Ok((if open { Pool::Dlmm { at, n } } else { Pool::Closed }, quote, 3 + n))
}

/// USD e6 the market's registered pools take now, valued at `price_e6`: tokens sold at no more
/// than `LIVE_LOSS_BPS` average loss against the best small sale among them (P*, the feed's
/// measure). Each pool is counted on its own against P*, so their total also averages at least
/// (1 − L)·P*: it can only be less than what a router splitting across them would sell.
/// `rest` is the borrow's accounts after its seven: the pools account, then for each registered
/// pool in order, a pump AMM pool with its base and quote vaults, or a DLMM pair with its x
/// and y reserves and its bin arrays from the active bin's down (at least that one, at most
/// `MAX_BIN_ARRAYS`). All pools
/// must share one quote token, SOL, USDC or USDT.
#[inline(never)]
fn live_exit_e6(program_id: &Pubkey, rest: &[AccountInfo], market: &Pubkey, m: &Market, price_e6: u64) -> Result<u64, ProgramError> {
    let Some((pools, accs)) = rest.split_first() else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !pools.is_owned_by(program_id) {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let d = pools.try_borrow_data()?;
    if d.len() != POOLS_LEN || d[..8] != POOLS_MAGIC || key_at(&d, L_MARKET) != *market {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let at = pinocchio::pubkey::create_program_address(&[POOLS_SEED, market, &[d[L_BUMP]]], program_id)?;
    if at != *pools.key() {
        return Err(ProgramError::InvalidSeeds);
    }
    let count = d[L_COUNT] as usize;
    let pump_fee = u16::from_le_bytes([d[L_PUMP_FEE], d[L_PUMP_FEE + 1]]);
    if count == 0 || count > MAX_POOLS {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let clock = Clock::get()?;
    let now = clock.unix_timestamp;

    // Pass one: check every pool and find the best small sale, P*.
    let mut seen = [Pool::Closed; MAX_POOLS];
    let mut quote: Option<Pubkey> = None;
    let mut best: u128 = 0;
    let mut j = 0;
    for (i, slot) in seen.iter_mut().enumerate().take(count) {
        let acc = accs.get(j).ok_or(ProgramError::NotEnoughAccountKeys)?;
        if *acc.key() != key_at(&d, L_POOLS + 32 * i) {
            return Err(err(ERR_BAD_ACCOUNT));
        }
        let (pool, q, used) = if acc.is_owned_by(&PUMP_AMM) {
            let base = accs.get(j + 1).ok_or(ProgramError::NotEnoughAccountKeys)?;
            let qv = accs.get(j + 2).ok_or(ProgramError::NotEnoughAccountKeys)?;
            let (r, q) = pump_pool(acc, base, qv, &m.collateral_mint)?;
            (r.map_or(Pool::Closed, |(x, y_eff)| Pool::Pump { x, y_eff }), q, 3)
        } else if acc.is_owned_by(&DLMM) {
            dlmm_pool(accs, j, &m.collateral_mint, &clock)?
        } else {
            return Err(err(ERR_BAD_ACCOUNT));
        };
        if !DEEP_QUOTES.contains(&q) || quote.is_some_and(|k| k != q) {
            return Err(err(ERR_BAD_ACCOUNT));
        }
        quote = Some(q);
        // A small sale's price: a pump AMM pool's before its fee, a DLMM pair's active bin after
        // its fee. Both at least what a small sale gets, so P* is never too low.
        let small = match pool {
            Pool::Pump { x, y_eff } => ((y_eff as u128) << 64) / x as u128,
            Pool::Dlmm { at, n } => {
                let pair = read_pair(&accs[at].try_borrow_data()?);
                let mut p = 0u128;
                walk_bins(&pair, &accs[at + 3..at + 3 + n], now, |_, price, fee| {
                    p = price / DLMM_FEE_PRECISION * (DLMM_FEE_PRECISION - fee) + (price % DLMM_FEE_PRECISION) * (DLMM_FEE_PRECISION - fee) / DLMM_FEE_PRECISION + 1;
                    false
                })?;
                p
            }
            Pool::Closed => 0,
        };
        best = best.max(small);
        *slot = pool;
        j += used;
    }
    if best == 0 {
        return Ok(0);
    }
    let k = (best / 10_000 * (10_000 - LIVE_LOSS_BPS) as u128) + (best % 10_000 * (10_000 - LIVE_LOSS_BPS) as u128).div_ceil(10_000);

    // Pass two: what each pool takes while its sale averages at least k = (1 − L)·P*.
    let mut tokens: u64 = 0;
    for pool in seen.iter().take(count) {
        let t = match *pool {
            Pool::Pump { x, y_eff } => pump_tokens(x, y_eff, pump_fee, k),
            Pool::Dlmm { at, n } => {
                let pair = read_pair(&accs[at].try_borrow_data()?);
                let (mut g, mut v) = (0u64, 0u128);
                walk_bins(&pair, &accs[at + 3..at + 3 + n], now, |ay, price, fee| {
                    if ay == 0 {
                        return true;
                    }
                    if price == 0 {
                        return false;
                    }
                    // Tokens in to take the bin's y, its fee on top (rounded up, as the swap does).
                    let net = ((ay as u128) << 64).div_ceil(price);
                    let Some(gross) = net.checked_mul(DLMM_FEE_PRECISION).map(|a| a.div_ceil(DLMM_FEE_PRECISION - fee)) else { return false };
                    let Some(g2) = (g as u128).checked_add(gross).filter(|s| *s < u64::MAX as u128) else { return false };
                    match mul_q64_ceil(g2 as u64, k) {
                        Some(need) if v + ay as u128 >= need => {
                            g = g2 as u64;
                            v += ay as u128;
                            true
                        }
                        _ => false,
                    }
                })?;
                g
            }
            Pool::Closed => 0,
        };
        tokens = tokens.saturating_add(t);
    }
    Ok(value_e6(tokens, price_e6, m.decimals))
}

fn fresh_price(m: &Market, now: u64) -> Result<u64, ProgramError> {
    if m.price_e6 == 0 || now > m.price_at.saturating_add(m.max_price_age) {
        return Err(err(ERR_STALE_PRICE));
    }
    Ok(m.price_e6)
}

/// A token account of `mint`, owned by `owner` (for the vaults: the market's address).
fn check_token_account(acc: &AccountInfo, mint: &Pubkey, owner: &Pubkey) -> ProgramResult {
    let t = TokenAccount::from_account_info(acc)?;
    if t.mint() != mint || t.owner() != owner {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    Ok(())
}

fn now() -> Result<u64, ProgramError> {
    Ok(Clock::get()?.unix_timestamp.max(0) as u64)
}

/// Creates the program's account at a PDA. Anyone can send lamports to an address before it is
/// created, and the system program's CreateAccount refuses an address that holds any: then top it
/// up to rent, allocate and assign instead, so a few lamports cannot block the account for good.
fn create_pda(payer: &AccountInfo, to: &AccountInfo, space: usize, program_id: &Pubkey, seeds: &[Seed]) -> ProgramResult {
    let rent = Rent::get()?.minimum_balance(space);
    let signer = [Signer::from(seeds)];
    let held = to.lamports();
    if held == 0 {
        return CreateAccount { from: payer, to, lamports: rent, space: space as u64, owner: program_id }.invoke_signed(&signer);
    }
    if held < rent {
        SolTransfer { from: payer, to, lamports: rent - held }.invoke()?;
    }
    Allocate { account: to, space: space as u64 }.invoke_signed(&signer)?;
    Assign { account: to, owner: program_id }.invoke_signed(&signer)
}

pub fn process(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    match data.first() {
        Some(&0) => init(program_id, accounts, data),
        Some(&1) => post_price(program_id, accounts, data, false),
        Some(&2) => post_price(program_id, accounts, data, true),
        Some(&3) => deposit(program_id, accounts, data),
        Some(&4) => borrow(program_id, accounts, data),
        Some(&5) => repay(program_id, accounts, data),
        Some(&6) => withdraw(program_id, accounts, data),
        Some(&7) => liquidate(program_id, accounts, data),
        Some(&8) => set_pools(program_id, accounts, data),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn init(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() != 1 + 32 + 32 + 8 + 2 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let [authority, market, coll_mint, loan_mint, coll_vault, loan_vault, _system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !authority.is_signer() || !authority.is_writable() || !market.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    let (expected, bump) = find_program_address(&[MARKET_SEED, authority.key(), coll_mint.key()], program_id);
    if expected != *market.key() {
        return Err(ProgramError::InvalidSeeds);
    }
    if market.data_len() != 0 {
        return Err(ProgramError::AccountAlreadyInitialized);
    }
    let decimals = Mint::from_account_info(coll_mint)?.decimals();
    if decimals > 18 || Mint::from_account_info(loan_mint)?.decimals() != LOAN_DECIMALS {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    check_token_account(coll_vault, coll_mint.key(), market.key())?;
    check_token_account(loan_vault, loan_mint.key(), market.key())?;
    let max_age = u64_at(data, 65);
    let max_jump = u16::from_le_bytes([data[73], data[74]]);
    if max_age == 0 || max_jump == 0 {
        return Err(ProgramError::InvalidInstructionData);
    }

    let bump_seed = [bump];
    let seeds = [Seed::from(MARKET_SEED), Seed::from(authority.key()), Seed::from(coll_mint.key()), Seed::from(&bump_seed)];
    create_pda(authority, market, MARKET_LEN, program_id, &seeds)?;

    let mut d = market.try_borrow_mut_data()?;
    d[..8].copy_from_slice(&MARKET_MAGIC);
    d[8] = VERSION;
    d[M_BUMP] = bump;
    d[M_DECIMALS] = decimals;
    d[M_AUTHORITY..M_AUTHORITY + 32].copy_from_slice(authority.key());
    d[M_COLL_MINT..M_COLL_MINT + 32].copy_from_slice(coll_mint.key());
    d[M_LOAN_MINT..M_LOAN_MINT + 32].copy_from_slice(loan_mint.key());
    d[M_KEEPER..M_KEEPER + 32].copy_from_slice(&data[1..33]);
    d[M_FEED_MINT..M_FEED_MINT + 32].copy_from_slice(&data[33..65]);
    d[M_COLL_VAULT..M_COLL_VAULT + 32].copy_from_slice(coll_vault.key());
    d[M_LOAN_VAULT..M_LOAN_VAULT + 32].copy_from_slice(loan_vault.key());
    put_u64(&mut d, M_MAX_AGE, max_age);
    d[M_MAX_JUMP..M_MAX_JUMP + 2].copy_from_slice(&max_jump.to_le_bytes());
    Ok(())
}

fn post_price(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8], rearm: bool) -> ProgramResult {
    let price = amount_arg(data)?;
    let [authority, market, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let mut m = load_market(program_id, market)?;
    if !authority.is_signer() || *authority.key() != m.authority || !market.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if price == 0 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let t = now()?;
    if rearm {
        m.latch.rearm(price, t);
    } else {
        m.latch.observe(price, m.max_jump_bps, t).map_err(|_| err(ERR_JUMP))?;
    }
    let mut d = market.try_borrow_mut_data()?;
    put_u64(&mut d, M_PRICE, price);
    put_u64(&mut d, M_PRICE_AT, t);
    d[M_LATCH..M_ROLLING].copy_from_slice(&m.latch.to_bytes());
    Ok(())
}

fn deposit(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    let amount = amount_arg(data)?;
    let [owner, market, position, owner_coll, coll_vault, _token, _system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !owner.is_signer() || !market.is_writable() || !position.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    let m = load_market(program_id, market)?;
    if *coll_vault.key() != m.collateral_vault {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    if position.data_len() == 0 {
        let (expected, bump) = find_program_address(&[POSITION_SEED, market.key(), owner.key()], program_id);
        if expected != *position.key() {
            return Err(ProgramError::InvalidSeeds);
        }
        let bump_seed = [bump];
        let seeds = [Seed::from(POSITION_SEED), Seed::from(market.key()), Seed::from(owner.key()), Seed::from(&bump_seed)];
        create_pda(owner, position, POSITION_LEN, program_id, &seeds)?;
        let mut d = position.try_borrow_mut_data()?;
        d[..8].copy_from_slice(&POSITION_MAGIC);
        d[8] = VERSION;
        d[P_BUMP] = bump;
        d[P_MARKET..P_MARKET + 32].copy_from_slice(market.key());
        d[P_OWNER..P_OWNER + 32].copy_from_slice(owner.key());
    }
    let (coll, debt) = load_position(program_id, position, market.key(), owner.key())?;
    Transfer { from: owner_coll, to: coll_vault, authority: owner, amount }.invoke()?;
    store_position(position, coll.checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?, debt)?;
    let mut d = market.try_borrow_mut_data()?;
    put_u64(&mut d, M_TOTAL, m.total_collateral.checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?);
    Ok(())
}

#[inline(never)]
fn borrow(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    let amount = amount_arg(data)?;
    let [owner, market, position, feed, loan_vault, owner_loan, _token, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !owner.is_signer() || !market.is_writable() || !position.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    let mut m = load_market(program_id, market)?;
    if *loan_vault.key() != m.loan_vault {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let (coll, debt) = load_position(program_id, position, market.key(), owner.key())?;
    let t = now()?;
    let lim = feed_limits(feed, &m, t)?;
    let (ltv, cap_e6, exit_e6) = (lim.ltv, lim.cap_e6, lim.exit_e6);
    let price = fresh_price(&m, t)?;

    // The LTV is priced for a market holding up to the feed's cap of the token.
    if value_e6(m.total_collateral, price, m.decimals) > cap_e6 {
        return Err(err(ERR_OVER_CAP));
    }
    let new_debt = debt.checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?;
    if new_debt > max_debt(value_e6(coll, price, m.decimals), ltv) {
        return Err(err(ERR_OVER_LTV));
    }
    // No day lends more than the exit. The exit moves hourly: a lower one applies at once, a higher
    // one once the day's lending has aged out (Rolling::reconfigure); until then the lower holds.
    if m.rolling.window_secs != 0 && m.rolling.cap != exit_e6 {
        let _ = m.rolling.reconfigure(exit_e6, DAY, t);
    }
    let day_cap = if m.rolling.window_secs == 0 { exit_e6 } else { m.rolling.cap };
    // What the registered pools take now: checked against, never stored as the day's limit.
    if m.has_pools {
        let live = live_exit_e6(program_id, &accounts[7..], market.key(), &m, price)?;
        if m.rolling.used(t).saturating_add(amount) > live {
            return Err(err(ERR_OVER_LIVE));
        }
    }
    m.rolling.spend(amount, day_cap, DAY, t).map_err(|_| err(ERR_OVER_DAILY))?;

    let bump_seed = [m.bump];
    let seeds = [Seed::from(MARKET_SEED), Seed::from(&m.authority), Seed::from(&m.collateral_mint), Seed::from(&bump_seed)];
    Transfer { from: loan_vault, to: owner_loan, authority: market, amount }.invoke_signed(&[Signer::from(&seeds)])?;
    store_position(position, coll, new_debt)?;
    let mut d = market.try_borrow_mut_data()?;
    d[M_ROLLING..M_LIQ_THRESHOLD].copy_from_slice(&m.rolling.to_bytes());
    drop(d);
    store_liq_terms(market, &lim)
}

fn set_pools(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() < 4 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let pump_fee = u16::from_le_bytes([data[1], data[2]]);
    let n = data[3] as usize;
    if n == 0 || n > MAX_POOLS || data.len() != 4 + 32 * n || pump_fee >= 10_000 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let [authority, market, pools, _system, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    let m = load_market(program_id, market)?;
    if !authority.is_signer() || !authority.is_writable() || *authority.key() != m.authority || !market.is_writable() || !pools.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    if m.feed_mint != m.collateral_mint {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let keys = &data[4..];
    for i in 0..n {
        for j in 0..i {
            if keys[32 * i..32 * i + 32] == keys[32 * j..32 * j + 32] {
                return Err(ProgramError::InvalidInstructionData); // a pool counted twice
            }
        }
    }
    let (expected, bump) = find_program_address(&[POOLS_SEED, market.key()], program_id);
    if expected != *pools.key() {
        return Err(ProgramError::InvalidSeeds);
    }
    if pools.data_len() == 0 {
        let bump_seed = [bump];
        let seeds = [Seed::from(POOLS_SEED), Seed::from(market.key()), Seed::from(&bump_seed)];
        create_pda(authority, pools, POOLS_LEN, program_id, &seeds)?;
    } else if !pools.is_owned_by(program_id) || pools.data_len() != POOLS_LEN {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let mut d = pools.try_borrow_mut_data()?;
    d.fill(0);
    d[..8].copy_from_slice(&POOLS_MAGIC);
    d[8] = 1;
    d[L_BUMP] = bump;
    d[L_COUNT] = n as u8;
    d[L_PUMP_FEE..L_PUMP_FEE + 2].copy_from_slice(&pump_fee.to_le_bytes());
    d[L_MARKET..L_MARKET + 32].copy_from_slice(market.key());
    d[L_POOLS..L_POOLS + 32 * n].copy_from_slice(keys);
    drop(d);
    market.try_borrow_mut_data()?[M_POOLS] = 1;
    Ok(())
}

fn repay(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    let amount = amount_arg(data)?;
    let [owner, market, position, owner_loan, loan_vault, _token, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !owner.is_signer() || !position.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    let m = load_market(program_id, market)?;
    if *loan_vault.key() != m.loan_vault {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let (coll, debt) = load_position(program_id, position, market.key(), owner.key())?;
    if amount > debt {
        return Err(err(ERR_OVER_DEBT));
    }
    Transfer { from: owner_loan, to: loan_vault, authority: owner, amount }.invoke()?;
    store_position(position, coll, debt - amount)
}

fn withdraw(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    let amount = amount_arg(data)?;
    let [owner, market, position, feed, coll_vault, owner_coll, _token, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !owner.is_signer() || !market.is_writable() || !position.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    let m = load_market(program_id, market)?;
    if *coll_vault.key() != m.collateral_vault {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let (coll, debt) = load_position(program_id, position, market.key(), owner.key())?;
    let left = coll.checked_sub(amount).ok_or(err(ERR_OVER_DEBT))?;
    if debt > 0 {
        // What stays must still carry the debt, at today's settings and a fresh price.
        let t = now()?;
        let ltv = feed_limits(feed, &m, t)?.ltv;
        let price = fresh_price(&m, t)?;
        if debt > max_debt(value_e6(left, price, m.decimals), ltv) {
            return Err(err(ERR_OVER_LTV));
        }
    }
    let bump_seed = [m.bump];
    let seeds = [Seed::from(MARKET_SEED), Seed::from(&m.authority), Seed::from(&m.collateral_mint), Seed::from(&bump_seed)];
    Transfer { from: coll_vault, to: owner_coll, authority: market, amount }.invoke_signed(&[Signer::from(&seeds)])?;
    store_position(position, left, debt)?;
    let mut d = market.try_borrow_mut_data()?;
    put_u64(&mut d, M_TOTAL, m.total_collateral.saturating_sub(amount));
    Ok(())
}

fn liquidate(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() != 1 + 8 + 32 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let amount = u64_at(data, 1);
    let owner = key_at(data, 9);
    let [liquidator, market, position, feed, liq_loan, loan_vault, coll_vault, liq_coll, _token, ..] = accounts else {
        return Err(ProgramError::NotEnoughAccountKeys);
    };
    if !liquidator.is_signer() || !market.is_writable() || !position.is_writable() {
        return Err(ProgramError::MissingRequiredSignature);
    }
    let mut m = load_market(program_id, market)?;
    if *loan_vault.key() != m.loan_vault || *coll_vault.key() != m.collateral_vault {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let (coll, debt) = load_position(program_id, position, market.key(), &owner)?;
    if amount == 0 || amount > debt {
        return Err(err(ERR_OVER_DEBT));
    }
    let t = now()?;
    // Today's terms when the feed gives them; otherwise the last ones the market read.
    if let Ok(lim) = feed_limits(feed, &m, t) {
        m.liq_threshold_bps = lim.liq_threshold;
        m.liq_bonus_bps = lim.liq_bonus;
        store_liq_terms(market, &lim)?;
    }
    let price = fresh_price(&m, t)?;
    if m.liq_threshold_bps == 0 || debt <= max_debt(value_e6(coll, price, m.decimals), m.liq_threshold_bps) {
        return Err(err(ERR_HEALTHY));
    }
    // Collateral worth what is repaid plus the bonus, or all of it if it is worth less.
    let owed_e6 = amount as u128 * (10_000 + m.liq_bonus_bps as u128) / 10_000;
    let seize = (owed_e6 * 10u128.pow(m.decimals as u32) / price as u128).min(coll as u128) as u64;

    Transfer { from: liq_loan, to: loan_vault, authority: liquidator, amount }.invoke()?;
    let bump_seed = [m.bump];
    let seeds = [Seed::from(MARKET_SEED), Seed::from(&m.authority), Seed::from(&m.collateral_mint), Seed::from(&bump_seed)];
    Transfer { from: coll_vault, to: liq_coll, authority: market, amount: seize }.invoke_signed(&[Signer::from(&seeds)])?;
    store_position(position, coll - seize, debt - amount)?;
    let mut d = market.try_borrow_mut_data()?;
    put_u64(&mut d, M_TOTAL, m.total_collateral.saturating_sub(seize));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_and_max_debt() {
        // 1,000 tokens of 6 decimals at $0.30: $300, at 54.6% LTV $163.80.
        let v = value_e6(1_000_000_000, 300_000, 6);
        assert_eq!(v, 300_000_000);
        assert_eq!(max_debt(v, 5460), 163_800_000);
        // 9 decimals, and no overflow on a large holding
        assert_eq!(value_e6(2_000_000_000, 1_500_000, 9), 3_000_000);
        assert_eq!(value_e6(u64::MAX, u64::MAX, 0), u64::MAX);
    }

    #[test]
    fn pump_tokens_is_the_models_reserve_rule_when_the_pool_is_the_best_price() {
        // k = (1 − L)·y/x and no fee: x·L/(1−L), engine/model.ts exitWidthFromReserves.
        let (x, y) = (19_000_000u64, 3_800_000u64); // price 0.2
        let k = ((y as u128) << 64) / x as u128 * 9_500 / 10_000;
        assert!(pump_tokens(x, y, 0, k).abs_diff(1_000_000) <= 1);
        // A 1% fee: y·0.99/k − x.
        assert!(pump_tokens(x, y, 100, k).abs_diff(800_000) <= 1);
        // A pool whose own price is already below k takes nothing.
        assert_eq!(pump_tokens(x, y / 2, 0, k), 0);
        assert_eq!(pump_tokens(x, y, 0, 0), 0);
    }

    #[test]
    fn mul_q64_ceil_rounds_up() {
        assert_eq!(mul_q64_ceil(3, Q64 / 2), Some(2));
        assert_eq!(mul_q64_ceil(4, Q64 / 2), Some(2));
        assert_eq!(mul_q64_ceil(u64::MAX, Q64 * 5), Some(u64::MAX as u128 * 5));
        // a < 2^64 and k's high half < 2^64: the product never passes 2^128.
        assert_eq!(mul_q64_ceil(u64::MAX, u128::MAX), Some((u64::MAX as u128) * (u64::MAX as u128) + u64::MAX as u128));
    }
}
