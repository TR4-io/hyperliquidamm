//! Fully collateralized paper quotes for one exhaustive binary outcome.
//! Prices, cash and certainty equivalents use units of the settlement collateral.
//! Fees and the trading grid here are explicit research scenarios.
#[derive(Clone, Copy, Debug)]
pub struct Book {
    pub bid: f64,
    pub ask: f64,
    pub bid_size: f64,
    pub ask_size: f64,
}

impl Book {
    pub fn valid(self) -> bool {
        self.bid > 0.0 && self.bid < self.ask && self.ask < 1.0
            && self.bid_size.is_finite() && self.bid_size > 0.0
            && self.ask_size.is_finite() && self.ask_size > 0.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Account {
    pub cash: f64,
    pub yes: f64,
    pub no: f64,
}

impl Account {
    fn valid(self) -> bool {
        [self.cash, self.yes, self.no].iter().all(|v| v.is_finite() && *v >= 0.0)
    }

    pub fn split(&mut self, size: f64) -> Result<(), &'static str> {
        if !self.valid() || !size.is_finite() || size < 0.0 || size > self.cash {
            return Err("insufficient collateral or invalid split size");
        }
        let next = Self { cash: self.cash - size, yes: self.yes + size, no: self.no + size };
        if !next.valid() { return Err("split exceeds account capacity"); }
        *self = next;
        Ok(())
    }

    /// Lower terminal wealth over both resolutions and every fill subset at stated limits.
    /// Haircut each winning share by the configured settlement-fee stress, even on complete pairs.
    /// Include pending cancels in the order slices. Independent cash and claim reserves
    /// prevent a possible ask fill from financing an already live bid.
    pub fn worst_terminal_after_orders(&self, bids: &[Order], asks: &[Order], maker_fee: f64, settlement_fee: f64) -> Option<f64> {
        if !self.valid() || !(0.0..1.0).contains(&maker_fee) || !(0.0..1.0).contains(&settlement_fee) { return None; }
        let payout = 1.0 - settlement_fee;
        let (mut lose_yes, mut win_yes) = (self.cash + payout*self.no, self.cash + payout*self.yes);
        let (mut cash_reserved, mut shares_reserved) = (0.0, 0.0);
        for (buy, orders) in [(true,bids), (false,asks)] {
            for order in orders {
                if order.price <= 0.0 || order.price >= 1.0 || !order.price.is_finite()
                    || !order.size.is_finite() || order.size <= 0.0 { return None; }
                let (cash_delta, claim_delta) = if buy {
                    let cost = order.size * order.price * (1.0 + maker_fee);
                    cash_reserved += cost;
                    (-cost, order.size)
                } else {
                    shares_reserved += order.size;
                    (order.size * order.price * (1.0 - maker_fee), -order.size)
                };
                lose_yes += cash_delta.min(0.0);
                win_yes += (cash_delta + payout*claim_delta).min(0.0);
            }
        }
        if cash_reserved > self.cash || shares_reserved > self.yes || !lose_yes.is_finite() || !win_yes.is_finite() {
            return None;
        }
        Some(lose_yes.min(win_yes))
    }

    /// Complete sets merge at par in this scenario. Only the unmatched residual consumes depth.
    /// None means the observed touch cannot establish an executable mark.
    pub fn executable_equity(&self, book: Book, taker_fee: f64) -> Option<f64> {
        if !self.valid() || !book.valid() || !(0.0..1.0).contains(&taker_fee) { return None; }
        let pairs = self.yes.min(self.no);
        let yes = self.yes - pairs;
        let no = self.no - pairs;
        if yes > book.bid_size || no > book.ask_size { return None; }
        let proceeds = yes * book.bid + no * (1.0 - book.ask);
        let equity = self.cash + pairs + proceeds * (1.0 - taker_fee);
        equity.is_finite().then_some(equity)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Order { pub price: f64, pub size: f64 }

#[derive(Clone, Copy, Debug, Default)]
pub struct Quotes { pub bid: Option<Order>, pub ask: Option<Order> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { RiskAdjusted, Sports, Touch, Cash }

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub tick: f64,
    pub lot: f64,
    pub clip: f64,
    pub min_notional: f64,
    pub inventory_limit: f64,
    pub gamma: f64,
    /// Predeclared absolute log-odds shock for Mode::Sports only.
    pub sports_shock: f64,
    pub buffer: f64,
    pub maker_fee: f64,
    pub taker_fee: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self { tick: 0.001, lot: 1.0, clip: 50.0, min_notional: 10.0, inventory_limit: 100.0,
               gamma: 0.001, sports_shock: 1.10_f64.ln(), buffer: 0.005, maker_fee: 0.001, taker_fee: 0.003 }
    }
}

impl Config {
    pub fn valid(&self) -> bool {
        self.tick > 0.0 && self.tick < 0.5 && self.lot.is_finite() && self.lot > 0.0
            && self.clip.is_finite() && self.clip >= self.lot
            && self.min_notional.is_finite() && self.min_notional >= 0.0
            && self.inventory_limit.is_finite() && self.inventory_limit >= self.lot
            && self.gamma.is_finite() && self.gamma >= 0.0
            && self.buffer.is_finite() && self.buffer >= 0.0
            && (0.0..1.0).contains(&self.maker_fee) && (0.0..1.0).contains(&self.taker_fee)
    }
}

/// Marginal YES certainty-equivalent per share for a signed change in net YES.
/// Terminal payouts are 1 or 0. CARA risk tilts the Bernoulli log odds by -gamma*net.
fn reservation(p: f64, net: f64, delta: f64, gamma: f64) -> f64 {
    if gamma == 0.0 { return p; }
    let odds = (p / (1.0 - p)).ln() - gamma * net;
    let probability = if odds >= 0.0 { 1.0 / (1.0 + (-odds).exp()) }
                      else { let x = odds.exp(); x / (1.0 + x) };
    let step = gamma * delta;
    if step.abs() < 1e-12 { return probability; }
    // log(1-p+p*exp(-step)), retaining precision when step is small.
    if step.abs() < 0.5 {
        return -(probability * (-step).exp_m1()).ln_1p() / step;
    }
    // Use log odds directly in the tails. log1p(exp(x)) with no overflow.
    fn softplus(x: f64) -> f64 { x.max(0.0) + (-x.abs()).exp().ln_1p() }
    if odds.min(odds-step) > 40.0 { return 1.0; }
    if odds.max(odds-step) < -40.0 { return 0.0; }
    (softplus(odds) - softplus(odds-step)) / step
}

/// Move odds p/(1-p) by a factor exp(shift). This is a stress allowance for a
/// pregame price jump, not an estimate of win probability from team information.
fn shocked_probability(p: f64, shift: f64) -> f64 {
    if shift == 0.0 { return p; }
    let log_odds = p.ln() - (-p).ln_1p() + shift;
    if log_odds >= 0.0 {
        1.0 / (1.0 + (-log_odds).exp())
    } else {
        let odds = log_odds.exp();
        odds / (1.0 + odds)
    }
}

/// Consume a decision-time primary book and *available* account balance.
/// The caller reconciles/cancels outstanding orders first and enforces expiry, freshness and halt.
pub fn quotes(mode: Mode, book: Book, account: Account, config: &Config) -> Quotes {
    if mode == Mode::Cash || !book.valid() || !account.valid() || !config.valid() {
        return Quotes::default();
    }
    // Event-state eligibility, kickoff cutoff and delayed cancellation are enforced
    // by the sports replay before calling the quote policy.
    if mode == Mode::Sports && (!config.sports_shock.is_finite() || config.sports_shock < 0.0) {
        return Quotes::default();
    }
    let net = account.yes - account.no;
    let depth = book.bid_size.max(book.ask_size);
    let bid_weight = book.bid_size / depth;
    let ask_weight = book.ask_size / depth;
    let midpoint = (book.bid + book.ask) * 0.5;
    let microprice = book.bid + (book.ask - book.bid) * bid_weight / (bid_weight + ask_weight);
    let p = (midpoint + microprice) * 0.5;

    let make = |buy: bool| -> Option<Order> {
        let room = if buy { config.inventory_limit - net } else { config.inventory_limit + net };
        let mut size = (config.clip.min(room) / config.lot).floor() * config.lot;
        if !buy { size = size.min((account.yes / config.lot).floor() * config.lot); }
        if size < config.lot { return None; }
        if !(config.gamma * size).is_finite() || !(config.gamma * net).is_finite() { return None; }
        let fair = if mode == Mode::Sports {
            let shift = if buy { -config.sports_shock } else { config.sports_shock };
            shocked_probability(p, shift)
        } else { p };
        let raw = match (mode, buy) {
            (Mode::RiskAdjusted | Mode::Sports,true) => ((reservation(fair,net,size,config.gamma) - config.buffer)
                                          / (1.0 + config.maker_fee)).min(book.bid),
            (Mode::RiskAdjusted | Mode::Sports,false) => ((reservation(fair,net,-size,config.gamma) + config.buffer)
                                          / (1.0 - config.maker_fee)).max(book.ask),
            (_,true) => book.bid,
            (_,false) => book.ask,
        };
        let ticks = raw / config.tick;
        // Normalize representation noise at a grid point before outward rounding.
        let nearest = ticks.round();
        let ticks = if (ticks-nearest).abs() <= 4.0 * f64::EPSILON * ticks.abs() { nearest }
                    else if buy { ticks.floor() } else { ticks.ceil() };
        let price = ticks * config.tick;
        if !price.is_finite() || price <= 0.0 || price >= 1.0
            || (buy && price >= book.ask) || (!buy && price <= book.bid) { return None; }
        if buy {
            let affordable = (account.cash / (price * (1.0 + config.maker_fee)) / config.lot).floor();
            size = size.min(affordable * config.lot);
        }
        (size >= config.lot && size.is_finite() && price * size >= config.min_notional)
            .then_some(Order { price, size })
    };
    Quotes { bid: make(true), ask: make(false) }
}

#[cfg(test)]
mod strategy_tests {
    use super::*;
    fn book() -> Book { Book { bid: 0.49, ask: 0.51, bid_size: 1000.0, ask_size:1000.0 } }
    fn funded() -> Account { let mut a=Account{cash:10000.0,yes:0.0,no:0.0}; a.split(100.0).unwrap(); a }

    #[test]
    fn splitting_conserves_equity_and_bad_claims_do_not_mutate() {
        let mut a=funded();
        assert_eq!(a.executable_equity(book(),0.005),Some(10000.0));
        assert!(a.split(20000.0).is_err());
        assert_eq!(a.cash,9900.0);
        a.no += 10.0;
        assert!((a.executable_equity(book(),0.01).unwrap()-10004.851).abs()<1e-8);
        assert!(a.executable_equity(Book{ask_size:5.0,..book()},0.0).is_none());
    }

    #[test]
    fn finite_clip_reservation_matches_two_state_utility() {
        for p in [0.01_f64,0.5,0.98] {
            for n in [-40.0_f64,0.0,70.0] {
                let ce=|x:f64| -((1.0-p)+p*(-0.1*x).exp()).ln()/0.1;
                for d in [-10.0,10.0] {
                    assert!((reservation(p,n,d,0.1)-(ce(n+d)-ce(n))/d).abs()<1e-10);
                }
            }
        }
        assert_eq!(reservation(0.3,1.0,10.0,0.0),0.3);
    }

    #[test]
    fn no_naked_sell_or_unfunded_bid_and_side_caps_bind() {
        let cfg=Config::default();
        let cash_only=Account{cash:0.1,yes:0.0,no:0.0};
        let q=quotes(Mode::Touch,book(),cash_only,&cfg);
        assert!(q.bid.is_none() && q.ask.is_none());
        let a=Account{yes:200.0,..funded()};
        let q=quotes(Mode::RiskAdjusted,book(),a,&cfg);
        assert!(q.bid.is_none() && q.ask.is_some());
        let tiny=Book{ask:0.9999,bid:0.9998,..book()};
        assert!(quotes(Mode::RiskAdjusted,tiny,funded(),&cfg).ask.is_none());
    }

    #[test]
    fn adversarial_fill_subsets_include_pending_orders_and_unfunded_quotes() {
        let a=Account{cash:11.0,yes:20.0,no:15.0};
        let bid=Order{price:0.6,size:10.0};
        let ask=Order{price:0.8,size:10.0};
        assert_eq!(a.worst_terminal_after_orders(&[bid], &[ask],0.0,0.0),Some(20.0));
        assert_eq!(a.worst_terminal_after_orders(&[bid], &[ask],0.0,0.1),Some(18.5));
        assert_eq!(a.worst_terminal_after_orders(&[bid,bid], &[ask],0.0,0.0),None);
        assert_eq!(a.worst_terminal_after_orders(&[], &[ask,ask,ask],0.0,0.0),None);
    }

    #[test]
    fn notional_gate_applies_after_cash_or_inventory_clips() {
        let cfg=Config::default();
        let a=Account{cash:5.0,yes:1.0,no:0.0};
        let q=quotes(Mode::Touch,book(),a,&cfg);
        assert!(q.bid.is_none() && q.ask.is_none());
        let q=quotes(Mode::Touch,book(),funded(),&cfg);
        assert!(q.bid.unwrap().price*q.bid.unwrap().size >= cfg.min_notional);
        assert!(q.ask.unwrap().price*q.ask.unwrap().size >= cfg.min_notional);
    }

    #[test]
    fn risk_and_fees_widen_both_quotes_outward() {
        let cfg=Config{gamma:0.02,buffer:0.01,..Config::default()};
        let q=quotes(Mode::RiskAdjusted,book(),funded(),&cfg);
        assert!(q.bid.unwrap().price<book().bid && q.ask.unwrap().price>book().ask);
        let bad=Book{bid:f64::NAN,..book()};
        assert!(quotes(Mode::Touch,bad,funded(),&cfg).bid.is_none());
        assert!(quotes(Mode::Cash,book(),funded(),&cfg).ask.is_none());
    }
}

#[cfg(test)]
#[path = "strategy_properties.rs"]
mod scenario_bounds;

#[cfg(test)]
#[path = "sports_strategy_tests.rs"]
mod sports_strategy_tests;
