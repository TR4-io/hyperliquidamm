//! Offline replay of one primary HIP-4 outcome coin. All amounts are payout-collateral units.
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

struct Live{order:Order,active:i64}
struct Pending{at:i64,quotes:Quotes}
struct Mark{time:i64,buy:bool,price:f64,qty:f64}
struct Sim<'a>{
    cfg:&'a Config, mode:Mode,delay:i64,allocation:f64,expiry:i64,account:Account,
    bid:Option<Live>,ask:Option<Live>,pending:Option<Pending>,next:i64,
    buys:u64,sells:u64,maker_cost:f64,taker_cost:f64,peak:f64,max_dd:f64,halt:bool,
    mark_queue:VecDeque<Mark>,marked:u64,markout:f64,turnover:f64, decisions:u64, unsafe_marks:u64,
    rejected:u64,split:bool,
}

impl<'a> Sim<'a>{
    fn new(mode:Mode,cfg:&'a Config,delay:i64,allocation:f64,expiry:i64)->Self{
        Self{cfg,mode,delay,allocation,expiry,account:Account{cash:WEALTH,yes:0.0,no:0.0},
            bid:None,ask:None,pending:None,next:0,buys:0,sells:0,maker_cost:0.0,taker_cost:0.0,
            peak:WEALTH,max_dd:0.0,halt:false,mark_queue:VecDeque::new(),marked:0,markout:0.0,
            turnover:0.0,decisions:0,unsafe_marks:0,rejected:0,split:false}
    }
    fn stop(&mut self){
        self.halt=true;self.bid=None;self.ask=None;self.pending=None;
    }
    fn mark(&mut self,d:&Depth,now:i64) {
        let (exit,_)=d.liquidate(&self.account,self.cfg.taker_fee);
        if exit.yes+exit.no>1e-8 || !d.fresh(now){
            if self.account.yes!=self.account.no {self.unsafe_marks+=1;}
            if exit.yes+exit.no>1e-8 || !d.fresh(now) {return}
        }
        self.peak=self.peak.max(exit.cash);
        self.max_dd=self.max_dd.max((self.peak-exit.cash)/self.peak);
        if self.max_dd>=0.10 && !self.halt{
            self.stop();let(a,fee)=d.liquidate(&self.account,self.cfg.taker_fee);
            self.account=a;self.taker_cost+=fee;
        }
    }
    fn activate(&mut self,now:i64,d:&Depth){
        if !self.pending.as_ref().is_some_and(|p|p.at<=now){return}
        let p=self.pending.take().unwrap();
        self.bid=None;self.ask=None;
        if self.halt||!d.fresh(now){return}
        let Some(top)=d.top()else{return};
        if let Some(o)=p.quotes.bid {
            if o.price<top.ask && o.price*o.size*(1.0+self.cfg.maker_fee)<=self.account.cash+1e-9{
                self.bid=Some(Live{order:o,active:p.at})
            }else{self.rejected+=1}
        }
        if let Some(o)=p.quotes.ask{
            if o.price>top.bid && o.size<=self.account.yes+1e-9{
                self.ask=Some(Live{order:o,active:p.at})
            }else{self.rejected+=1}
        }
    }
    fn on_book(&mut self,now:i64,d:&Depth){
        if let Some(top)=d.top(){
            while self.mark_queue.front().is_some_and(|m|m.time<=d.ts){
                let m=self.mark_queue.pop_front().unwrap();
                if d.ts-m.time<=MAX_BOOK_AGE{
                    self.marked+=1;self.markout+=(if m.buy{1.0}else{-1.0})*((top.bid+top.ask)/2.0-m.price)*m.qty;
                }
            }
        }
        self.mark(d,now);
        if self.halt {return}
        if !d.fresh(now)||d.top().is_none(){
            self.bid=None;self.ask=None;self.pending=None;return
        }
        if !self.split && self.allocation>0.0{
            self.account.split(self.allocation).expect("validated split");
            self.split=true;
        }
        self.activate(now,d);
        if now<self.next||self.pending.is_some() || now+self.delay>=self.expiry{return}
        let qs=strategy::quotes(self.mode,d.top().unwrap(),self.account,self.cfg);
        self.pending=Some(Pending{at:now+self.delay,quotes:qs});self.next=now+REFRESH_MS;
        self.decisions+=1;
        self.activate(now,d);
    }
    fn on_trade(&mut self,r:i64,t:Trade,d:&Depth){
        if self.halt{return}
        self.activate(r,d);
        if !d.fresh(r)||t.ts>r||t.ts<d.ts-MAX_BOOK_AGE{return}
        let slot=if t.buy{&mut self.ask}else{&mut self.bid};
        let Some(l)=slot.as_ref()else{return};
        if t.ts<=l.active || t.sz<l.order.size || if t.buy{t.px<=l.order.price}else{t.px>=l.order.price}{return}
        let o=slot.take().unwrap().order;
        let value=o.size*o.price;
        let fee=value*self.cfg.maker_fee;
        if t.buy{self.account.cash+=value-fee;self.account.yes-=o.size;self.sells+=1}
        else{self.account.cash-=value+fee;self.account.yes+=o.size;self.buys+=1}
        self.maker_cost+=fee;self.turnover+=value;
        // Markout horizon is measured from fill to an observable future book.
        self.mark_queue.push_back(Mark{time:r+30_000,buy:!t.buy,price:o.price,qty:o.size});
        self.mark(d,r);
    }
    fn run(mut self,t:&Tape)->Value{
        let mut last=None;
        for e in &t.events{
            match e{
                Event::Book(d)=>{self.on_book(d.recv,d);last=Some(d);}
                Event::Trades(r,batch)=>if let Some(d)=last{
                    for trade in batch{self.on_trade(*r,*trade,d)}
                },
            }
        }
        let d=last.unwrap();
        let pre= json!({"yes":self.account.yes,"no":self.account.no,"cash":self.account.cash});
        let (closed,fee)=if d.fresh(t.end){d.liquidate(&self.account,self.cfg.taker_fee)}
        else{
            let pairs=self.account.yes.min(self.account.no);
            (Account{cash:self.account.cash+pairs,yes:self.account.yes-pairs,no:self.account.no-pairs},0.0)
        };
        let flat=closed.yes+closed.no<1e-8;
        json!({"fillsBuy":self.buys,"fillsSell":self.sells,"decisions":self.decisions,"tradeNotional":self.turnover,
            "beforeClose":pre,"endingCash":closed.cash,"unliquidatedYes":closed.yes,"unliquidatedNo":closed.no,
            "netPnl":if flat{Some(closed.cash-WEALTH)}else{None},"flat":flat,"drawdownHalt":self.halt,
            "maxDrawdownFractionAtPricedEvents":self.max_dd,"unpricedInventoryEvents":self.unsafe_marks,
            "makerFees":self.maker_cost,"takerFees":self.taker_cost+fee,"rejectedAtActivation":self.rejected,
            "markouts30sObserved":self.marked,"markout30sCollateralSum":self.markout,"initialSplit":self.split})
    }
}

