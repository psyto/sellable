# NEXT

## Colosseum Eternal: 発行直後のトークンに倍率をかける市場(2026-12-29 本人決定)

狙い: sellable を「perp の場に設定を渡すデータ」から、**自分が取引の場になる**ほうへ進める。上限(建玉の cap・倍率)は「今売り切れる量」の実測で決める。本人の言葉は「攻め・斬新」。
memory: `project_eternal_idea_1229`。

### ここまでの決定と理由
- 型は新しい venue にする。Colosseum の入賞は venue 型が多い(Squeeze=Radar DeFi 1st、over.computer、Hence、Dropset、Privora)。株トークンの週末は CWF で 9 件ほど出て、入賞は 0。
- 先行作: 長い尾の perp の Percolator Trade(Frontier・CWF)・Uranus DEX・Perpes.fun は、どれも入賞なし。上限を実測の出口で動かす作品は見つからなかった。
- 前からある物(使い回せる): 出口の幅のモデル・hard stop・Percolator の InitMarket の値・devnet の feed(`8FGT4A…`)・fill ごとに cap を読む matcher(`5gnPet…`)・keeper・USELESS の暴落の再生。Eternal は前の作品の続きを認めている。sprint で見るのは新しい進みなので、前からの物は「Anything else judges should know」に分けて書く。
- sprint: **2027-03-01(月)〜03-28**(開始の締切は 03-21)。Elysium(01-21〜02-04)と Arbitrum Open House(02-08〜28)の後。

### 4 週の中身(案)
1. 1 週目: 発行直後(pump の卒業など)のトークンについて、今売り切れる量と出せる倍率を秒単位で出す画面。
2. 2 週目: 建てる・閉じる・清算するまで通す。清算の売りが出口の幅に収まることを示す。
3. 3 週目: 外の人に使ってもらう(下の「未解決」の 1 で形が決まる)。
4. 4 週目: 数字(外の取引の件数と額、清算で穴が出なかったか)とピッチ。

### 未解決の問い
1. **本物のお金で動かすか**(本人の判断): Percolator の README は「監査なし・本番と本物のお金に使うな」と書いている(percolator-prog、最後の push は 2026-11-24)。私の推奨: sprint の間は devnet に置き、値段は mainnet の実物を使う。ウォレットに入れたお金は使わない紙の取引にし、順位表をつける。mainnet は監査か上流の扱いが決まってから。
2. **値段の速さ**: feed は 1 時間ごとで、Percolator は trade の前に新しい oracle の値を要る。発行直後のトークンでは、プールの値段を秒〜分で押す keeper が要る。
3. **hard stop と発行直後の相性**: 上位 10 人で 5 割超・$10K 未満は市場を出さない。発行直後のトークンの多くはここで止まりうる。止まる割合を pump の卒業の記録で数え、規則を変えるかを決める。
   - **12-29 数えた**(公開の board の記録 17 日分、12-06〜12-22、各トークンの最初の判定): 280 個のうち市場が出たのは 17 個(6%)。pump のトークンでは 189 個のうち 9 個(5%)。止まった理由は「$100K を超えるプールがない」が 203 個で一番多い(`engine/live.ts:76`・`engine/chain-live.ts:100`)。ほかは thin 24・holders 22・mint-authority 14。市場が出た 15 個の最大倍率は、中央値 4.0 倍・最大 4.9 倍。
   - → 今の規則のままだと「発行直後に倍率」はほぼ出せない。sprint で決める事: $100K の線を下げ、建玉の cap を小さくして出すか(cap は出口の幅で決まるので、小さいプールでも小さい市場は理屈の上で作れる)。線を下げたときの 72 時間後の結果は track record で確かめる。
4. 前提の詰まり(下の節と同じ): 上位 10 人の保有率に要る鍵つきの RPC がまだない。`depth` の切り出しは data.fabrknt.com 移行待ち。

### 12-29 $100K の線を外したらどうなるか(track record の 278 個、最初の判定の時のプールの大きさで分けた)
売り切れる量は、プールの片側に定数積を当てた推定で、Jupiter で測った値ではない。

| プール | 個数 | 5% の損で売れる量 | 20% の損で売れる量 | 72h の最安値(中央値) | 半値以下 | 72h 後(中央値) |
|---|---|---|---|---|---|---|
| $25K 未満 | 80 | 約 $380 | 約 $1,800 | −82% | 55/61 | −77% |
| $25K〜50K | 71 | 約 $930 | 約 $4,400 | −82% | 51/58 | −69% |
| $50K〜100K | 52 | 約 $1,700 | 約 $8,300 | −80% | 28/41 | −71% |
| $100K 以上 | 75 | 約 $7,100 | 約 $33,600 | −18% | 14/68 | −9% |

