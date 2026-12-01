# Pregame NBA outcome-market research

This Rust simulator quotes a single team token on Hyperliquid’s merged winner book and carries both teams’ claims in a funded paper account. It widens buy and sell reservations for a predeclared change in implied odds and stops before scheduled tipoff. It uses public market data only. All three accounts started separately with 10,000 USDC.

## Result on December 1, 2026

The screen found 24 eligible pregame NBA listings among 314 active outcomes. Of the earliest 16 inspected, 11 had at least 50 shares displayed on both sides of a fresh uncrossed book. Before replay, we selected the tightest, median and widest spread within those 11 and captured the three games simultaneously for 120 seconds. This sample is deliberately stratified.

| Match | Outcome ID | Books | Raw trades | Usable trades within book span | Sports-maker fills | Simulated net P&L |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Cleveland Cavaliers vs Indiana Pacers | 52516 | 10 | 33 | 3 | 0 | 0 USDC |
| Golden State Warriors vs Utah Jazz | 52569 | 10 | 30 | 0 | 0 | 0 USDC |
| Milwaukee Bucks vs New York Knicks | 52585 | 10 | 30 | 0 | 0 | 0 USDC |

Each policy had nine decision times per game. The sports policy, generic inventory policy, passive touch and cash finished flat, with zero drawdown and zero observed fill markouts. The five fee, latency, trade-size and odds-shock settings left the sports result unchanged. The initial WebSocket trade history includes earlier prints. Book spacing around 12.2 seconds exceeded the 10-second freshness limit; in the separate ten-second quote experiment every activated touch window lost coverage before completion. These observations cannot identify an execution probability, conditional adverse-selection cost or trading edge.

The 30-second prediction diagnostic compared forecasts using exchange timestamps and information already received. The plain midpoint had less squared error than the price tilted toward displayed depth in all three games. Equal-game mean absolute errors were 0.575 basis points of full payout for the midpoint, 2.863 for a half-depth blend and 5.941 for full microprice. Only six nonoverlapping forecast pairs were available. The frozen strategy was not changed to fit these results.

[Official screen](https://github.com/TR4-io/hyperliquidamm/actions/runs/46729223305) · [Source tapes](https://github.com/TR4-io/hyperliquidamm/actions/runs/46729706942) · [Account results](https://github.com/TR4-io/hyperliquidamm/actions/runs/46729929100) · [Statistical diagnostics](https://github.com/TR4-io/hyperliquidamm/actions/runs/46730029399)

## Model and limitations

The normal scenario obtains separate bid and ask probabilities by dividing or multiplying the reference odds by 1.10. The stress multiplier is 2. Both are explicit scenarios. For each side, the reservation price uses the change in the certainty equivalent of the account after adding or removing the entire clip. The model also reserves fees and enforces cash, inventory, minimum notional, passive pricing, delayed cancellation and a 10% drawdown halt. It has no roster, injury, score or team-strength inputs. Scheduled tipoff is the cutoff reference. The pregame stop is 15 minutes earlier and flattening requires priced depth.

The official winner template maps the first and second claims to named participants. It can settle 1/0, 0/1 or 0.5/0.5. An implied token price is an expected payout and does not identify win and void probabilities separately. An account with credited settlement would need the official settledOutcome record. Fee inputs are scenarios; hypothesized fills use a strict trade-through, and a true queue cannot be reconstructed from these observations.

[Mathematical design](STATISTICAL_DESIGN.md) · [Market and settlement rules](MARKET_STRUCTURE.md) · [Strategy and falsification tests](strategy-design.md) · [Forecast diagnostic](FORECAST_DIAGNOSTIC.md)

## Run

From the repository root, build the Rust bins and replay the unpacked tapes. The [portable NBA packet](data/nba-pregame-20261201.zip) contains all three games and the dependency lock. Its replay results matched the original source captures byte for byte in all 15 game/scenario combinations.

```bash
tapes=$(mktemp -d)
unzip -q research/outcomes/sports/data/nba-pregame-20261201.zip -d "$tapes"
crate=research/outcomes/rust
cp "$tapes/52516/Cargo.lock" "$crate/Cargo.lock"
cargo test --release --locked --manifest-path "$crate/Cargo.toml"
cargo build --release --locked --bins --manifest-path "$crate/Cargo.toml"
python3 research/outcomes/sports/study.py "$tapes" "$crate/target/release/replay" /tmp/nba-results
python3 research/outcomes/sports/paired.py /tmp/nba-results/summary.json
```
