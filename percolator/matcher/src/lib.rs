//! Sellable's matcher for Percolator (percolator-prog 121d73ae): an LP quotes at the oracle price,
//! and no fill may take the LP's position past the open-interest cap its market's settings were
//! priced for. A fill that would is refused on-chain, so the whole trade fails; fills that shrink
//! the position always pass.
//!
//! Percolator calls a matcher only through TradeCpi, and an LP bound to a matcher can only be
//! traded against through it (TradeNoCpi needs the LP owner's signature). The matcher sees no
//! market account, so it keeps the LP's net position itself: the sum of the sizes it has filled.
//! Liquidation and auto-deleveraging change the position without the matcher; Percolator then
//! unbinds the LP (its matcher config is cleared), and the owner rebinds it after setting the
//! position here again (tag 6). The tracked number is the sum of the takers' sizes, i.e. the LP's
//! position with the sign flipped. Only the market's first asset is quoted.
//!
//! What it does not stop: the LP owner can still trade directly (TradeNoCpi needs the owner's
//! signature), rewrite the cap or the position, and a price rise can lift an existing position's
//! notional past the cap (fills that shrink it still pass). Create and initialize the context in
//! one transaction: an uninitialized context can be claimed by another signer.
//!
//! Derived from percolator-prog's tests/fixtures/auth_matcher (Apache-2.0): the same context
//! layout for the first 147 bytes and the same init (tag 2) and quote (tag 0) instructions, so
//! Percolator's test harness can load it in place of that fixture.
//!
//! Instructions (first byte):
//! - 2 init: [lp_owner (signer), delegate, ctx (writable), percolator program, market, lp portfolio]
//! - 0 quote one fill (called by Percolator): [delegate (signer), ctx (writable)]
//! - 3 quote a batch (called by Percolator): [delegate (signer), ctx (writable)]
//! - 6 set the tracked net position: [lp_owner (signer), ctx (writable)], data i128 LE
//! - 7 set the cap in collateral atoms (u64::MAX = no cap; 0 = no growth at all; a new context
//!   starts at 0, so nothing grows until the owner sets one) and mark it fresh now: [lp_owner (signer),
//!   ctx (writable)], data u64 LE. A keeper (percolator/keeper.ts) sends this as the token's exit
//!   widens or narrows.
//! - 8 set how many slots a cap stays fresh (0 = forever): [lp_owner (signer), ctx (writable)],
//!   data u64 LE. Once the cap is older than that, fills that would grow the position are refused
//!   (0x5e12) until the keeper sends a new one; fills that shrink it still pass.
//! - 9 read the cap from Sellable's feed (feed/): [lp_owner (signer), ctx (writable)], data keeper
//!   (32), mint (32) and the market's collateral atoms per USD (u64; 1_000_000 for USDC); all zeros
//!   turns it off. The context must be at least CTX_FEED_LEN bytes.
//!   With a feed set, Percolator must pass the token's feed account as the first account after the
//!   context (TradeCpi's matcher tail), and a fill that grows the position needs that entry to be
//!   genuine (owned by the feed program, at the keeper's address for the mint), to give the token a
//!   market, and to be fresh (written within the slots set with tag 8; 0 = no limit). The cap is
//!   then the smaller of the entry's open-interest cap (USD e6, converted to collateral atoms) and
//!   the one set with tag 7; both must be fresh, unless tag 7's is u64::MAX (no cap of its own). A missing, wrong or no-market entry lets
//!   nothing grow (0x5e13); a stale one is 0x5e12. Fills that shrink the position always pass.

#![allow(unexpected_cfgs)]

use solana_program::{
    account_info::{next_account_info, AccountInfo},
    entrypoint,
    entrypoint::ProgramResult,
    clock::Clock,
    sysvar::Sysvar,
    msg,
    program::set_return_data,
    program_error::ProgramError,
    pubkey::Pubkey,
};

entrypoint!(process);

const ABI: u32 = 3;
const FLAG_VALID: u32 = 1;
const FLAG_BACKING_FEE_CAP_SHIFT: u32 = 8;
/// Percolator's position scale: a size of POS_SCALE is one token.
pub const POS_SCALE: u128 = 1_000_000;