fn run()->Result<()>{
    let args:Vec<_>=env::args().skip(1).collect();
    if !(3..=6).contains(&args.len()){return Err("usage: replay EVENTS.jsonl PRIMARY_COIN EXPIRY_MS [DELAY_MS [MAKER_BPS [TAKER_BPS]]]".into())}
    let expiry:i64=args[2].parse().map_err(|_|"invalid expiry")?;
    let delay:i64=args.get(3).map(String::as_str).unwrap_or("500").parse().map_err(|_|"invalid delay")?;
    let fee=|i:usize,base:&str|->Result<f64>{let n:f64=args.get(i).map(String::as_str).unwrap_or(base).parse().map_err(|_|"invalid fee")?;
        if !n.is_finite()||!(0.0..=1000.0).contains(&n){return Err("fee outside stress range".into())}Ok(n/10000.0)};
    if !(0..=60_000).contains(&delay){return Err("invalid delay".into())}
    let cfg=Config{maker_fee:fee(4,"4")?,taker_fee:fee(5,"7")?,..Config::default()};
    let tape=read_tape(&args[0],&args[1],expiry)?;
    let report=json!({"coin":args[1],"expiryMs":expiry,"firstBookReceivedMs":tape.start,"endReceivedMs":tape.end,
        "preExpiryBooks":tape.books,"preExpiryUniqueTrades":tape.trades,"duplicateTrades":tape.duplicates,
        "excludedPostExpiry":tape.outside,"maxReceiptBookGapMs":tape.max_book_gap,
        "assumptions":{"initialPayoutCollateral":WEALTH,"initialPairedClaimsPerActivePolicy":100,
        "makerBps":cfg.maker_fee*10000.0,"takerBps":cfg.taker_fee*10000.0,"feeBasis":"flat collateral notional stress; actual fees unverified",
        "delayMs":delay,"refreshMs":REFRESH_MS,"maxBookAgeMs":MAX_BOOK_AGE,"clipShares":cfg.clip,
        "tick":cfg.tick,"lot":cfg.lot,"riskGamma":cfg.gamma,"inventoryLimit":cfg.inventory_limit,"buffer":cfg.buffer,
        "execution":"One primary book, whole-order strict size-qualified trade-through. Receiver-clock decisions; both trade and receipt must be after activation. Zero split/merge fee; all amounts are payout-collateral units. Displayed close with no market impact beyond visible depth."},
        "riskAdjusted":Sim::new(Mode::RiskAdjusted,&cfg,delay,100.0,expiry).run(&tape),
        "touch":Sim::new(Mode::Touch,&cfg,delay,100.0,expiry).run(&tape),
        "cash":Sim::new(Mode::Cash,&cfg,delay,0.0,expiry).run(&tape)});
    println!("{}",serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}
fn main(){if let Err(e)=run(){eprintln!("{e}");std::process::exit(1)}}