- $100K の線は、たまたまの値ではない。−80% の群と −18% の群を分けている。線より下で倍率の買いを出すと、ほぼ全員が 3 日以内に清算される。建玉の上限も $400〜1,700 で、市場として小さすぎる。
- 裏返すと、発行直後のトークンで勝つのは**売り**の側。今は借りる先がないので、発行直後のトークンは空売りできない。
- 本人に聞く問い: 「倍率の買いの場」をやめて、**発行直後のトークンを空売りできる場**に向きを変えるか。上限は買い戻しの側の出口で決める(売りが清算されたら、プールで買い戻す)。相手(買いの側)を誰が持つか、名指し検索はまだ。

### 12-29 名指し検索: 場そのものは出荷済み
- **Lavarage**(lavarage.xyz・docs は lavarage-api.readme.io、2026-06-26 更新): どの Solana のトークンも最大 20 倍、買いと売りの両方。売りは USDC の証拠金でトークンを借り、Jupiter で売る。条件は貸す人が自分で決める。docs に oracle も、厚さで決める上限も書かれていない。2024-02 から動いていて、自己申告で取引量 $200M・トレーダー 1 万人超・トークン 5,000 種超。報道の見出しは「From Day-One Launches」。出たばかりの小さいトークンで実際に売れるかは docs で未確認。
- Pump.fun の perp(2026-10〜)は Hyperliquid の銘柄を取り次ぐもので、出たばかりのトークンを 1 つずつは扱わない。
- Colosseum: Umber(CWF・卒業した pump のトークンの買いと売り)・MemeLend(Cypherpunk・発行+貸付+空売り)・Levera(CWF・2 倍)・RugRoulette/Survive.fun(生き残りに賭ける)。どれも入賞なし。
- → 違いを出せるのは「上限を売り切れる量の実測で決める」点だけ。ただ、これは貸す人を守る側の仕組み。向きは本人と決め直す。

### 12-29 売りの側の危険: 72h の高値(同じ 278 個、CoinGecko の時間足の高値、最初の判定の時間の終値に対して)
| プール | 個数 | 72h の最高値(中央値) | +50% 以上 | 2 倍以上 | 72h 後(中央値) |
|---|---|---|---|---|---|
| $25K 未満 | 79 | +34% | 28 | 17 | −76% |
| $25K〜50K | 71 | +40% | 28 | 15 | −71% |
| $50K〜100K | 52 | +51% | 27 | 14 | −64% |
| $100K 以上 | 76 | +15% | 15 | 8 | −9% |
- 線より下のトークンは、最後は −70% 前後でも、途中で 4 割ほどが +50% 以上、2 割ほどが 2 倍以上に上がる。倍率をかけた売りは、最後に勝つ前に半分ほどが清算される。倍率なしの売りでも 2 割は踏まれる。
- → 発行直後のトークンの場は、買いも売りも構造的に弱い。しかも Lavarage がすでに出している。Eternal の案としては止めるのを推奨。
- 次の向きの推奨(本人の判断待ち): Lavarage の上で、sellable のモデルで条件を決める**貸し手の pool** を開き、他の人も預けられるようにする(Lavarage は「他の人が自分の pool に預けるのを許すか」を貸し手が選べる)。流量は Lavarage の利用者のもの、条件は実測の出口。稼ぎは利息と清算。

### 12-29 Lavarage の貸し手の実態(公開 API `GET https://api.lavarage.xyz/api/v1/offers`、鍵なし、12:00 UTC ごろ)
- 貸し手が決められる物(docs): offer ごとに担保のトークン・年利(0〜255%)・openLtv・maxExposure・Switchboard の feedId。清算の LTV は vault ごと。REST の API(`x-lp-api-key`、Privy の委任で Lavarage の側が署名)で作る・変えるができる。他の人が自分の pool に預ける仕組みは docs に無い(預けられるのは Lavarage の SOL と USDC の vault だけ)。program `1avaAUcjccXCjSZzwUvB2gS3DzkkieV2Mw8CjdN65uu`。2024-04 に Code4rena の監査あり。
- 今出ている買いの offer: 70 件・トークン 36 種・貸し手 3 つ(うち 2 つで 69 件)。**ほぼ全部が同じ条件**=openLtv 75%・最大 3.9 倍・年利 100%・上限 約 $590。cbBTC にも、数日前に出た pump のトークンにも同じ条件。売りの offer は 0 件。
- API の値で今貸されている額(currentExposure)の合計は **約 $1,200**。offer はどれも 12-21〜29 に作られている。
- → 「トークンごとに条件を変える貸し手」の空きは本物。ただ、Lavarage の上の流量が小さすぎて、そこで貸しても売上にならない(年利 100% で $1,200 なら 1 日 $3)。貸し手の pool の案も止めるのを推奨。
- 残る強い事実: Lavarage は cbBTC と出たばかりの pump のトークンに同じ 75% を出している。sellable の LTV は、CLAUDIA で 24%(lend/README の 12-06 の数字)。

