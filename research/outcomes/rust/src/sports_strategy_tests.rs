use super::{quotes, shocked_probability, Account, Book, Config, Mode, Order};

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
