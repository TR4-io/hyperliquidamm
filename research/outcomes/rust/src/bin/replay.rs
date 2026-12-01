#![recursion_limit="512"]
//! Offline replay of one primary HIP-4 outcome coin. All amounts are payout-collateral units.
#[path = "../sports_replay.rs"]
mod sports_replay;
#[path = "../strategy.rs"]
mod strategy;

use serde_json::{json, Value};
use std::{collections::{HashMap, VecDeque}, env, fs::File, io::{BufRead, BufReader}};
use strategy::{Account, Book, Config, Mode, Order, Quotes};

const WEALTH: f64 = 10_000.0;
const REFRESH_MS: i64 = 5_000;
const MAX_BOOK_AGE: i64 = 10_000;

type Result<T> = std::result::Result<T, String>;

fn number(v: &Value) -> Result<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite())
        .ok_or_else(|| format!("invalid numeric field {v}"))
}

#[derive(Clone)]
struct Depth {
    ts: i64,
    recv: i64,
    bids: Vec<(f64,f64)>,
    asks: Vec<(f64,f64)>,
}

impl Depth {
    fn parse(v: &Value, recv: i64) -> Result<Self> {
        let ts = time(v,"time")?;
        let levels=v["levels"].as_array().filter(|s| s.len()==2).ok_or("expected two book sides")?;
        let side=|idx:usize| -> Result<Vec<(f64,f64)>> {
            let mut out:Vec<(f64,f64)>=Vec::new();
            for l in levels[idx].as_array().ok_or("malformed book side")? {
                let (p,s)=(number(&l["px"])?,number(&l["sz"])?);
                if !(0.0..=1.0).contains(&p) || s<=0.0 || out.last().is_some_and(|(last,_)| if idx==0 {p>=*last} else {p<=*last}) {
                    return Err("invalid or unordered level".into());
                }
                out.push((p,s));
            }
            Ok(out)
        };
        let d=Self{ts,recv,bids:side(0)?,asks:side(1)?};
        if d.bids.first().zip(d.asks.first()).is_some_and(|(b,a)| b.0>=a.0){return Err("crossed book".into())}
        Ok(d)
    }
    fn top(&self)->Option<Book>{
        let &(bid,bid_size)=self.bids.first()?;
        let &(ask,ask_size)=self.asks.first()?;
        Some(Book{bid,ask,bid_size,ask_size})
    }
    fn fresh(&self,now:i64)->bool{self.ts<=now && now-self.ts<=MAX_BOOK_AGE}

    fn liquidate(&self, account:&Account, fee:f64)->(Account,f64){
        let matched=account.yes.min(account.no);
        let mut a=Account{cash:account.cash+matched,yes:account.yes-matched,no:account.no-matched};
        let mut costs=0.0;
        for &(p,sz) in &self.bids{
            let q=a.yes.min(sz);
            costs+=q*p*fee; a.cash+=q*p*(1.0-fee); a.yes-=q;
            if a.yes<=0.0{break}
        }
        for &(p,sz) in &self.asks{
            let q=a.no.min(sz);
            costs+=q*(1.0-p)*fee; a.cash+=q*(1.0-p)*(1.0-fee); a.no-=q;
            if a.no<=0.0{break}
        }
        (a,costs)
    }
}

fn time(v:&Value,key:&str)->Result<i64>{
    v[key].as_i64().filter(|t| *t>=0 && *t<10_000_000_000_000).ok_or_else(||format!("invalid {key}"))
}

#[derive(Clone,Copy)]
struct Trade{ts:i64,buy:bool,px:f64,sz:f64}

enum Event{Book(Depth),Trades(i64,Vec<Trade>)}

