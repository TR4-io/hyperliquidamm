# BTC daily outcomes, May 20–26, 2026

This retrospective reference forecast scored **0.077561** on seven consecutive official settlements. A constant 50% forecast scored **0.25**. The study selected all daily BTC binaries in the fixed mainnet outcome-ID interval 64 through 95 inclusive. The other 25 IDs belonged to different contracts. ID 95 was already a published venue example, and the full observation period predates this research.

The ID frame and one-hour horizon were fixed in the December 1, 2026 collection workflow, commit `0df8eb3a6386112444aa188fbc19e081bddb4ad0`. The BTC proxy rules were fixed that day in `b60b9981ad17e50f9a893643463a93793f2f4467`, after the outcome-candle API failed and before running the BTC forecast. [Discovery workflow](https://github.com/TR4-io/hyperliquidamm/actions/runs/46725916449) · [Reference workflow](https://github.com/TR4-io/hyperliquidamm/actions/runs/46726699119)

### Settlement forecast

Every contract expired at 06:00 UTC. The hypothetical decision was at 05:00 UTC on the expiry date. Each forecast used 49 contiguous, nonempty, completed BTC perpetual hourly trade candles ending at 04:59:59.999 UTC. Let `S` be the latest close, `K` the announced strike, and `σ` the sample standard deviation of the 48 hourly log returns. The fixed one-hour forecast was `Φ((ln(S/K) − σ²/2)/σ)`, where Φ is the standard normal cumulative distribution. The realized YES payoff came directly from `settledOutcome`. Trade closes proxy the venue’s settlement mark and can differ from it.

| Outcome ID | Expiry date in UTC | Strike | BTC close | Hourly σ | YES forecast | YES payoff |
|---:|---|---:|---:|---:|---:|---:|
| 65 | 2026-05-20 | 76886 | 76749 | 0.0034111 | 0.299950814 | 1 |
| 70 | 2026-05-21 | 77169 | 78010 | 0.0025935 | 0.999985297 | 1 |
| 75 | 2026-05-22 | 77793 | 77620 | 0.0029804 | 0.227083374 | 0 |
| 80 | 2026-05-23 | 77451 | 75494 | 0.0030128 | 9.801667e-18 | 0 |
| 85 | 2026-05-24 | 74560 | 76737 | 0.0039901 | 1.00000000 | 1 |
| 90 | 2026-05-25 | 76772 | 77346 | 0.0041331 | 0.964085347 | 1 |
| 95 | 2026-05-26 | 77363 | 76716 | 0.0028509 | 0.00160315393 | 0 |

The Brier score is the mean squared difference between the forecast and YES payoff. Four outcomes paid YES and three paid NO. A 0/1 forecast based only on whether the BTC close met or exceeded the strike scored 0.142857. Five of seven model forecasts were outside 5%–95%. ID 65 accounted for 90.26% of the model’s total squared error. These seven contracts span a single week and share overlapping BTC volatility histories. The machine-readable companion retains full precision.

### Market-price coverage and execution

For each of the same seven contracts, the collector requested the YES token’s one-minute trade candles during the final 15 minutes preceding the 05:00 UTC cutoff. All seven requests ended in HTTP 500 after retries. The direct outcome-price score is unavailable. Without a contemporaneous executable quote, trade-through evidence, and fee accounting, this study cannot estimate a maker’s spread capture or net P&L.

The initial ZIP holds official settle responses and request checksums. The second ZIP holds the seven BTC candle responses with their request payloads and SHA-256 digests. GitHub’s retention on both artifacts is 30 days, currently through December 31, 2026. The companion JSON records each ZIP digest, run commit and scored row. [Original settlement artifact](https://github.com/TR4-io/hyperliquidamm/actions/runs/46725916449/artifacts/15529852161) · [BTC reference artifact](https://github.com/TR4-io/hyperliquidamm/actions/runs/46726699119/artifacts/15530646445)