const CTX_STATE_OFFSET: usize = 64;
const CTX_DELEGATE_OFFSET: usize = CTX_STATE_OFFSET + 1;
const CTX_OWNER_OFFSET: usize = CTX_DELEGATE_OFFSET + 32;
const CTX_BID_SPREAD_OFFSET: usize = CTX_OWNER_OFFSET + 32;
const CTX_ASK_SPREAD_OFFSET: usize = CTX_BID_SPREAD_OFFSET + 8;
const CTX_BACKING_FEE_CAP_OFFSET: usize = CTX_ASK_SPREAD_OFFSET + 8;
const CTX_CAP_OFFSET: usize = CTX_BACKING_FEE_CAP_OFFSET + 2;
const CTX_NET_OFFSET: usize = CTX_CAP_OFFSET + 8;
const CTX_REFRESHED_OFFSET: usize = CTX_NET_OFFSET + 16;
const CTX_MAX_AGE_OFFSET: usize = CTX_REFRESHED_OFFSET + 8;
const CTX_MIN_LEN: usize = CTX_MAX_AGE_OFFSET + 8;
// The feed, if set (tag 9): a flag, the keeper and mint it was set for, and the derived address.
const CTX_FEED_FLAG_OFFSET: usize = CTX_MIN_LEN;
const CTX_FEED_KEEPER_OFFSET: usize = CTX_FEED_FLAG_OFFSET + 1;
const CTX_FEED_MINT_OFFSET: usize = CTX_FEED_KEEPER_OFFSET + 32;
const CTX_FEED_ADDR_OFFSET: usize = CTX_FEED_MINT_OFFSET + 32;
const CTX_FEED_ATOMS_OFFSET: usize = CTX_FEED_ADDR_OFFSET + 32;
pub const CTX_FEED_LEN: usize = CTX_FEED_ATOMS_OFFSET + 8;

/// Sellable's feed program (feed/), devnet.
pub const FEED_PROGRAM: Pubkey = solana_program::pubkey!("8FGT4Ae8V1VMjwXYdTpDiGAuqbBJdnxsYZtqC7DU6Yox");

/// Custom error when a fill would take the LP past its cap.
pub const ERR_OVER_CAP: u32 = 0x5e11;
/// Custom error when a fill would grow the position while the cap is stale.
pub const ERR_STALE_CAP: u32 = 0x5e12;
/// Custom error when a fill would grow the position and the feed entry is missing, not genuine,
/// or gives the token no market.
pub const ERR_NO_FEED: u32 = 0x5e13;

fn write_return(out: &mut [u8], req_id: u64, lp: u64, asset: u64, price: u64, size: i128, fee_cap: u16) {
    let flags = FLAG_VALID | ((fee_cap as u32) << FLAG_BACKING_FEE_CAP_SHIFT);
    out[0..4].copy_from_slice(&ABI.to_le_bytes());
    out[4..8].copy_from_slice(&flags.to_le_bytes());
    out[8..16].copy_from_slice(&price.to_le_bytes());
    out[16..32].copy_from_slice(&size.to_le_bytes());
    out[32..40].copy_from_slice(&req_id.to_le_bytes());
    out[40..48].copy_from_slice(&lp.to_le_bytes());
    out[48..56].copy_from_slice(&price.to_le_bytes());
    out[56..64].copy_from_slice(&asset.to_le_bytes());
}