struct Tape{
    events:Vec<Event>,duplicates:u64,outside:u64,max_book_gap:i64,books:u64,trades:u64,start:i64,end:i64,
}
// Consume receipt order exactly, including multiple trades delivered in one envelope.
fn read_tape(path:&str,coin:&str,expiry:i64)->Result<Tape>{
    let mut tape=Tape{events:vec![],duplicates:0,outside:0,max_book_gap:0,books:0,trades:0,start:0,end:0};
    let mut seen:HashMap<(i64,u64),(bool,u64,u64)>=HashMap::new();
    let mut last_book:Option<(i64,i64)>=None;
    let mut last_recv=0;
    for (i,line) in BufReader::new(File::open(path).map_err(|e|e.to_string())?).lines().enumerate(){
        let line=line.map_err(|e|e.to_string())?;
        let v:Value=serde_json::from_str(&line).map_err(|e|format!("line {}: {e}",i+1))?;
        let r=time(&v,"receivedMs")?;
        if r<last_recv{return Err("receipt clock moved backwards".into())}
        last_recv=r;
        if r>=expiry{tape.outside+=1;continue}
        let d=&v["data"];
        match v["channel"].as_str(){
            Some("l2Book")=>{
                if d["coin"]!=coin{return Err("unexpected book coin".into())}
                let book=Depth::parse(d,r)?;
                if book.ts>=expiry{tape.outside+=1;continue}
                if let Some((last_ts,last_r))=last_book{
                    if book.ts<last_ts{return Err("book timestamps regressed".into())}
                    tape.max_book_gap=tape.max_book_gap.max(r-last_r);
                }else{tape.start=r}
                last_book=Some((book.ts,r));
                tape.books+=1;tape.events.push(Event::Book(book));
            }
            Some("trades")=>{
                let mut batch=vec![];
                for t in d.as_array().ok_or("invalid trades payload")?{
                    if t["coin"]!=coin{return Err("unexpected trade coin".into())}
                    let trade=Trade{ts:time(t,"time")?,buy:match t["side"].as_str(){
                        Some("B")=>true,Some("A")=>false,_=>return Err("invalid aggressor".into())},
                        px:number(&t["px"])?,sz:number(&t["sz"])?};
                    if !(0.0..=1.0).contains(&trade.px)||trade.sz<=0.0{return Err("invalid trade".into())}
                    if trade.ts>=expiry {tape.outside+=1;continue}
                    let k=(trade.ts,t["tid"].as_u64().ok_or("missing trade identifier")?);
                    let fields=(trade.buy,trade.px.to_bits(),trade.sz.to_bits());
                    if let Some(prev)=seen.insert(k,fields){
                        if prev!=fields{return Err("inconsistent duplicate trade".into())}
                        tape.duplicates+=1;continue
                    }
                    batch.push(trade);tape.trades+=1;
                }
                if !batch.is_empty(){tape.events.push(Event::Trades(r,batch))}
            }
            _=>return Err("unrecognized capture envelope".into()),
        }
        tape.end=r;
    }
    if tape.books==0{return Err("no pre-expiry books".into())}
    Ok(tape)
}

#[derive(Clone,Copy)]
struct Live{order:Order,active:i64}
struct Pending{at:i64,quotes:Quotes}
struct Mark{time:i64,buy:bool,price:f64,qty:f64}
#[derive(Default)]
struct Activity{
    submitted:[u64;2],activated:[u64;2],retired_unfilled:[u64;2],
    live_prints:[u64;2],eligible_prints:[u64;2],strict_through:[u64;2],too_small:[u64;2],at_quote:[u64;2],
}
struct Sim<'a>{
    activity:Activity,
    planned_end:Option<i64>,cfg:&'a Config, mode:Mode,delay:i64,allocation:f64,expiry:i64,account:Account,
    bid:Option<Live>,ask:Option<Live>,pending:Option<Pending>,next:i64,
    buys:u64,sells:u64,maker_cost:f64,taker_cost:f64,peak:f64,max_dd:f64,halt:bool,
    mark_queue:VecDeque<Mark>,marked:u64,markout:f64,turnover:f64, decisions:u64, unsafe_marks:u64,
    last_consuming_trade:Option<i64>,rejected:u64,split:bool,stop_at:Option<i64>,unpriced_halt:bool,last_close_book:Option<i64>,
    min_notional:f64,size_factor:f64,late_candidates:u64,ambiguous:u64,stale_throughs:u64,retired:Vec<(i64,Option<Live>,Option<Live>)>,retired_at:Option<i64>,fill_mid_edge:f64,marked_fees:f64,
}

