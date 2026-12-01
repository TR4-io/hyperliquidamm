# Pregame sports outcome quote design

This policy supplies prices on one primary HIP-4 outcome book. It uses the displayed book to estimate the expected payout of one share. A validated sportsContestWinner contract can pay its two sides 1 and 0, 0 and 1, or 0.5 each. All values below use units of the contract's payout collateral. The model has no independent estimate of either team's strength.

## Fair value and risk

For best prices b and a and displayed sizes B and A, set midpoint m = (b+a)/2 and microprice μ = b + (a−b)B/(A+B). Use p = (m+μ)/2. The sports policy shifts log(p/(1−p)) down by J for a bid and up by J for an ask, then applies the inverse logit. This puts the adverse price on each side of the quote. The predeclared normal J is log(1.10). The stress J is log(2). These factors are research assumptions.

Let n be YES shares minus NO shares, d the signed fill quantity and g the absolute risk aversion in inverse collateral units. For each side's shifted p, the endpoint-payout certainty equivalent is

    C(n) = −log((1−p) + p exp(−gn))/g
    reservation = (C(n+d) − C(n))/d

The normal configuration uses g = 0.001, 50 shares per clip and at most 100 unmatched shares. Subtract the 0.005 per-share adverse-selection buffer before dividing the bid by 1.0008. Add the buffer before dividing the ask by 0.9992. Clip both quotes to the passive side of the touch, round outward to the sports replay's 0.00001 grid, apply cash/share reserves and require at least 10 units of notional. These cash fee and minimum-notional rules are scenarios. Fee-paying route, venue precision and token valuation must be verified separately.

The log-odds shock enters the same expression as −gn. Holding clip size fixed, pricing the bid acts like adding J/g to current net inventory. Pricing the ask acts like subtracting J/g. These virtual shifts are 95.31 shares for the normal policy and 693.15 for the stress. The actual wallet stays within its funded limits. This magnitude explains why the policy can sit well behind the touch.

With b = 0.499, a = 0.501, equal displayed depth and n = 0, p = 0.5. The normal shock gives side means 0.476190 and 0.523810. With the frozen settings above, the plain bid is 0.48835 and the sports bid is 0.46458. Both clips pass the 10-unit scenario floor. Reproduce the calculations from the Rust crate with:

    cargo test --bin replay sports_strategy_tests

## What the uncertainty allowance covers

A jump in log odds larger than J can pass either quote. Mutable lineup information, suspension, event-start schedule changes, postponement and settlement disputes need explicit event-state controls. Quoting requires validated contract identity, pregame timing, fresh dated data and an enforced cancellation cutoff with a latency allowance. An ordinary pregame timestamp cannot establish which team has an informational advantage.

For payout X in [0,1] at fixed mean p, convexity of exponential disutility makes the 0/1 endpoints pessimistic for each inventory's absolute certainty equivalent. The difference of two pessimistic certainty equivalents need not be pessimistic for the incremental price of a risk-reducing trade. Let h be the probability of half payout. The three masses at 0, 0.5 and 1 become 1−p−h/2, h and p−h/2. The moment M(n,h) = E[exp(−gnX)] is affine in h. Consequently the ratio M(n+d,h)/M(n,h) has its extrema at h = 0 or h = 2 min(p,1−p). For p = 0.523810, n = 100, d = −50 and g = 0.001, the marginal reservation is 0.505077 at zero refund mass and 0.522974 at maximum refund mass. Report the CARA quotes as endpoint scenarios. Separately, the hard terminal wallet reserve remains valid for half payout because a fixed subset of fills produces wealth affine in the realized payout fraction under the stated proportional fee stress.

## Falsification before judging returns

Use the same balanced book, 50-share active bids and strict, size-qualified sell trade-through proxy as above. Liquidate any acquired shares at the next displayed bid with a 0.14% taker cost. Compare incremental cash with the same initially funded, unfilled portfolio.

| Sell print | Next bid | Plain P&L | Sports P&L |
| ---: | ---: | ---: | ---: |
| 0.476 | 0.499 | +0.478036 | 0 |
| 0.476 | 0.450 | −1.968534 | 0 |
| 0.290 | 0.300 | −9.458034 | −8.2685832 |

The synthetic paths use identical predecision information and frozen parameters. They show the opportunity cost of a wider price on a rebound, the benefit of skipping an adversely selected fill and the loss that remains after a jump through both bids. They falsify any unconditional profitability or dominance claim. In real captures report common eligible decisions, admitted quotes, trade-throughs, conditional markouts, fees, inventory and complete event-level P&L against cash, touch and plain CARA. Equal zero returns during inactivity provide no evidence of improved pricing. Games, shared teams and calendar dates can induce correlated outcomes, so uncertainty estimates should cluster by event and check calendar-day dependence.

## Discovery snapshot

The December 1 official read-only screen checked 16 of 24 eligible pregame NBA markets at 19:41:59 UTC. Apply the quote admission arithmetic independently to each displayed primary book with 100 split pairs, 9,900 cash and zero net inventory. The screen printed only the smaller of the two top sizes. Checking both possible limiting imbalance values yields the same admissions at either end. Plain CARA and normal sports admit 32 of 32 sides. The log(2) stress admits 29 of 32. Its Chicago–New York, New Orleans–Los Angeles and Milwaukee–New York bids fall below 10 units of notional. These per-contract initial calculations use separate accounts and establish quote admissibility only. [Official data screen and artifact](https://github.com/TR4-io/hyperliquidamm/actions/runs/46729223305)

For the selected Cleveland–Indiana primary book at 0.59157 by 0.59158, the plain policy quotes a 0.58005 bid and a 0.60308–0.60309 ask across feasible imbalance extremes. The sports policy quotes a 0.55676–0.55677 bid and a 0.62579 ask. The stress quotes 0.40862 by 0.75372. All pass the initial notional check. Actual quote lifetimes, execution, game status and future prices require separate observations. [Official data screen and artifact](https://github.com/TR4-io/hyperliquidamm/actions/runs/46729223305)