fn process(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    match data.first() {
        Some(&2) => process_init(program_id, accounts),
        Some(&0) => process_single(program_id, accounts, data),
        Some(&3) => process_batch(program_id, accounts, data),
        Some(&6) => process_owner_set(program_id, accounts, data, CTX_NET_OFFSET, 17),
        Some(&7) => {
            process_owner_set(program_id, accounts, data, CTX_CAP_OFFSET, 9)?;
            let slot = Clock::get()?.slot;
            accounts[1].try_borrow_mut_data()?[CTX_REFRESHED_OFFSET..CTX_MAX_AGE_OFFSET].copy_from_slice(&slot.to_le_bytes());
            Ok(())
        }
        Some(&8) => process_owner_set(program_id, accounts, data, CTX_MAX_AGE_OFFSET, 9),
        Some(&9) => process_set_feed(program_id, accounts, data),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn process_init(program_id: &Pubkey, accounts: &[AccountInfo]) -> ProgramResult {
    let it = &mut accounts.iter();
    let lp_owner = next_account_info(it)?;
    let delegate = next_account_info(it)?;
    let ctx = next_account_info(it)?;
    let percolator_program = next_account_info(it)?;
    let market = next_account_info(it)?;
    let lp_portfolio = next_account_info(it)?;
    if !lp_owner.is_signer || !ctx.is_writable || ctx.owner != program_id || ctx.data_len() < CTX_MIN_LEN {
        return Err(ProgramError::InvalidAccountData);
    }
    let expected = Pubkey::find_program_address(
        &[
            b"matcher",
            market.key.as_ref(),
            lp_portfolio.key.as_ref(),
            lp_owner.key.as_ref(),
            program_id.as_ref(),
            ctx.key.as_ref(),
        ],
        percolator_program.key,
    )
    .0;
    if expected != *delegate.key {
        return Err(ProgramError::InvalidSeeds);
    }
    let mut d = ctx.try_borrow_mut_data()?;
    if d[CTX_STATE_OFFSET] != 0 {
        return Err(ProgramError::AccountAlreadyInitialized);
    }
    d[CTX_STATE_OFFSET] = 1;
    d[CTX_DELEGATE_OFFSET..CTX_OWNER_OFFSET].copy_from_slice(delegate.key.as_ref());
    d[CTX_OWNER_OFFSET..CTX_BID_SPREAD_OFFSET].copy_from_slice(lp_owner.key.as_ref());
    d[CTX_BID_SPREAD_OFFSET..CTX_MIN_LEN].fill(0);
    Ok(())
}

/// Tags 6, 7 and 8: the LP owner writes the tracked position, the cap, or how long a cap lasts.
fn process_owner_set(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8], offset: usize, len: usize) -> ProgramResult {
    if data.len() != len {
        return Err(ProgramError::InvalidInstructionData);
    }
    let it = &mut accounts.iter();
    let lp_owner = next_account_info(it)?;
    let ctx = next_account_info(it)?;
    if !lp_owner.is_signer || !ctx.is_writable || ctx.owner != program_id || ctx.data_len() < CTX_MIN_LEN {
        return Err(ProgramError::InvalidAccountData);
    }
    let mut d = ctx.try_borrow_mut_data()?;
    if d[CTX_STATE_OFFSET] != 1 || d[CTX_OWNER_OFFSET..CTX_BID_SPREAD_OFFSET] != lp_owner.key.as_ref()[..] {
        return Err(ProgramError::InvalidAccountData);
    }
    d[offset..offset + len - 1].copy_from_slice(&data[1..]);
    Ok(())
}

/// Tag 9: the LP owner points the cap at a token's feed entry, or turns the feed off.
fn process_set_feed(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() != 73 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let it = &mut accounts.iter();
    let lp_owner = next_account_info(it)?;
    let ctx = next_account_info(it)?;
    if !lp_owner.is_signer || !ctx.is_writable || ctx.owner != program_id || ctx.data_len() < CTX_FEED_LEN {
        return Err(ProgramError::InvalidAccountData);
    }
    let mut d = ctx.try_borrow_mut_data()?;
    if d[CTX_STATE_OFFSET] != 1 || d[CTX_OWNER_OFFSET..CTX_BID_SPREAD_OFFSET] != lp_owner.key.as_ref()[..] {
        return Err(ProgramError::InvalidAccountData);
    }
    if data[1..].iter().all(|&b| b == 0) {
        d[CTX_FEED_FLAG_OFFSET..CTX_FEED_LEN].fill(0);
        return Ok(());
    }
    let keeper = Pubkey::new_from_array(data[1..33].try_into().unwrap());
    let mint = Pubkey::new_from_array(data[33..65].try_into().unwrap());
    let atoms_per_usd = u64::from_le_bytes(data[65..73].try_into().unwrap());
    if atoms_per_usd == 0 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let (addr, _) = Pubkey::find_program_address(&[sellable_feed::SEED, keeper.as_ref(), mint.as_ref()], &FEED_PROGRAM);
    d[CTX_FEED_FLAG_OFFSET] = 1;
    d[CTX_FEED_KEEPER_OFFSET..CTX_FEED_MINT_OFFSET].copy_from_slice(keeper.as_ref());
    d[CTX_FEED_MINT_OFFSET..CTX_FEED_ADDR_OFFSET].copy_from_slice(mint.as_ref());
    d[CTX_FEED_ADDR_OFFSET..CTX_FEED_ATOMS_OFFSET].copy_from_slice(addr.as_ref());
    d[CTX_FEED_ATOMS_OFFSET..CTX_FEED_LEN].copy_from_slice(&atoms_per_usd.to_le_bytes());
    Ok(())
}

/// What the feed allows: `None` if the entry is missing, not genuine or gives no market (nothing
/// may grow); otherwise its cap in USD e6 and the slot it was written. `entry` is the account's
/// owner and data, if Percolator passed the expected account at all.
pub fn feed_cap(entry: Option<(&Pubkey, &[u8])>, keeper: &Pubkey, mint: &Pubkey) -> Option<(u64, u64)> {
    let (owner, data) = entry?;
    if *owner != FEED_PROGRAM {
        return None;
    }
    let f = sellable_feed::read(data)?;
    if f.keeper != keeper.to_bytes() || f.mint != mint.to_bytes() || f.entry.verdict != sellable_feed::verdict::MARKET {
        return None;
    }
    Some((f.entry.oi_cap_usd_e6, f.updated_slot))
}

/// A USD e6 amount in collateral atoms, rounded down and saturating.
pub fn cap_in_atoms(usd_e6: u64, atoms_per_usd: u64) -> u64 {
    let atoms = (usd_e6 as u128) * (atoms_per_usd as u128) / 1_000_000;
    atoms.min(u64::MAX as u128) as u64
}

fn check_ctx(program_id: &Pubkey, delegate: &AccountInfo, ctx: &AccountInfo) -> ProgramResult {
    if !delegate.is_signer || !ctx.is_writable || ctx.owner != program_id || ctx.data_len() < CTX_MIN_LEN {
        return Err(ProgramError::InvalidAccountData);
    }
    let d = ctx.try_borrow_data()?;
    if d[CTX_STATE_OFFSET] != 1 || d[CTX_DELEGATE_OFFSET..CTX_OWNER_OFFSET] != delegate.key.as_ref()[..] {
        return Err(ProgramError::InvalidAccountData);
    }
    Ok(())
}

/// Notional of a position in collateral atoms at `price` (price per token in atoms).
pub fn notional(q: i128, price: u64) -> u128 {
    q.unsigned_abs().saturating_mul(price as u128) / POS_SCALE
}

/// Whether a fill of `req` on top of the LP's tracked `net` is allowed: a fill that only shrinks
/// the position (same side, or flat) always is; one that grows it, or flips it to the other side,
/// needs a fresh cap (`stale` false) and must stay within it (0 lets nothing grow; u64::MAX means
/// no cap). Returns the position after the fill, or the error code.
pub fn fill_allowed(net: i128, req: i128, price: u64, cap: u64, stale: bool) -> Result<i128, u32> {
    let after = net.checked_add(req).ok_or(ERR_OVER_CAP)?;
    let same_side_or_flat = after == 0 || (net != 0 && (after > 0) == (net > 0));
    if same_side_or_flat && after.unsigned_abs() <= net.unsigned_abs() {
        return Ok(after);
    }
    if stale {
        return Err(ERR_STALE_CAP);
    }
    // A zero cap lets nothing grow, not even dust that rounds to zero notional; without a price
    // there is nothing to measure against.
    if cap == 0 || price == 0 {
        return Err(ERR_OVER_CAP);
    }
    if notional(after, price) <= cap as u128 {
        Ok(after)
    } else {
        Err(ERR_OVER_CAP)
    }
}

/// Whether a cap set at `refreshed` is too old at `now` for one that lasts `max_age` slots.
pub fn is_stale(refreshed: u64, now: u64, max_age: u64) -> bool {
    max_age > 0 && now.saturating_sub(refreshed) > max_age
}

/// Checks one fill against the cap and records it; returns the backing fee cap to echo. `feed` is
/// the first account after the context, if Percolator passed one.
fn take_fill(ctx: &AccountInfo, feed: Option<&AccountInfo>, oracle: u64, req: i128) -> Result<u16, ProgramError> {
    let mut d = ctx.try_borrow_mut_data()?;
    let mut cap = u64::from_le_bytes(d[CTX_CAP_OFFSET..CTX_NET_OFFSET].try_into().unwrap());
    let net = i128::from_le_bytes(d[CTX_NET_OFFSET..CTX_REFRESHED_OFFSET].try_into().unwrap());
    let refreshed = u64::from_le_bytes(d[CTX_REFRESHED_OFFSET..CTX_MAX_AGE_OFFSET].try_into().unwrap());
    let max_age = u64::from_le_bytes(d[CTX_MAX_AGE_OFFSET..CTX_MIN_LEN].try_into().unwrap());
    let now = Clock::get()?.slot;
    // The owner's cap goes stale as before; with a feed set, a cap of u64::MAX (none) cannot.
    let owner_cap = cap;
    let mut stale = is_stale(refreshed, now, max_age);
    let mut no_feed = false;
    if d.len() >= CTX_FEED_LEN && d[CTX_FEED_FLAG_OFFSET] == 1 {
        let keeper = Pubkey::new_from_array(d[CTX_FEED_KEEPER_OFFSET..CTX_FEED_MINT_OFFSET].try_into().unwrap());
        let mint = Pubkey::new_from_array(d[CTX_FEED_MINT_OFFSET..CTX_FEED_ADDR_OFFSET].try_into().unwrap());
        let addr = Pubkey::new_from_array(d[CTX_FEED_ADDR_OFFSET..CTX_FEED_ATOMS_OFFSET].try_into().unwrap());
        let atoms_per_usd = u64::from_le_bytes(d[CTX_FEED_ATOMS_OFFSET..CTX_FEED_LEN].try_into().unwrap());
        let feed = feed.filter(|a| *a.key == addr);
        let data = match feed {
            Some(a) => Some(a.try_borrow_data()?),
            None => None,
        };
        match feed_cap(feed.zip(data.as_ref()).map(|(a, d)| (a.owner, &d[..])), &keeper, &mint) {
            Some((feed_cap, slot)) => {
                cap = cap.min(cap_in_atoms(feed_cap, atoms_per_usd));
                // Both must be fresh: the entry, and the owner's own cap if it set one.
                stale = is_stale(slot, now, max_age) || (owner_cap != u64::MAX && stale);
            }
            None => {
                no_feed = true;
                cap = 0;
            }
        }
    }
    let after = fill_allowed(net, req, oracle, cap, stale).map_err(|code| {
        if no_feed {
            msg!("sellable-matcher: no genuine feed entry giving the token a market; only fills that shrink the position pass");
            return ProgramError::Custom(ERR_NO_FEED);
        }
        if code == ERR_STALE_CAP {
            msg!("sellable-matcher: the cap was set at slot {} and lasts {} slots; only fills that shrink the position pass", refreshed, max_age);
        } else {
            msg!("sellable-matcher: fill of {} would take the position to {} past the cap {}", req, net.saturating_add(req), cap);
        }
        ProgramError::Custom(code)
    })?;
    d[CTX_NET_OFFSET..CTX_REFRESHED_OFFSET].copy_from_slice(&after.to_le_bytes());
    Ok(u16::from_le_bytes(d[CTX_BACKING_FEE_CAP_OFFSET..CTX_CAP_OFFSET].try_into().unwrap()))
}

fn process_single(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() < 67 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let it = &mut accounts.iter();
    let delegate = next_account_info(it)?;
    let ctx = next_account_info(it)?;
    check_ctx(program_id, delegate, ctx)?;
    let req_id = u64::from_le_bytes(data[1..9].try_into().unwrap());
    let asset = u16::from_le_bytes(data[9..11].try_into().unwrap()) as u64;
    let lp = u64::from_le_bytes(data[11..19].try_into().unwrap());
    let oracle = u64::from_le_bytes(data[19..27].try_into().unwrap());
    let req = i128::from_le_bytes(data[27..43].try_into().unwrap());
    // One position is tracked, for the market's first asset; fills on any other are refused, or
    // a long on one asset and a short on another would cancel in the count.
    if asset != 0 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let fee_cap = take_fill(ctx, it.next(), oracle, req)?;
    let mut d = ctx.try_borrow_mut_data()?;
    write_return(&mut d[0..64], req_id, lp, asset, oracle, req, fee_cap);
    Ok(())
}

fn process_batch(program_id: &Pubkey, accounts: &[AccountInfo], data: &[u8]) -> ProgramResult {
    if data.len() < 18 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let n = data[1] as usize;
    if n == 0 || n > 16 || data.len() != 18 + n * 26 {
        return Err(ProgramError::InvalidInstructionData);
    }
    let it = &mut accounts.iter();
    let delegate = next_account_info(it)?;
    let ctx = next_account_info(it)?;
    check_ctx(program_id, delegate, ctx)?;
    let req_id = u64::from_le_bytes(data[2..10].try_into().unwrap());
    let lp = u64::from_le_bytes(data[10..18].try_into().unwrap());
    let feed = it.next();
    let mut out = [0u8; 16 * 64];
    for i in 0..n {
        let base = 18 + i * 26;
        let asset = u16::from_le_bytes(data[base..base + 2].try_into().unwrap()) as u64;
        let oracle = u64::from_le_bytes(data[base + 2..base + 10].try_into().unwrap());
        let req = i128::from_le_bytes(data[base + 10..base + 26].try_into().unwrap());
        // As for single fills: only the first asset.
        if asset != 0 {
            return Err(ProgramError::InvalidInstructionData);
        }
        let fee_cap = take_fill(ctx, feed, oracle, req)?;
        write_return(&mut out[i * 64..i * 64 + 64], req_id, lp, asset, oracle, req, fee_cap);
    }
    set_return_data(&out[..n * 64]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const P: u64 = 300_000; // $0.30 a token in collateral atoms of 1e-6 USD

    fn q_usd(usd: u128) -> i128 {
        (usd * 1_000_000 * POS_SCALE / P as u128) as i128
    }

    #[test]
    fn under_the_cap_fills_over_it_does_not() {
        let cap = 250_000 * 1_000_000;
        let net = fill_allowed(0, q_usd(100_000), P, cap, false).unwrap();
        let net = fill_allowed(net, q_usd(100_000), P, cap, false).unwrap();
        assert_eq!(fill_allowed(net, q_usd(100_000), P, cap, false), Err(ERR_OVER_CAP));
        // the other way is fine, and so is going through zero to the cap on the other side
        let net = fill_allowed(net, -q_usd(400_000), P, cap, false).unwrap();
        assert!(notional(net, P) <= cap as u128);
    }

    #[test]
    fn shrinking_always_passes_even_above_the_cap() {
        let cap = 50_000 * 1_000_000;
        let big = q_usd(80_000);
        assert!(fill_allowed(big, -q_usd(10_000), P, cap, false).is_ok());
        assert_eq!(fill_allowed(big, q_usd(1), P, cap, false), Err(ERR_OVER_CAP));
    }

    #[test]
    fn a_zero_cap_stops_growth_and_max_means_none() {
        assert_eq!(fill_allowed(0, q_usd(1), P, 0, false), Err(ERR_OVER_CAP));
        assert!(fill_allowed(q_usd(1_000), -q_usd(1_000), P, 0, false).is_ok());
        assert!(fill_allowed(0, q_usd(10_000_000), P, u64::MAX, false).is_ok());
        // dust that rounds to zero notional, and a dust flip, are still growth
        assert_eq!(fill_allowed(0, 1, P, 0, false), Err(ERR_OVER_CAP));
        assert_eq!(fill_allowed(1, -2, P, 0, false), Err(ERR_OVER_CAP));
        assert_eq!(fill_allowed(0, 1, 0, u64::MAX, false), Err(ERR_OVER_CAP));
    }

    #[test]
    fn a_stale_cap_only_lets_the_position_shrink() {
        let cap = 250_000 * 1_000_000;
        let net = q_usd(100_000);
        assert_eq!(fill_allowed(net, q_usd(1_000), P, cap, true), Err(ERR_STALE_CAP));
        assert!(fill_allowed(net, -q_usd(1_000), P, cap, true).is_ok());
        assert!(fill_allowed(0, 0, P, cap, true).is_ok());
    }

    #[test]
    fn flipping_to_the_other_side_needs_a_fresh_cap() {
        let cap = 250_000 * 1_000_000;
        let net = q_usd(100_000);
        // long 100K -> short 100K: smaller in size, but a new position on the other side
        assert_eq!(fill_allowed(net, -q_usd(200_000), P, cap, true), Err(ERR_STALE_CAP));
        assert_eq!(fill_allowed(net, -q_usd(200_000), P, 0, false), Err(ERR_OVER_CAP));
        assert_eq!(fill_allowed(-net, q_usd(200_000), P, 0, false), Err(ERR_OVER_CAP));
        // with a fresh cap it is checked like any other growth
        assert!(fill_allowed(net, -q_usd(200_000), P, cap, false).is_ok());
        assert_eq!(fill_allowed(net, -q_usd(400_000), P, cap, false), Err(ERR_OVER_CAP));
        // closing to flat still passes when stale
        assert_eq!(fill_allowed(net, -net, P, cap, true), Ok(0));
    }

    /// A feed entry's bytes as the feed program writes them.
    fn entry(keeper: &Pubkey, mint: &Pubkey, verdict: u8, cap: u64, slot: u64) -> Vec<u8> {
        let mut d = vec![0u8; sellable_feed::LEN];
        d[..8].copy_from_slice(&sellable_feed::MAGIC);
        d[8] = sellable_feed::VERSION;
        d[10] = verdict;
        d[16..48].copy_from_slice(keeper.as_ref());
        d[48..80].copy_from_slice(mint.as_ref());
        d[80..88].copy_from_slice(&slot.to_le_bytes());
        d[96..104].copy_from_slice(&cap.to_le_bytes());
        d
    }

    #[test]
    fn the_feed_must_be_genuine_and_give_a_market() {
        let (k, m) = (Pubkey::new_unique(), Pubkey::new_unique());
        let good = entry(&k, &m, 0, 50_000_000_000, 77);
        assert_eq!(feed_cap(Some((&FEED_PROGRAM, &good)), &k, &m), Some((50_000_000_000, 77)));
        assert_eq!(feed_cap(None, &k, &m), None, "no account passed");
        assert_eq!(feed_cap(Some((&Pubkey::new_unique(), &good)), &k, &m), None, "same bytes, another owner");
        assert_eq!(feed_cap(Some((&FEED_PROGRAM, &good)), &Pubkey::new_unique(), &m), None, "another keeper");
        assert_eq!(feed_cap(Some((&FEED_PROGRAM, &good)), &k, &Pubkey::new_unique()), None, "another mint");
        let none = entry(&k, &m, sellable_feed::verdict::THIN, 0, 77);
        assert_eq!(feed_cap(Some((&FEED_PROGRAM, &none)), &k, &m), None, "no market");
        assert_eq!(feed_cap(Some((&FEED_PROGRAM, &good[..100])), &k, &m), None, "short");
    }

    #[test]
    fn caps_convert_to_collateral_atoms() {
        assert_eq!(cap_in_atoms(250_000_000_000, 1_000), 250_000_000, "$250K at $0.001 an atom");
        assert_eq!(cap_in_atoms(250_000_000_000, 1_000_000), 250_000_000_000, "USDC");
        assert_eq!(cap_in_atoms(999, 1_000), 0, "rounds down");
        assert_eq!(cap_in_atoms(u64::MAX, u64::MAX), u64::MAX, "saturates");
    }

    #[test]
    fn staleness() {
        assert!(!is_stale(100, 150, 50));
        assert!(is_stale(100, 151, 50));
        assert!(!is_stale(0, u64::MAX, 0), "0 means the cap never goes stale");
    }
}