impl<'a> Sim<'a>{
    fn new(mode:Mode,cfg:&'a Config,delay:i64,allocation:f64,expiry:i64)->Self{
        Self{activity:Activity::default(),planned_end:None,cfg,mode,delay,allocation,expiry,account:Account{cash:WEALTH,yes:0.0,no:0.0},
            bid:None,ask:None,pending:None,next:0,buys:0,sells:0,maker_cost:0.0,taker_cost:0.0,
            peak:WEALTH,max_dd:0.0,halt:false,mark_queue:VecDeque::new(),marked:0,markout:0.0,
            turnover:0.0,decisions:0,unsafe_marks:0,last_consuming_trade:None,rejected:0,split:false,stop_at:None,unpriced_halt:false,last_close_book:None,min_notional:10.0,size_factor:1.0,late_candidates:0,ambiguous:0,stale_throughs:0,retired:vec![],retired_at:None,fill_mid_edge:0.0,marked_fees:0.0}
    }
    fn executable(&self,d:&Depth,now:i64)->bool{
        d.fresh(now) && self.last_consuming_trade.is_none_or(|ts|d.ts>ts)
    }
    fn request_stop(&mut self, now:i64, unpriced:bool){
        if self.stop_at.is_none(){
            self.halt=!unpriced; self.unpriced_halt=unpriced;
            self.stop_at=Some(now+self.delay); self.pending=None;
        }
    }
    fn close_stopped(&mut self,d:&Depth,now:i64){
        if !self.stop_at.is_some_and(|at|now>=at){return}
        let at=self.stop_at.unwrap();
        self.retire(at);
        if d.recv<at || d.ts<at || !self.executable(d,now)||self.last_close_book==Some(d.ts){return}
        let (a,cost)=d.liquidate(&self.account,self.cfg.taker_fee);
        self.account=a; self.taker_cost+=cost;self.last_close_book=Some(d.ts);
    }
    fn mark(&mut self,d:&Depth,now:i64) {
        let (exit,_)=d.liquidate(&self.account,self.cfg.taker_fee);
        if exit.yes+exit.no>1e-8 || (!d.fresh(now) && (self.account.yes-self.account.no).abs()>1e-8) {
            self.unsafe_marks+=1;self.request_stop(now,true);return
        }
        self.peak=self.peak.max(exit.cash);
        self.max_dd=self.max_dd.max((self.peak-exit.cash)/self.peak);
        if self.max_dd>=0.10 { self.request_stop(now,false); }
    }
    fn retire(&mut self,at:i64){
        let b=self.bid.take();let a=self.ask.take();
        self.activity.retired_unfilled[0]+=u64::from(b.is_some());
        self.activity.retired_unfilled[1]+=u64::from(a.is_some());
        if b.is_some() || a.is_some(){self.retired.push((at,b,a));}
        self.retired_at=Some(at);
    }
    fn activate(&mut self,now:i64,d:&Depth){
        if !self.pending.as_ref().is_some_and(|p|p.at<=now){return}
        let p=self.pending.take().unwrap();
        self.retire(p.at);
        let activated=p.at.max(d.recv);
        if self.stop_at.is_some()||!d.fresh(now){return}
        let Some(top)=d.top()else{return};
        if self.account.worst_terminal_after_orders(p.quotes.bid.as_slice(),p.quotes.ask.as_slice(),self.cfg.maker_fee,self.cfg.taker_fee)
            .is_none_or(|worst|worst < 0.90*self.peak) {
            self.rejected+=(p.quotes.bid.is_some() as u64)+(p.quotes.ask.is_some() as u64);
            return;
        }
        if let Some(o)=p.quotes.bid {
            if o.price*o.size>=self.min_notional && o.price<top.ask && self.account.yes-self.account.no+o.size<=self.cfg.inventory_limit+1e-9 && o.price*o.size*(1.0+self.cfg.maker_fee)<=self.account.cash+1e-9{
                self.activity.activated[0]+=1;self.bid=Some(Live{order:o,active:activated})
            }else{self.rejected+=1}
        }
        if let Some(o)=p.quotes.ask{
            if o.price*o.size>=self.min_notional && o.price>top.bid && self.account.no-self.account.yes+o.size<=self.cfg.inventory_limit+1e-9 && o.size<=self.account.yes+1e-9{
                self.activity.activated[1]+=1;self.ask=Some(Live{order:o,active:activated})
            }else{self.rejected+=1}
        }
    }
    fn on_book(&mut self,now:i64,d:&Depth){
        if let Some(top)=d.top(){
            while self.mark_queue.front().is_some_and(|m|m.time<=d.ts){
                let m=self.mark_queue.pop_front().unwrap();
                if d.ts-m.time<=MAX_BOOK_AGE{
                    self.marked+=1;self.marked_fees+=m.qty*m.price*self.cfg.maker_fee;self.markout+=(if m.buy{1.0}else{-1.0})*((top.bid+top.ask)/2.0-m.price)*m.qty;
                }
            }
        }
        if self.executable(d,now) {self.mark(d,now);}
        else if !d.fresh(now) {self.mark(d,now);}
        if self.stop_at.is_some(){self.close_stopped(d,now);return}
        if !d.fresh(now)||d.top().is_none(){
            self.pending=Some(Pending{at:now+self.delay,quotes:Quotes::default()});return
        }
        if !self.split && self.allocation>0.0{
            self.account.split(self.allocation).expect("validated split");
            self.split=true;
        }
        self.activate(now,d);
        if now<self.next||self.pending.is_some() || now+self.delay>=self.expiry{return}
        if self.planned_end.is_some_and(|end|now+self.delay>=end-MAX_BOOK_AGE-self.delay){return}
        let qs=strategy::quotes(self.mode,d.top().unwrap(),self.account,self.cfg);
        self.activity.submitted[0]+=u64::from(qs.bid.is_some());
        self.activity.submitted[1]+=u64::from(qs.ask.is_some());
        self.pending=Some(Pending{at:now+self.delay,quotes:qs});self.next=now+REFRESH_MS;
        self.decisions+=1;
        self.activate(now,d);
    }
    fn on_trade(&mut self,r:i64,t:Trade,d:&Depth){
        if let Some(b)=d.top(){
            if (t.buy && t.px>=b.ask)||(!t.buy && t.px<=b.bid){
                self.last_consuming_trade=Some(t.ts.max(self.last_consuming_trade.unwrap_or(0)));
            }
        }
        self.close_stopped(d,r);
        self.activate(r,d);
        if self.retired_at.is_some_and(|at|t.ts<at && at<=r){self.late_candidates+=1;}
        let idx=self.retired.partition_point(|(end,_,_)|*end<t.ts);
        if let Some((end,b,a))=self.retired.get(idx){
            let old=if t.buy{a}else{b};
            if *end<=r && old.is_some_and(|l| l.active<t.ts && t.sz>=self.size_factor*l.order.size && if t.buy{t.px>l.order.price}else{t.px<l.order.price}){
                self.ambiguous+=1;
            }
        }
        if self.stop_at.is_some_and(|at|r>=at){return}
        let unusable=!d.fresh(r)||t.ts>r||t.ts<d.ts-MAX_BOOK_AGE;
        let slot=if t.buy{&mut self.ask}else{&mut self.bid};
        let Some(l)=slot.as_ref()else{return};
        let i=usize::from(t.buy);
        self.activity.live_prints[i]+=1;
        if !unusable && t.ts>l.active{
            self.activity.eligible_prints[i]+=1;
            if t.px==l.order.price{self.activity.at_quote[i]+=1}
            if if t.buy{t.px>l.order.price}else{t.px<l.order.price}{
                self.activity.strict_through[i]+=1;
                if t.sz<l.order.size*self.size_factor{self.activity.too_small[i]+=1;}
            }
        }
        if t.ts<=l.active || t.sz<l.order.size*self.size_factor || if t.buy{t.px<=l.order.price}else{t.px>=l.order.price}{return}
        if unusable{self.stale_throughs+=1;return}
        let o=slot.take().unwrap().order;
        let value=o.size*o.price;
        let fee=value*self.cfg.maker_fee;
        if t.buy{self.account.cash+=value-fee;self.account.yes-=o.size;self.sells+=1}
        else{self.account.cash-=value+fee;self.account.yes+=o.size;self.buys+=1}
        self.maker_cost+=fee;self.turnover+=value;
        // Markout horizon is measured from fill to an observable future book.
        if let Some(b)=d.top(){self.fill_mid_edge+= (if t.buy{-1.0}else{1.0})*((b.bid+b.ask)*0.5-o.price)*o.size;}
        // Monotone receipt-order queue; use exchange time to determine the markout horizon.
        let position=self.mark_queue.partition_point(|m| m.time<=t.ts+30_000);
        self.mark_queue.insert(position,Mark{time:t.ts+30_000,buy:!t.buy,price:o.price,qty:o.size});
        self.last_consuming_trade=Some(t.ts.max(self.last_consuming_trade.unwrap_or(0)));
    }
    fn run(mut self,t:&Tape)->Value{
        let mut last:Option<&Depth>=None;
        for e in &t.events{
            let now=match e {Event::Book(d)=>d.recv,Event::Trades(r,_)=>*r};
            if let Some(end)=self.planned_end{
                if now>=end{break}
                let stop=end-MAX_BOOK_AGE-self.delay;
                if now>=stop && self.stop_at.is_none(){
                    if let Some(d)=last{self.activate(stop,d);}
                    self.stop_at=Some(stop+self.delay);self.pending=None;
                }
            }
            match e{
                Event::Book(d)=>{self.on_book(d.recv,d);last=Some(d);}
                Event::Trades(r,batch)=>if let Some(d)=last{
                    for trade in batch{self.on_trade(*r,*trade,d)}
                },
            }
        }
        let d=last.unwrap();
        let pre= json!({"yes":self.account.yes,"no":self.account.no,"cash":self.account.cash});
        let (conditional,conditional_fee)=if self.executable(d,t.end)&&self.last_close_book!=Some(d.ts) && self.stop_at.is_none_or(|at|at<=t.end){d.liquidate(&self.account,self.cfg.taker_fee)}
        else{
            let pairs=self.account.yes.min(self.account.no);
            (Account{cash:self.account.cash+pairs,yes:self.account.yes-pairs,no:self.account.no-pairs},0.0)
        };
        let (closed,fee)=if self.planned_end.is_some(){(self.account,0.0)}else{(conditional,conditional_fee)};
        let drained=self.mode==Mode::Cash || self.last_close_book.is_some();
        let flat=closed.yes+closed.no<1e-8;
        if flat {self.max_dd=self.max_dd.max((self.peak-closed.cash)/self.peak);if self.max_dd>=0.10 {self.halt=true;}}
        let side=|i:usize,fills:u64,live:bool|json!({
            "decisionOpportunities":self.decisions,"submitted":self.activity.submitted[i],
            "abstained":self.decisions-self.activity.submitted[i],"activated":self.activity.activated[i],
            "submittedButNotActivated":self.activity.submitted[i]-self.activity.activated[i],
            "retiredUnfilled":self.activity.retired_unfilled[i],"stillLiveAtLastFrame":live,
            "oppositeAggressorPrintsWithLiveOrder":self.activity.live_prints[i],
            "freshPrintsAfterActivation":self.activity.eligible_prints[i],
            "priceAtQuote":self.activity.at_quote[i],
            "strictlyThrough":self.activity.strict_through[i],
            "strictlyThroughButTooSmall":self.activity.too_small[i],
            "fills":fills
        });
        json!({"quoteActivity":{"bid":side(0,self.buys,self.bid.is_some()),"ask":side(1,self.sells,self.ask.is_some())},"fillsBuy":self.buys,"fillsSell":self.sells,"decisions":self.decisions,"tradeNotional":self.turnover,
            "beforeClose":pre,"endingCash":closed.cash,"unliquidatedYes":closed.yes,"unliquidatedNo":closed.no,
            "scheduledEndMs":self.planned_end,"postCancelBookObserved":drained,
            "conditionalLastFrameNetPnl":if conditional.yes+conditional.no<1e-8{Some(conditional.cash-WEALTH)}else{None},"ambiguousLateThroughs":self.ambiguous,"ambiguousStaleThroughs":self.stale_throughs,"netPnl":if self.planned_end.is_some() && drained && flat && self.ambiguous==0 && self.stale_throughs==0 && self.unsafe_marks==0{Some(closed.cash-WEALTH)}else{None},"flat":flat,"drawdownHalt":self.halt,
            "unpricedRiskHalt":self.unpriced_halt,"latePrintsAcrossActivation":self.late_candidates,"maxDrawdownFractionAtPricedEvents":self.max_dd,"unpricedInventoryEvents":self.unsafe_marks,
            "makerFees":self.maker_cost,"takerFees":self.taker_cost+fee,"rejectedAtActivation":self.rejected,
            "markouts30sObserved":self.marked,"markout30sCollateralSum":self.markout,"markout30sAfterMakerFees":self.markout-self.marked_fees,"signedFillToLastMid":self.fill_mid_edge,
            "markouts30sUnavailable":self.buys+self.sells-self.marked,
            "inventoryRevaluationAndExitBasis":if flat{Some(closed.cash-WEALTH+self.maker_cost+self.taker_cost+fee-self.fill_mid_edge)}else{None},"initialSplit":self.split})
    }
}

