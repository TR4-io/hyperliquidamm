use super::{quotes, reservation, shocked_probability, Account, Book, Config, Mode, Order};

#[test]
fn shocks_act_on_odds_and_respect_complementary_claims() {
    for p in [0.01, 0.1, 0.3, 0.5, 0.85, 0.99] {
        for factor in [1.1_f64, 2.0] {
            let low = shocked_probability(p, -factor.ln());
            let high = shocked_probability(p, factor.ln());
            let odds = |x: f64| x / (1.0 - x);
            assert!((odds(low) / odds(p) - 1.0 / factor).abs() < 1e-12);
            assert!((odds(high) / odds(p) - factor).abs() < 1e-12);
            let mirrored = shocked_probability(1.0 - p, factor.ln());
            assert!((low + mirrored - 1.0).abs() < 1e-12);
        }
    }
}

#[test]
fn sports_policy_widens_each_side_and_zero_shock_reproduces_regular_policy() {
    let account = Account { cash: 9900.0, yes: 100.0, no: 100.0 };
    let book = Book { bid: 0.499, ask: 0.501, bid_size: 800.0, ask_size: 800.0 };
    let config = Config { tick: 0.0001, gamma: 0.0, buffer: 0.0, maker_fee: 0.0, ..Config::default() };
    let standard = quotes(Mode::RiskAdjusted, book, account, &config);
    let zero = quotes(Mode::Sports, book, account, &Config { sports_shock: 0.0, ..config });
    assert_eq!(standard.bid.unwrap().price, zero.bid.unwrap().price);
    assert_eq!(standard.ask.unwrap().price, zero.ask.unwrap().price);
    let normal = quotes(Mode::Sports, book, account, &config);
    let stress = quotes(Mode::Sports, book, account, &Config { sports_shock: 2.0_f64.ln(), ..config });
    // For equal depth at 50%, odds 1/1.1 and 1.1 imply 1/2.1 and 1.1/2.1.
    assert!((normal.bid.unwrap().price - 0.4761).abs() < 1e-12);
    assert!((normal.ask.unwrap().price - 0.5239).abs() < 1e-12);
    assert!((stress.bid.unwrap().price - 0.3333).abs() < 1e-12);
    assert!((stress.ask.unwrap().price - 0.6667).abs() < 1e-12);
    for shock in [f64::NAN, f64::INFINITY, -0.17] {
        let q = quotes(Mode::Sports, book, account, &Config { sports_shock: shock, ..config });
        assert!(q.bid.is_none() && q.ask.is_none());
    }
}

#[test]
fn endpoint_reserve_also_covers_the_sports_half_payout() {
    let initial = Account { cash: 85.0, yes: 28.0, no: 11.0 };
    let buy = Order { price: 0.36, size: 10.0 };
    let sell = Order { price: 0.46, size: 8.0 };
    let maker = 0.003;
    let settlement_fee = 0.013;
    let bound = initial.worst_terminal_after_orders(&[buy], &[sell], maker, settlement_fee).unwrap();
    for b in [0.0, 0.5, 1.0] {
        for s in [0.0, 0.5, 1.0] {
            let paid = b * buy.price * buy.size;
            let received = s * sell.price * sell.size;
            let cash = initial.cash - paid + received - maker * (paid + received);
            let yes = initial.yes + b * buy.size - s * sell.size;
            let settle = |yes_fraction: f64| {
                cash + (1.0 - settlement_fee) * (yes_fraction * yes + (1.0 - yes_fraction) * initial.no)
            };
            let half = settle(0.5);
            assert!((half - (settle(0.0) + settle(1.0)) / 2.0).abs() < 1e-12);
            assert!(bound <= half + 1e-12);
        }
    }
}

#[test]
fn shock_tilt_equals_virtual_inventory_at_fixed_clip() {
    for p in [0.07_f64, 0.3, 0.5, 0.73, 0.97] {
        for n in [-100.0, -4.0, 0.0, 90.0] {
            for d in [-50.0, -1.0, 1.0, 50.0] {
                for gamma in [0.0005, 0.001, 0.02] {
                    for j in [1.1_f64.ln(), 2.0_f64.ln()] {
                        let shift = if d > 0.0 { -j } else { j };
                        let shocked = reservation(shocked_probability(p, shift), n, d, gamma);
                        let inventory_equivalent = reservation(p, n - shift / gamma, d, gamma);
                        assert!((shocked - inventory_equivalent).abs() < 2e-12);
                    }
                }
            }
        }
    }
}

