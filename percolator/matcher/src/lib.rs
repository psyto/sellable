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
//! - 7 set the cap in collateral atoms (0 = no cap): [lp_owner (signer), ctx (writable)], data u64 LE

#![allow(unexpected_cfgs)]

use solana_program::{
    account_info::{next_account_info, AccountInfo},
    entrypoint,
    entrypoint::ProgramResult,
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
const CTX_MIN_LEN: usize = CTX_NET_OFFSET + 16;

/// Custom error when a fill would take the LP past its cap.
pub const ERR_OVER_CAP: u32 = 0x5e11;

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
        Some(&7) => process_owner_set(program_id, accounts, data, CTX_CAP_OFFSET, 9),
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

/// Tags 6 and 7: the LP owner writes the tracked position or the cap.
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

/// Whether a fill of `req` on top of the LP's tracked `net` stays allowed under `cap` (0 = none):
/// the position after the fill is within the cap, or no bigger than before.
pub fn fill_allowed(net: i128, req: i128, price: u64, cap: u64) -> Option<i128> {
    let after = net.checked_add(req)?;
    if cap == 0 || after.unsigned_abs() <= net.unsigned_abs() || notional(after, price) <= cap as u128 {
        Some(after)
    } else {
        None
    }
}

/// Checks one fill against the cap and records it; returns the backing fee cap to echo.
fn take_fill(ctx: &AccountInfo, oracle: u64, req: i128) -> Result<u16, ProgramError> {
    let mut d = ctx.try_borrow_mut_data()?;
    let cap = u64::from_le_bytes(d[CTX_CAP_OFFSET..CTX_NET_OFFSET].try_into().unwrap());
    let net = i128::from_le_bytes(d[CTX_NET_OFFSET..CTX_MIN_LEN].try_into().unwrap());
    let after = fill_allowed(net, req, oracle, cap).ok_or_else(|| {
        msg!("sellable-matcher: fill of {} would take the position to {} past the cap {}", req, net.saturating_add(req), cap);
        ProgramError::Custom(ERR_OVER_CAP)
    })?;
    d[CTX_NET_OFFSET..CTX_MIN_LEN].copy_from_slice(&after.to_le_bytes());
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
    let fee_cap = take_fill(ctx, oracle, req)?;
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
        let fee_cap = take_fill(ctx, oracle, req)?;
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
        let net = fill_allowed(0, q_usd(100_000), P, cap).unwrap();
        let net = fill_allowed(net, q_usd(100_000), P, cap).unwrap();
        assert!(fill_allowed(net, q_usd(100_000), P, cap).is_none());
        // the other way is fine, and so is going through zero to the cap on the other side
        let net = fill_allowed(net, -q_usd(400_000), P, cap).unwrap();
        assert!(notional(net, P) <= cap as u128);
    }

    #[test]
    fn shrinking_always_passes_even_above_the_cap() {
        let cap = 50_000 * 1_000_000;
        let big = q_usd(80_000);
        assert!(fill_allowed(big, -q_usd(10_000), P, cap).is_some());
        assert!(fill_allowed(big, q_usd(1), P, cap).is_none());
    }

    #[test]
    fn no_cap_means_no_limit() {
        assert!(fill_allowed(0, q_usd(10_000_000), P, 0).is_some());
    }
}
