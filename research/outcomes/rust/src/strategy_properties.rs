use super::{reservation, Account, Order};

/// Roll forward holdings at actual fill prices, then settle one of two mutually exclusive claims.
/// Base-three digits give each resting order an independent zero, half or full fill.
fn settle_path(
    account: Account,
    orders: &[(bool, Order); 4],
    maker_fee: f64,
    settlement_fee: f64,
    yes_wins: bool,
    mut path: u32,
) -> f64 {
    let mut holdings = account;
    for &(is_bid, order) in orders {
        let filled = order.size * f64::from(path % 3) / 2.0;
        path /= 3;
        let notional = filled * order.price;
        if is_bid {
            holdings.yes += filled;
            holdings.cash -= notional;
        } else {
            holdings.yes -= filled;
            holdings.cash += notional;
        }
        holdings.cash -= maker_fee * notional;
    }
    assert!(holdings.cash >= 0.0 && holdings.yes >= 0.0);
    let paying_shares = if yes_wins { holdings.yes } else { holdings.no };
    holdings.cash + paying_shares - paying_shares * settlement_fee
}

#[test]
fn every_small_portfolio_matches_its_worst_reachable_after_fee_wealth() {
    let mut yes_worst = 0;
    let mut no_worst = 0;
    let mut evaluations = 0;
    // Vary inventory sign, fill prices, closing-fee stress and settlement haircut.
    // Each set of four even-sized orders is independently funded including all fees.
    for i in 0..48 {
        let a = Account {
            cash: 32.0 + f64::from(i % 7),
            yes: 8.0 + f64::from(i % 11),
            no: 2.0 + f64::from((i * 7) % 25),
        };
        let low = [0.04, 0.21, 0.56, 0.92][i as usize % 4];
        let orders = [
            (true, Order { price: low, size: 4.0 }),
            (true, Order { price: low - 0.02, size: 2.0 }),
            (false, Order { price: low + 0.01, size: 4.0 }),
            (false, Order { price: low + 0.035, size: 2.0 }),
        ];
        for maker in [0.0, 0.0045, 0.15] {
            for settlement in [0.0, 0.003, 0.23] {
                let bids = [orders[0].1, orders[1].1];
                let asks = [orders[2].1, orders[3].1];
                let bound = a.worst_terminal_after_orders(&bids, &asks, maker, settlement).unwrap();
                let mut minima = [f64::INFINITY; 2];
                for (side, minimum) in minima.iter_mut().enumerate() {
                    for path in 0..3_u32.pow(4) {
                        let wealth = settle_path(a, &orders, maker, settlement, side == 1, path);
                        *minimum = minimum.min(wealth);
                        assert!(bound <= wealth + 1e-10);
                        evaluations += 1;
                    }
                }
                // At fixed limit prices and proportional fees the wealth is affine in fills
                // conditional on resolution. An endpoint subset therefore attains the bound.
                assert!((bound - minima[0].min(minima[1])).abs() < 1e-10);
                if minima[0] < minima[1] { no_worst += 1; }
                if minima[1] < minima[0] { yes_worst += 1; }
            }
        }
    }
    assert_eq!(evaluations, 69_984);
    assert!(yes_worst > 0 && no_worst > 0);
}

/// Direct expected disutility over payout states. Bisection finds the cash price that
/// makes the account indifferent to a signed clip. This oracle uses no tilted odds,
/// log-sum-exp identities or differences of analytic certainty equivalents.
fn utility_indifference(p: f64, net: f64, delta: f64, gamma: f64) -> f64 {
    let loss = |cash: f64, shares: f64| {
        (1.0 - p) * (-gamma * cash).exp() + p * (-gamma * (cash + shares)).exp()
    };
    let before = loss(0.0, net);
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..60 {
        let price = 0.5 * (low + high);
        let after = loss(-delta * price, net + delta);
        if (delta > 0.0 && after > before) || (delta < 0.0 && after < before) {
            high = price;
        } else {
            low = price;
        }
    }
    0.5 * (low + high)
}

#[test]
fn signed_clip_reservations_match_numeric_utility_indifference() {
    let mut evaluations = 0;
    for p in [0.001, 0.01, 0.2, 0.5, 0.8, 0.99, 0.999] {
        for gamma in [0.002, 0.01, 0.1, 0.6] {
            for net in [-40.0, -12.0, 0.0, 8.0, 40.0] {
                for size in [1.0, 5.0, 20.0] {
                    let bid = reservation(p, net, size, gamma);
                    let ask = reservation(p, net, -size, gamma);
                    assert!(bid >= -1e-12 && ask <= 1.0 + 1e-12 && bid <= ask + 1e-12);
                    for (delta, actual) in [(size, bid), (-size, ask)] {
                        let expected = utility_indifference(p, net, delta, gamma);
                        assert!((actual - expected).abs() < 3e-10,
                                "p={p} gamma={gamma} net={net} delta={delta}: {actual} vs {expected}");
                        evaluations += 1;
                    }
                }
            }
        }
    }
    assert_eq!(evaluations, 840);
}