/// A strict sell trade-through earns or loses different amounts depending on the next
/// executable book. These predetermined paths falsify unconditional sports-policy dominance.
#[test]
fn same_initial_quotes_do_not_determine_which_policy_profits() {
    let cfg = Config { tick: 0.00001, maker_fee: 0.0008, taker_fee: 0.0014, ..Config::default() };
    let book = Book { bid: 0.499, ask: 0.501, bid_size: 500.0, ask_size: 500.0 };
    let portfolio = Account { cash: 9900.0, yes: 100.0, no: 100.0 };
    let plain = quotes(Mode::RiskAdjusted, book, portfolio, &cfg).bid.unwrap();
    let sports = quotes(Mode::Sports, book, portfolio, &cfg).bid.unwrap();
    assert_eq!((plain.size, sports.size), (50.0, 50.0));
    let incremental_cash = |q: Order, print: f64, next_bid: f64| {
        // Both quotes already active. The sell print and subsequent displayed bid
        // each have at least 50 shares. Cash P&L compares with the unfilled portfolio.
        if print < q.price {
            q.size * (next_bid * (1.0 - cfg.taker_fee) - q.price * (1.0 + cfg.maker_fee))
        } else { 0.0 }
    };
    for (print, next_bid, expected_plain, expected_sports) in [
        (0.476, 0.499, 0.478036, 0.0),
        (0.476, 0.45, -1.968534, 0.0),
        (0.29, 0.30, -9.458034, -8.2685832),
    ] {
        assert!((incremental_cash(plain, print, next_bid) - expected_plain).abs() < 1e-9);
        assert!((incremental_cash(sports, print, next_bid) - expected_sports).abs() < 1e-9);
    }
}

#[test]
fn equal_means_with_different_refund_masses_can_change_incremental_reservations() {
    let gamma = 0.001_f64;
    let n = 100.0;
    let delta = -50.0;
    let p = 1.1 / 2.1;
    let price = |h: f64| {
        let m = |k: f64| 1.0 - p - h / 2.0 + h * (-gamma * k / 2.0).exp()
            + (p - h / 2.0) * (-gamma * k).exp();
        -(m(n + delta) / m(n)).ln() / (gamma * delta)
    };
    let max_refund = 2.0 * (1.0 - p);
    assert!((price(0.0) - reservation(p, n, delta, gamma)).abs() < 1e-12);
    assert!((price(0.0) - 0.5050771060).abs() < 1e-9);
    assert!((price(max_refund) - 0.5229739831).abs() < 1e-9);
}

#[test]
fn nba_discovery_snapshot_notional_admission_is_distinct_from_a_fill() {
    // Primary touch, 2026-12-01 19:41:59 UTC official market screen, run 46729223305.
    let levels = [
        (0.61434,0.61807), (0.59157,0.59158), (0.59871,0.60148), (0.26538,0.26558),
        (0.66981,0.67278), (0.69469,0.69675), (0.63447,0.63669), (0.56006,0.56131),
        (0.35309,0.35310), (0.70239,0.70240), (0.81672,0.82212), (0.23440,0.24139),
        (0.51318,0.51322), (0.26744,0.28499), (0.81488,0.81552), (0.71718,0.72197),
    ];
    let a = Account { cash: 9900.0, yes: 100.0, no: 100.0 };
    // Published summary reports only the smaller top depth. Check both limits of the
    // possible queue imbalance. Neither is a claim about actual arrival or execution.
    for (bid_size, ask_size) in [(1.0, 1e16), (1e16, 1.0)] {
        for (mode, shock, expected) in [(Mode::RiskAdjusted, 0.0, 32),
                                          (Mode::Sports, 1.1_f64.ln(), 32),
                                          (Mode::Sports, 2_f64.ln(), 29)] {
            let cfg = Config { sports_shock: shock, tick: 0.00001, maker_fee: 0.0008, taker_fee: 0.0014, ..Config::default() };
            let count: usize = levels.iter().map(|&(bid,ask)| {
                let q = quotes(mode, Book {bid, ask, bid_size, ask_size}, a, &cfg);
                q.bid.is_some() as usize + q.ask.is_some() as usize
            }).sum();
            assert_eq!(count, expected);
        }
    }
}