fn scheduled_end(events:&str,coin:&str)->Result<i64>{
    let path=std::path::Path::new(events).with_file_name("manifest.json");
    let m:Value=serde_json::from_reader(File::open(path).map_err(|e|format!("missing capture manifest: {e}"))?).map_err(|e|e.to_string())?;
    if m["complete"]!=true || m["instrument"]!=coin{return Err("incomplete or wrong-instrument capture manifest".into())}
    let start=time(&m["coverage"],"captureStartMs")?;
    let sec=m["requestedSeconds"].as_i64().filter(|s|(1..=86400).contains(s)).ok_or("invalid requested duration")?;
    Ok(start+sec*1000)
}
fn run()->Result<()>{
    let raw:Vec<_>=env::args().skip(1).collect();
    let sports=if raw.first().is_some_and(|s|s=="sports") {
        if !(2..=9).contains(&raw.len()){return Err("usage: replay sports EVENTS.jsonl [DELAY_MS [MAKER_BPS [TAKER_BPS [MIN_NOTIONAL [SIZE_FACTOR [CLIP_SHARES [ODDS_SHOCK_MULT]]]]]]]".into())}
        Some(sports_replay::from_capture(&raw[1])?)
    } else {None};
    let (args,shock_multiple)=if let Some(game)=sports.as_ref(){
        let mut parsed=vec![raw[1].clone(),game.coin.clone(),game.deadline.to_string()];
        parsed.extend(raw[2..raw.len().min(8)].iter().cloned());
        let shock:f64=raw.get(8).map(String::as_str).unwrap_or("1.10").parse().map_err(|_|"invalid odds shock multiple")?;
        if !shock.is_finite()||!(1.0..=100.0).contains(&shock){return Err("invalid odds shock multiple".into())}
        (parsed,shock)
    }else{(raw,1.10)};
    if !(3..=9).contains(&args.len()){return Err("usage: replay EVENTS.jsonl PRIMARY_COIN EXPIRY_MS [DELAY_MS [MAKER_BPS [TAKER_BPS [MIN_NOTIONAL [TRADE_SIZE_FACTOR [CLIP_SHARES]]]]]]; use replay sports for scheduled sports".into())}
    let expiry:i64=args[2].parse().map_err(|_|"invalid expiry")?;
    let delay:i64=args.get(3).map(String::as_str).unwrap_or("500").parse().map_err(|_|"invalid delay")?;
    let fee=|i:usize,base:&str|->Result<f64>{let n:f64=args.get(i).map(String::as_str).unwrap_or(base).parse().map_err(|_|"invalid fee")?;
        if !n.is_finite()||!(0.0..=1000.0).contains(&n){return Err("fee outside stress range".into())}Ok(n/10000.0)};
    if !(0..=60_000).contains(&delay){return Err("invalid delay".into())}
    let param=|i:usize,base:&str,min:f64| -> Result<f64> {
        args.get(i).map(String::as_str).unwrap_or(base).parse::<f64>().ok()
            .filter(|q|q.is_finite() && *q>=min).ok_or_else(||"invalid replay assumption".into())
    };
    let minimum=param(6,"10",0.0)?;
    let factor=param(7,"1",1.0)?;
    let cfg=Config{clip:param(8,"50",1.0)?,min_notional:minimum,sports_shock:shock_multiple.ln(),tick:if sports.is_some(){0.00001}else{Config::default().tick},maker_fee:fee(4,if sports.is_some(){"8"}else{"4"})?,taker_fee:fee(5,if sports.is_some(){"14"}else{"7"})?,..Config::default()};
    if !cfg.valid(){return Err("invalid clip/config".into())}
    let end=scheduled_end(&args[0],&args[1])?.min(sports.as_ref().map_or(expiry,|game|game.cutoff));
    let execute=|mode,allocation,tape:&Tape| {
        let mut sim=Sim::new(mode,&cfg,delay,allocation,expiry);
        sim.planned_end=Some(end);sim.min_notional=minimum;sim.size_factor=factor;sim.run(tape)
    };
    let tape=read_tape(&args[0],&args[1],end)?;
    if let Some(g)=sports.as_ref(){
        if tape.start<g.capture_start || tape.start<g.metadata_ms {return Err("book predates capture or metadata observation".into())}
        for event in &tape.events{if let Event::Book(book)=event{
            if let Some(top)=book.top(){
                for px in [top.bid,top.ask] {
                    let n=px/cfg.tick;
                    if (n-n.round()).abs()>1e-7{return Err("sports touch not representable at the frozen research grid".into())}
                }
            }
        }}
    }
    let mut report=json!({"coin":args[1],"expiryMs":expiry,"firstBookReceivedMs":tape.start,"endReceivedMs":tape.end,
        "preExpiryBooks":tape.books,"preExpiryUniqueTrades":tape.trades,"duplicateTrades":tape.duplicates,
        "excludedAtOrAfterCutoff":tape.outside,"predeterminedEndMs":end,"maxReceiptBookGapMs":tape.max_book_gap,
        "assumptions":{"initialPayoutCollateral":WEALTH,"initialPairedClaimsPerActivePolicy":100,
        "makerBps":cfg.maker_fee*10000.0,"takerBps":cfg.taker_fee*10000.0,"settlementFeeStressForRiskFloor":cfg.taker_fee,"feeBasis":"flat collateral notional stress; actual fees unverified",
        "delayMs":delay,"refreshMs":REFRESH_MS,"maxBookAgeMs":MAX_BOOK_AGE,"clipShares":cfg.clip,
        "minNotionalScenario":minimum,"tradeSizeFactor":factor,"tick":cfg.tick,"lot":cfg.lot,"riskGamma":cfg.gamma,"inventoryLimit":cfg.inventory_limit,"buffer":cfg.buffer,
        "terminalClose":"Cutoff predeclared by capture clock and expiry. Start cancel at cutoff minus delay minus 10 seconds. After cancellation, require fresh book with exchange and receipt times after effectiveness to flatten unmatched inventory. Residual or missing qualifying book makes headline P&L unavailable. Delayed cancels on drawdown; gaps, delayed prints and pending cancels create unobserved risks.","execution":"One primary book; effective activation is no earlier than receipt of the book used for post-only checks. Confirmed retrospective throughs of retired orders invalidate netPnl. Whole-order strict size-qualified trade-through. Receiver-clock decisions; both trade and receipt must be after activation. Zero split/merge fee; all amounts are payout-collateral units. Displayed close with no market impact beyond visible depth."},
        "riskAdjusted":execute(Mode::RiskAdjusted,100.0,&tape),
        "touch":execute(Mode::Touch,100.0,&tape),
        "cash":execute(Mode::Cash,0.0,&tape)});
    if let Some(g)=sports {
        report["sports"]=g.details;
        report["sports"]["scheduledStartMs"]=json!(g.kickoff);
        report["sports"]["pregameCutoffMs"]=json!(g.cutoff);
        report["sports"]["resolutionDeadlineMs"]=json!(g.deadline);
        report["sports"]["oddsShockMultiple"]=json!(shock_multiple);
        report["sportsShock"]=execute(Mode::Sports,100.0,&tape);
        for name in ["sportsShock","riskAdjusted","touch","cash"]{
            let row=&mut report[name];
            let cash=row["endingCash"].as_f64().ok_or("missing account cash")?;
            let yes=row["unliquidatedYes"].as_f64().ok_or("missing primary inventory")?;
            let no=row["unliquidatedNo"].as_f64().ok_or("missing complementary inventory")?;
            let wealth=|f:f64|cash+(yes*f+no*(1.0-f))*(1.0-cfg.taker_fee);
            row["conditionalTerminalWealthIfCarried"]=json!({
                "sideZeroWins":wealth(1.0),"halfSettlement":wealth(0.5),"sideOneWins":wealth(0.0),
                "feeRateOnPayoutScenario":cfg.taker_fee,"realizedSettlementObserved":false
            });
        }
    }
    println!("{}",serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("{e}");std::process::exit(1)}}