### 次の一手
- 本人: Eternal の題を決め直す。

### Eternal の題の決め方(推奨)
- sprint の開始は 03-21 まで。急いで決めない。
- 2 月末の時点で、**外の利用者が 1 人目でも付いた製品**を題にする。候補は ExitGrade(01-05 の発表)・Duolith(Marinade に送る)・sellable。審査は Viability と実際の利用を見る。C6 に選ばれたのも、払う人がいた所だった。
- sellable を題にするなら、Lavarage に「トークンごとの条件」を渡す形がいちばん具体的。ただ、これは守りの側で、外に送る文面は本人の判断。
- 鍵つきの RPC は、sellable を続けるなら引き続き要る。

## Now (2026-12-28)
- `/lend` and `/api/lend` are live on Fly (05:00 UTC), `min_machines_running = 1` (Hiro's OK). The keeper wrote again at 05:19 UTC; CLAUDIA $13,825 on $20K, TROLL $14,615, NEET $14,011, USELESS $0.
- The CoinGecko Analyst key ends 12-31: the board, the keeper and so /lend's limit depend on it. /lend's pool count and price do not (chain only).

## Off CoinGecko, onto the chain (Hiro 12-28: "チェーンから読む形に移して"; the key is NOT renewed, ends 12-31)
Fallback in place (engine/chain-live.ts): with no key or a refused one, board = exit data's list, inputs from the chain. Blockers before 12-31:
- top-10 share: public RPC refuses getTokenLargestAccounts → every token hits the holder stop → lend lends nothing. Needs a keyed RPC in `MAINNET_RPC` on Fly (Hiro: account). 12-28: Hiro's Alchemy key answered 429 "Monthly capacity limit exceeded" even for getMultipleAccounts: not set. Waiting for a new app's or another provider's URL; test it with getTokenLargestAccounts, then `fly secrets set MAINNET_RPC=…`.
- done 12-28: prices/* public in the bucket; the fallback deployed to Fly.
- 18 of exit data's 30 have no pool over $100K: the board gets smaller, by the model's own rule.

| input | now | to |
|---|---|---|
| name, symbol, decimals, mint/freeze authority | chain (engine/chain-token.ts, 12-28; pushed, Fly deploy pending) | done |
| top-10 share | CoinGecko | chain via getTokenLargestAccounts, which the public RPC refuses: needs an RPC with a key in `MAINNET_RPC` (Hiro's call). Without it, after 12-31 every token hits the holder stop |
| 5-minute bars (volatility) | CoinGecko | the recorder's prices (job `prices`, rule `sellable-recorder-prices`, s3 prices/<day>.jsonl, since 12-28 05:40 UTC); 7 days kept by about 01-04. Close only: the trades estimate (volume) goes |
| board's token list | CoinGecko trending pools | exit data's Solana list (chain, public API) |
| pools and their reserves; exit width | CoinGecko pools; Jupiter's router | `depth`: the chain sell computation cut out of exit-hub as a public package (Hiro approved 12-28), once exit-hub's data.fabrknt.com hold lifts. scripts/pools.mjs covers only pump AMM, DLMM, CLMM until then |

## Next
- `borrow_limit` MCP tool in exit-hub, calling `GET https://sellable-perps.fly.dev/api/lend` (the public entry). On hold: exit-hub changes wait for the data.fabrknt.com move (memory project_recompose_hold_1228).
- Exit count on 01-04: devnet borrows from keys not his (getSignaturesForAddress on 2pDLPA…), /api/lend lookups (no counter yet: add one with the deploy).

## Found, for the program
- Prices are micro-dollars per whole token: under $0.001 the step is coarser than 0.1% (BONK posts as $0.000001). A price unit per atom would fix it (needs a program change and a migration).
- P* takes a DLMM pair's active bin price even when its y side is empty: one stale pair registered stops all lending. /lend avoids it by choice of pools; the program could skip empty bins for P*.
