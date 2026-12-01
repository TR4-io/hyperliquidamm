# Binary outcome market maker in Rust

This paper prototype quotes the YES side of one recurring daily BTC price binary on Hyperliquid mainnet. `capture` only subscribes to public data. `replay` simulates the account from files. The executable policies are an inventory-sensitive market maker, a passive touch benchmark and sitting in cash. The historical forecast diagnostic is a separate experiment.

## Pricing and sizing

Let `b,a` be the best YES bid and ask and `B,A` their displayed sizes. The reference probability is the average of the midpoint and the size-weighted price `(aB+bA)/(B+A)`. Displayed size can change before a quote arrives. Its predictive value remains unverified.

For net YES exposure `n = YES − NO`, the certainty equivalent for the binary payout is `C(n) = −log[(1−p) + p exp(−γn)]/γ` in quote-token units. For a clip of `q` shares the bid reservation price is `[C(n+q)−C(n)]/q` and the ask reservation price is `[C(n)−C(n−q)]/q`. The implementation applies a 0.005 quote-token buffer per share, a fee allowance and outward price rounding. It joins the displayed touch or quotes farther from it. The default clip is 50 shares, the net exposure cap is 100 shares and γ is 0.001 per quote token. A 10-unit minimum notional, whole shares and a 0.001 grid are explicit modeling assumptions. Size and funding are checked after rounding.

The simulator starts with 10,000 units of the payout collateral. The active policies initially convert 100 units into 100 YES and 100 NO tokens, preserving collateral at parity under the assumed split and merge terms. Orders reserve existing cash and claims. The simulator checks the worse terminal wealth across both resolutions and possible fills. A separate 10% peak-to-trough executable-equity halt pulls quotes, models cancellation delay and attempts to liquidate at observed depth. A headline result can be unavailable if the replay cannot establish the exit, drawdown or fill history. Read the conditional diagnostics alongside any finite P&L.

[Venue mechanics](https://hyperliquid.gitbook.io/hyperliquid-docs/hyperliquid-improvement-proposals-hips/hip-4-outcome-markets) · [Fees](https://hyperliquid.gitbook.io/hyperliquid-docs/trading/fees)

## Reproduce

From `research/outcomes/rust`, run the following commands in Bash. Set `tape` to a new directory. Capturing requires access to the official public HTTPS and WebSocket endpoints. Choose a duration in seconds with the second positional argument.

```bash
cargo test --release
cargo build --release --bins
tape="$(mktemp -d)/btc-binary"
./target/release/capture btc-daily 600 "$tape"
cp Cargo.lock "$tape/Cargo.lock"
(cd "$tape" && sha256sum *.json *.jsonl Cargo.lock > SHA256SUMS)
./target/release/audit_capture "$tape"
python3 ../study.py "$tape" ./target/release/replay "$tape/results"
```

For the original experiment, unpack the preserved [development tape](data/btc-daily-54188-20261201.zip) into a directory, copy its `Cargo.lock` into the crate, run `cargo build --release --locked --bins`, then run the audit and study commands against that directory. The repository packet retains the exchange fields and receive times used by the simulator and omits trade participant identifiers. A byte-for-byte comparison of all five evaluation JSON files verified that this produces the same replay as the raw capture. The same capture is used for all strategies and stresses. [Original ten-minute tape](https://github.com/TR4-io/hyperliquidamm/actions/runs/46726098084)

## Interpretation

A fill requires a sufficiently large opposing trade strictly through a live quote. The delay, queue proxy and position fee treatment are scenarios. True queue position, acceptance, hidden cancellations and the fills an actual account would receive are unobserved. The venue charges closing and settlement fees according to position mechanics. The replay uses explicit fee stresses and assumes zero complete-set conversion costs. The result of a short intraday close differs from the economics of holding through settlement.

The predeclared report includes individual and combined delay, fee and minimum trade-size stresses. For evaluation across contracts, retain periods with zero fills, split by complete expiry date and carry funded account state across the evaluation period. The supplied replay handles one contract per invocation. Summing independent single-contract runs does not verify continuous-account risk. [Study protocol](PROTOCOL.md)
