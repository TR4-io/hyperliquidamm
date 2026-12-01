//! Pregame descriptive benchmark. No parameters are fitted on the capture.
use serde_json::{json, Value};
use std::{env, fs::File, io::{BufRead, BufReader}};

const GRID: i64 = 5_000;
const HORIZON: i64 = 30_000;
const MAX_AGE: i64 = 10_000;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy)]
struct Book { recv: i64, exch: i64, prices: Option<(f64, f64)> }

fn time(v: &Value, key: &str) -> Result<i64> {
    v[key].as_i64().filter(|t| (0..10_000_000_000_000).contains(t))
        .ok_or_else(|| format!("invalid {key}"))
}

fn num(v: &Value) -> Result<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|v| v.is_finite())
        .ok_or_else(|| "invalid numeric quote field".to_string())
}

fn prices(data: &Value) -> Result<Option<(f64, f64)>> {
    let sides = data["levels"].as_array().filter(|a| a.len() == 2).ok_or("bad book sides")?;
    let mut pair = [(0.0, 0.0); 2];
    let mut empty = false;
    for (i, side) in sides.iter().enumerate() {
        let levels = side.as_array().ok_or("bad side")?;
        if let Some(level) = levels.first() {
            let p = num(&level["px"])?;
            let size = num(&level["sz"])?;
            if !(0.0..=1.0).contains(&p) || size <= 0.0 { return Err("invalid outcome level".into()); }
            pair[i] = (p,size);
        } else { empty = true; }
    }
    if empty { return Ok(None); }
    let [(b,bq),(a,aq)] = pair;
    if a <= b { return Err("crossed or locked book".into()); }
    let scale = bq.max(aq);
    let w = (bq/scale) / (bq/scale + aq/scale);
    Ok(Some(((a+b)/2.0, b+(a-b)*w)))
}

fn read(reader: impl BufRead, coin: &str) -> Result<Vec<Book>> {
    let mut books = Vec::new();
    let mut last_recv = None;
    let mut last_exch = None;
    for line in reader.lines() {
        let raw = line.map_err(|e| e.to_string())?;
        let row:Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let r = time(&row,"receivedMs")?;
        if last_recv.is_some_and(|t| r<t) { return Err("receipt clock regressed".into()); }
        last_recv = Some(r);
        match row["channel"].as_str() {
            Some("trades") => continue,
            Some("l2Book") => (),
            _ => return Err("unexpected tape channel".into()),
        }
        let d = &row["data"];
        if d["coin"].as_str()!=Some(coin) { return Err("unexpected book coin".into()); }
        let e = time(d,"time")?;
        if last_exch.is_some_and(|t| e<t) { return Err("exchange book time regressed".into()); }
        last_exch = Some(e);
        books.push(Book { recv:r, exch:e, prices:prices(d)? });
    }
    Ok(books)
}

// Use exactly the latest book already received. Empty or stale latest books invalidate the observation.
fn asof(books: &[Book], at:i64) -> Option<(f64,f64)> {
    let idx=books.partition_point(|b| b.recv<=at).checked_sub(1)?;
    let b=books[idx];
    if b.exch>b.recv || at-b.recv>MAX_AGE || at-b.exch>MAX_AGE { return None; }
    b.prices
}

#[derive(Default)]
struct Loss { sq:f64, abs:f64, signed:f64 }
impl Loss {
    fn add(&mut self,e:f64) { self.sq+=e*e; self.abs+=e.abs(); self.signed+=e; }
    fn show(&self,n:u64)->Value {
        if n==0 { return Value::Null; }
        let d=n as f64;
        json!({"meanSquaredError":self.sq/d,"meanAbsoluteError":self.abs/d,"meanSignedForecastMinusTarget":self.signed/d})
    }
}

#[derive(Default)]
struct Scores {
    n:u64, changed:u64, nonzero_tilt:u64, midpoint:Loss, micro:Loss, blend:Loss,
    tilt_sq:f64, tilt_times_move:f64,
}
impl Scores {
    fn add(&mut self, m:f64, u:f64, y:f64) {
        let x=u-m;
        let delta=y-m;
        self.n+=1;
        self.changed+=u64::from(delta.abs()>1e-12);
        self.nonzero_tilt+=u64::from(x.abs()>1e-12);
        self.midpoint.add(-delta);
        self.micro.add(x-delta);
        self.blend.add(0.5*x-delta);
        self.tilt_sq+=x*x;
        self.tilt_times_move+=x*delta;
    }
    fn show(&self)->Value {
        let mean=|sum:f64| if self.n>0 {Some(sum/self.n as f64)} else {None};
        json!({"pairs":self.n,"changedTargetMidpoint":self.changed,"nonzeroDepthTilt":self.nonzero_tilt,
            "midpoint":self.midpoint.show(self.n),"microprice":self.micro.show(self.n),
            "halfBlend":self.blend.show(self.n),"microMinusMidpointMse":mean(self.micro.sq-self.midpoint.sq),
            "halfBlendMinusMidpointMse":mean(self.blend.sq-self.midpoint.sq),
            "meanSquaredDepthTilt":mean(self.tilt_sq),"meanDepthTiltTimesFutureMove":mean(self.tilt_times_move)})
    }
}