#[cfg(test)]
mod tests {
    use super::*;
    fn depth(t:i64)->Depth{Depth{ts:t,recv:t,bids:vec![(0.45,1000.0)],asks:vec![(0.55,1000.0)]}}
    fn trade(ts:i64,price:f64,size:f64)->Trade {Trade{ts,buy:false,px:price,sz:size}}
    #[test]
    fn activation_strict_through_size_and_duplicate_consumption() {
        let cfg=Config{clip:25.0,..Config::default()};let d=depth(1_000);
        let mut sim=Sim::new(Mode::Touch,&cfg,500,100.0,50_000);
        sim.on_book(1000,&d);
        sim.on_trade(1499,trade(1499,0.44,25.0),&d);
        sim.on_trade(1500,trade(1500,0.44,25.0),&d);
        sim.on_trade(1501,trade(1499,0.44,25.0),&d);
        sim.on_trade(1502,trade(1502,0.45,25.0),&d);
        sim.on_trade(1503,trade(1503,0.44,24.0),&d);
        assert_eq!(sim.buys,0);
        sim.on_trade(1504,trade(1504,0.44,25.0),&d);
        sim.on_trade(1505,trade(1505,0.44,25.0),&d);
        assert_eq!(sim.buys,1);assert_eq!(sim.account.yes,125.0);
        assert_eq!(sim.activity.submitted,[1,1]);assert_eq!(sim.activity.activated,[1,1]);
        assert_eq!(sim.activity.eligible_prints[0],3);assert_eq!(sim.activity.at_quote[0],1);
        assert_eq!(sim.activity.strict_through[0],2);assert_eq!(sim.activity.too_small[0],1);
        assert!((sim.maker_cost-25.0*0.45*cfg.maker_fee).abs()<1e-9);
    }
    #[test]
    fn retired_late_through_invalidates_reported_result(){
        let cfg=Config{clip:25.0,..Config::default()};let mut sim=Sim::new(Mode::Touch,&cfg,500,100.0,50_000);
        sim.on_book(1000,&depth(1000));sim.on_book(1500,&depth(1500));
        sim.on_book(6000,&depth(6000));sim.on_book(6500,&depth(6500));
        sim.on_trade(6600,trade(6400,0.44,25.0),&depth(6500));
        assert_eq!(sim.buys,0);assert_eq!(sim.ambiguous,1);
    }
    #[test]
    fn crossing_replacement_is_rejected_at_arrival() {
        let cfg=Config{clip:25.0,..Config::default()};let mut sim=Sim::new(Mode::Touch,&cfg,500,100.0,50_000);
        sim.on_book(1_000,&depth(1000));
        let d=Depth{ts:1500,recv:1500,bids:vec![(0.40,500.0)],asks:vec![(0.44,500.0)]};
        sim.on_book(1500,&d);
        assert!(sim.bid.is_none());assert_eq!(sim.rejected,1);
    }
    #[test]
    fn cannot_mark_or_flatten_unseen_residual_depth() {
        let cfg=Config::default();let mut sim=Sim::new(Mode::Cash,&cfg,100,0.0,50_000);
        sim.account=Account{cash:9980.0,yes:12.0,no:2.0};
        let d=Depth{ts:1000,recv:1000,bids:vec![(0.4,1.0)],asks:vec![(0.6,10.0)]};
        sim.on_book(1000,&d);
        assert!(sim.unpriced_halt);assert_eq!(sim.account.yes,12.0);
        sim.close_stopped(&d,1100);assert_eq!(sim.account.yes,12.0);
        let d=Depth{ts:1101,recv:1101,..d};
        sim.close_stopped(&d,1101);assert_eq!(sim.account.yes,9.0);
        sim.close_stopped(&d,1102);assert_eq!(sim.account.yes,9.0);
    }
    #[test]
    fn drawdown_halt_remains_latched_after_delayed_close() {
        let cfg=Config::default();let mut sim=Sim::new(Mode::Touch,&cfg,100,0.0,50_000);
        sim.account=Account{cash:8900.0,yes:100.0,no:0.0};let d=depth(1000);
        sim.on_book(1000,&d);assert!(sim.halt);assert_eq!(sim.account.yes,100.0);
        sim.on_book(1100,&depth(1100));assert_eq!(sim.account.yes,0.0);
        assert!(sim.pending.is_none());assert!(sim.max_dd>=0.1);
    }
    #[test]
    fn scheduled_drain_requires_post_effective_snapshot(){
        let cfg=Config{clip:25.0,..Config::default()};
        let mut t=Tape{events:vec![Event::Book(depth(1000)),Event::Book(depth(2000)),
            Event::Trades(6900,vec![trade(6900,0.44,25.0)])],duplicates:0,outside:0,
            max_book_gap:1000,books:2,trades:1,start:1000,end:6900};
        let run=|t:&Tape| {let mut sim=Sim::new(Mode::Touch,&cfg,500,100.0,99_000);
            sim.planned_end=Some(17_000);sim.run(t)};
        let incomplete=run(&t);
        assert_eq!(incomplete["fillsBuy"],1);assert_eq!(incomplete["postCancelBookObserved"],false);
        assert!(incomplete["netPnl"].is_null());
        t.events.push(Event::Book(depth(7100)));t.end=7100;
        let complete=run(&t);
        assert_eq!(complete["flat"],true);assert_eq!(complete["postCancelBookObserved"],true);
        assert!(complete["netPnl"].is_number());
    }
    #[test]
    fn stale_through_of_live_quote_invalidates_pnl(){
        let cfg=Config{clip:25.0,..Config::default()};
        let t=Tape{events:vec![Event::Book(depth(1000)), Event::Book(depth(1500)),
                   Event::Trades(12000,vec![trade(12000,0.44,25.0)])],
            duplicates:0,outside:0,max_book_gap:500,books:2,trades:1,start:1000,end:12000};
        let v=Sim::new(Mode::Touch,&cfg,500,100.0,50_000).run(&t);
        assert_eq!(v["ambiguousStaleThroughs"],1);assert!(v["netPnl"].is_null());
    }
    #[test]
    fn terminal_trade_cannot_liquidate_against_consumed_depth(){
        let cfg=Config{clip:25.0,..Config::default()};
        let d=depth(1000);
        let t=Tape{events:vec![Event::Book(d),Event::Trades(1501,vec![trade(1501,0.44,25.0)])],
            duplicates:0,outside:0,max_book_gap:0,books:1,trades:1,start:1000,end:1501};
        let v=Sim::new(Mode::Touch,&cfg,500,100.0,50_000).run(&t);
        assert_eq!(v["fillsBuy"],1);assert_eq!(v["flat"],false);assert!(v["netPnl"].is_null());
        assert_eq!(v["unliquidatedYes"],25.0);
    }
    #[test]
    fn complete_pairs_merge_before_unpaired_depth_walk() {
        let d=Depth{ts:1000,recv:1000,bids:vec![],asks:vec![(0.55,1.0),(0.60,2.0)]};
        let (a,fee)=d.liquidate(&Account{cash:9.0,yes:2.0,no:6.0},0.01);
        assert!((a.no-1.0).abs()<1e-9);assert_eq!(a.yes,0.0);
        assert!((fee-0.0125).abs()<1e-9);assert!((a.cash-12.2375).abs()<1e-9);
    }
}
