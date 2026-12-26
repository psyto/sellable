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
const PP_MIN_LEN: usize = 211;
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

/// Tokens a pump AMM pool holding `reserve` of them takes at no more than `loss_bps` average loss
/// against the price of a small sale, the feed's measure (engine/jupiter.ts, routerExitUsd). The
/// pool pays y·dx/(x + dx) less a fee in proportion, so against a small sale the average is
/// x/(x + dx) whatever the fee, and it stays at least 1−L while dx ≤ x·L/(1−L): the model's
/// reserve rule (engine/model.ts, exitWidthFromReserves). Rounded down.
///
/// Checked against Jupiter's quotes through each pool alone (lend/tests/fixtures/README.md): at
/// dx = x·L/(1−L) the average over a small sale's price was 0.9500 for all three pools, so x is the
/// vault's balance and the fee comes off the proceeds.
pub fn sellable_tokens(reserve: u64, loss_bps: u16) -> u64 {
    if loss_bps >= 10_000 {
        return 0;
    }
    (reserve as u128 * loss_bps as u128 / (10_000 - loss_bps) as u128) as u64
}

/// The token vault of a pump AMM pool trading the collateral against a deep quote: its balance,
/// or 0 when it is frozen. Anything else about the pool or vault that does not match: refused.
fn pool_reserve(pool: &AccountInfo, vault: &AccountInfo, mint: &Pubkey) -> Result<u64, ProgramError> {
    if !pool.is_owned_by(&PUMP_AMM) {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let p = pool.try_borrow_data()?;
    if p.len() < PP_MIN_LEN || p[..8] != PUMP_POOL_DISC || key_at(&p, PP_BASE_MINT) != *mint || !DEEP_QUOTES.contains(&key_at(&p, PP_QUOTE_MINT)) || key_at(&p, PP_BASE_VAULT) != *vault.key() {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    if !TOKEN_PROGRAMS.iter().any(|t| vault.is_owned_by(t)) {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    let v = vault.try_borrow_data()?;
    // SPL token account (Token and Token-2022 share it): mint, owner, amount, ..., state at 108.
    if v.len() < 165 || key_at(&v, 0) != *mint || key_at(&v, 32) != *pool.key() {
        return Err(err(ERR_BAD_ACCOUNT));
    }
    Ok(match v[108] {
        1 => u64_at(&v, 64),
        2 => 0, // frozen: nothing sells out of it
        _ => return Err(err(ERR_BAD_ACCOUNT)),
    })
}

/// USD e6 the market's registered pools take now at `LIVE_LOSS_BPS` average loss, valued at
/// `price_e6`. `rest` is the borrow's accounts after its seven: the pools account, then each pool
/// and its token vault in the order they were registered.
fn live_exit_e6(program_id: &Pubkey, rest: &[AccountInfo], market: &Pubkey, m: &Market, price_e6: u64) -> Result<u64, ProgramError> {
    let Some((pools, pairs)) = rest.split_first() else {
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
    let n = d[L_COUNT] as usize;
    if n == 0 || n > MAX_POOLS || pairs.len() < 2 * n {
        return Err(ProgramError::NotEnoughAccountKeys);
    }
    let mut tokens: u64 = 0;
    for i in 0..n {
        let (pool, vault) = (&pairs[2 * i], &pairs[2 * i + 1]);
        if *pool.key() != key_at(&d, L_POOLS + 32 * i) {
            return Err(err(ERR_BAD_ACCOUNT));
        }
        let r = pool_reserve(pool, vault, &m.collateral_mint)?;
        tokens = tokens.saturating_add(sellable_tokens(r, LIVE_LOSS_BPS));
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
    if data.len() < 2 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let n = data[1] as usize;
    if n == 0 || n > MAX_POOLS || data.len() != 2 + 32 * n {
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
    let keys = &data[2..];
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
    fn sellable_tokens_is_the_models_reserve_rule_and_loses_at_most_l() {
        // x·L/(1−L), engine/model.ts exitWidthFromReserves.
        assert_eq!(sellable_tokens(19_000_000, 500), 1_000_000);
        // Selling that many into a constant-product pool averages at least 1−L of a small sale's
        // price, x/(x + dx) (the fee cancels); one more atom per thousand averages less.
        for x in [26_638_118_962_556u64, 44_572_164_640_977, 1_000_000_000, 7] {
            let dx = sellable_tokens(x, 500) as f64;
            let avg = |dx: f64| x as f64 / (x as f64 + dx);
            assert!(avg(dx) >= 0.95 - 1e-12);
            if dx > 1000.0 {
                assert!(avg(dx * 1.001) < 0.95);
            }
        }
        assert_eq!(sellable_tokens(u64::MAX, 500), u64::MAX / 19);
        assert_eq!(sellable_tokens(1_000, 10_000), 0);
    }
}