fn contrast(books:&[Book], coin:&str, start:i64, end:i64) -> Result<Value> {
    if start<0 || end<=start || end>=10_000_000_000_000 || end-start>31*86_400_000 { return Err("invalid observation window".into()); }
    let mut t=((start+GRID-1)/GRID)*GRID;
    let mut all=Scores::default();
    let mut disjoint=Scores::default();
    let (mut ticks,mut censored,mut missing_decision,mut missing_target)=(0u64,0u64,0u64,0u64);
    while t<end {
        ticks+=1;
        if t+HORIZON>=end { censored+=1; }
        else if let Some((m,u))=asof(books,t) {
            if let Some((y,_))=asof(books,t+HORIZON) {
                all.add(m,u,y);
                if t%HORIZON==0 { disjoint.add(m,u,y); }
            } else { missing_target+=1; }
        } else { missing_decision+=1; }
        t+=GRID;
    }
    Ok(json!({"coin":coin,"startInclusiveMs":start,"endExclusiveMs":end,"gridMs":GRID,
        "horizonMs":HORIZON,"maxReceiptAndExchangeAgeMs":MAX_AGE,"bookMessages":books.len(),
        "gridTicks":ticks,"rightCensoredHorizon":censored,"missingDecisionBook":missing_decision,
        "missingTargetAfterValidDecision":missing_target,"paired":all.show(),"disjointThirtySecondGrid":disjoint.show()}))
}

fn run()->Result<()> {
    let args:Vec<String>=env::args().skip(1).collect();
    if args.len()!=4 { return Err("usage: sports_stats EVENTS.jsonl PRIMARY_COIN START_MS END_MS".into()); }
    let books=read(BufReader::new(File::open(&args[0]).map_err(|e|e.to_string())?), &args[1])?;
    let start=args[2].parse().map_err(|_|"invalid start")?;
    let end=args[3].parse().map_err(|_|"invalid end")?;
    println!("{}",serde_json::to_string_pretty(&contrast(&books,&args[1],start,end)?).map_err(|e|e.to_string())?);
    Ok(())
}
fn main() { if let Err(e)=run() { eprintln!("{e}"); std::process::exit(1); } }

#[cfg(test)]
mod tests {
    use super::*;
    fn book(recv:i64, p:f64, u:f64)->Book {Book{recv,exch:recv-1,prices:Some((p,u))}}
    #[test]
    fn delayed_book_never_leaks_and_empty_book_invalidates() {
        let mut books=vec![book(1000,0.4,0.42),book(5001,0.6,0.58)];
        assert_eq!(asof(&books,5000),Some((0.4,0.42)));
        assert_eq!(asof(&books,15002),None);
        books.push(Book{recv:15003,exch:15003,prices:None});
        assert_eq!(asof(&books,15003),None);
    }
    #[test]
    fn paired_error_identity_missing_data_and_right_boundary() {
        let b=vec![book(1000,0.4,0.5),book(34_999,0.6,0.61)];
        let v=contrast(&b,"#11",5000,40000).unwrap();
        assert_eq!(v["gridTicks"],7);
        assert_eq!(v["rightCensoredHorizon"],6);
        assert_eq!(v["paired"]["pairs"],1);
        assert!((v["paired"]["microMinusMidpointMse"].as_f64().unwrap()+0.03).abs()<1e-12);
        assert_eq!(v["disjointThirtySecondGrid"]["pairs"],0);
        let w=contrast(&[],"#11",5000,40000).unwrap();
        assert_eq!(w["missingDecisionBook"],1);
        assert!(w["paired"]["microprice"].is_null());
    }
    #[test]
    fn missing_future_book_is_counted_and_upweighting_the_bid_raises_microprice() {
        let v=contrast(&[book(1000,0.4,0.41)],"#11",5000,40000).unwrap();
        assert_eq!(v["missingTargetAfterValidDecision"],1);
        let b=json!({"levels":[[{"px":"0.4","sz":"3"}],[{"px":"0.6","sz":"1"}]]});
        let (m,u)=prices(&b).unwrap().unwrap();
        assert!((m-0.5).abs()<1e-12 && (u-0.55).abs()<1e-12);
    }
}
