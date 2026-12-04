fn main() {
    let key: solana_sdk::pubkey::Pubkey = std::env::args().nth(1).unwrap().parse().unwrap();
    let rpc = solana_client::rpc_client::RpcClient::new("https://api.devnet.solana.com".to_string());
    let d = rpc.get_account_data(&key).unwrap();
    let (_, g) = percolator_prog::state::read_market(&d).unwrap();
    let a = g.assets[0];
    let s = percolator_prog::state::read_asset_control_sequences(&d, 0).unwrap();
    println!("market_id {} slot {} price {} oracle {} insurance {} seq.oracle {} seq.ins {} auth_epoch {}", a.market_id, g.current_slot, a.effective_price, a.raw_oracle_target_price, g.insurance, s.oracle_observation, s.insurance_top_up, s.authority_epoch);
}
