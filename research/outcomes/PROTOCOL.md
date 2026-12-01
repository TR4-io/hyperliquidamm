# Outcome-market paper research protocol

## Scope

Study one Hyperliquid recurring BTC price binary at a time. Select contracts using official metadata and retain the ID, labels, strike, expiry, quote token, network and exact capture interval. Restrict USDC-denominated P&L to contracts with verified USDC accounting. Results on testnet and mainnet are separate. The simulator has no account keys or exchange-action path.

## Decision and execution

The candidate uses observations already available to the client, displayed bid/ask depth and funded holdings. A depth-weighted top-of-book price is a market-implied reference probability. It is only a hypothesis about fair value. Inventory preferences and the fee reserve must be identified separately. Compare against fixed touch quoting under the identical account, quote opportunities, fill proxy and liquidation model, and against holding cash.

YES and NO share economic liquidity. Represent both in one YES-price coordinate. A strict, size-qualified trade through a resting quote is an execution proxy. Eligibility depends on order arrival and cancellation delays. A stale historical print delivered after order placement cannot retroactively fill it. Snapshots alone do not establish queue position or fills. No unobserved liquidity can close a residual. A pair can only be redeemed if both tokens are available under the simulated operations and fee convention.

Track funded cash, both token quantities, outstanding commitments, conservative executable equity, peak-to-trough drawdown and worst wealth across settlement outcomes. Stop quoting at a 10% drawdown and attempt to flatten at executable depth. Carry an unclosable residual explicitly. Separate marked or settled results from realized round trips.

## Interpreting evidence

Short forward captures are development data. Report duration, independent contracts, usable two-sided book time, distinct trades, opportunities, fills, net P&L, fees, drawdown and terminal holdings. A zero-fill interval remains in the dataset. Repeat on identical input with increased delay and conservative fee assumptions. Fee schedules for opening, closing, merging and settlement differ. Where exact fee rates or conversion to USDC are unknown, mark figures as scenario results.

For a future holdout, freeze the exact source hash, model parameters, execution rules and manifest before use. Partition chronologically by complete contracts and group overlapping instruments by expiry date. Score incremental net P&L versus cash and the passive benchmark. Publish confidence intervals using date-block resampling once there are enough independent dates to support it. Calibration scores from pre-expiry trade prices and official resolutions assess forecasts separately from execution. Cash-like returns from abstaining and exposure to a single winning outcome cannot establish market-making skill.

## Official references

- [HIP-4 mechanics](https://hyperliquid.gitbook.io/hyperliquid-docs/hyperliquid-improvement-proposals-hips/hip-4-outcome-markets)
- [Recurring contracts and settlement](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/contract-specifications)
- [Outcome fees](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/fees)
- [Market metadata](https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/info-endpoint/spot)
