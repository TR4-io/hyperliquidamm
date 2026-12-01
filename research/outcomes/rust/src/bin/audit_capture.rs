//! Independently verify a completed raw capture without changing its contents.
use serde_json::{json, Value};
use std::{collections::BTreeMap, error::Error, fs::File, io::{BufRead, BufReader}, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn number(v: &Value, name: &str) -> Result<f64> {
    let x: f64 = v[name].as_str().ok_or("Expected decimal string")?.parse()?;
    if !x.is_finite() { return Err("Nonfinite market value".into()); }
    Ok(x)
}

fn level(v: &Value) -> Result<(f64, f64)> {
    let p = number(v, "px")?;
    let s = number(v, "sz")?;
    if !(0.0..=1.0).contains(&p) || s <= 0.0 { return Err("Invalid outcome price or size".into()); }
    Ok((p, s))
}

fn median(xs: &mut [i64]) -> Option<f64> {
    if xs.is_empty() { return None; }
    xs.sort_unstable();
    let mid = xs.len() / 2;
    Some((xs[mid] as f64 + xs[(xs.len() - 1) / 2] as f64) / 2.0)
}

fn verify_sports(dir:&Path, manifest:&Value, meta:&Value, session_end:i64)->Result<Value>{
    let contract=&manifest["selectedOutcome"];
    let spec=&manifest["sports"];
    if contract["name"]!="template:sportsContestWinner" || contract["quoteToken"]!="USDC" || contract["venue"]!="out"{
        return Err("Unexpected sports market".into());
    }
    let templates:Value=serde_json::from_reader(File::open(dir.join("outcomeTemplates.json"))?)?;
    let matching:Vec<_>=templates.as_array().ok_or("Expected official templates")?.iter()
        .filter(|v|v["id"]=="sportsContestWinner").collect();
    if matching.len()!=1 || matching[0]!=&spec["selectedTemplate"] {return Err("Official sports template mismatch".into());}
    let role_names=matching[0].pointer("/role/standaloneOutcome/sideNames").and_then(Value::as_array).ok_or("Missing standalone sports side rule")?;
    let sides=contract["sideSpecs"].as_array().ok_or("Missing raw labels")?;
    if role_names.len()!=2 || sides.len()!=2 {return Err("Sports sides not binary".into());}
    let mut fields=BTreeMap::new();
    for kv in contract["description"].as_str().ok_or("Missing game description")?.split('|'){
        let(k,v)=kv.split_once(':').ok_or("Malformed game metadata")?;if v.trim().is_empty()||fields.insert(k,v).is_some(){return Err("Ambiguous game metadata".into());}
    }
    let field=|k| fields.get(k).copied().ok_or("Missing game field");
    let ts=|raw:&str|->Result<i64>{Ok(chrono::NaiveDateTime::parse_from_str(raw,"%Y%m%d-%H%M")?.and_utc().timestamp_millis())};
    let start=ts(field("scheduledStart")?)?;let resolution=ts(field("resolutionDeadline")?)?;
    if spec["quoteCutoffMs"]!=start || spec["scheduledStartMs"]!=start || spec["resolutionDeadlineMs"]!=resolution || resolution<=start || session_end>=start{
        return Err("Sports schedule or cutoff mismatch".into());
    }
    for (k,v) in [("competition","NBA"),("sport","Basketball"),("stage","Regular Season"),("contestType","Match"),("countedPlay","the full game including overtime")]{
        if field(k)?!=v{return Err("Wrong NBA contract class".into());}
    }
    if !matches!(field("officialSource")?,"nba.com"|"www.nba.com"){return Err("Unexpected official resolver".into());}
    let teams=[field("participantA")?,field("participantB")?];let shorts=[field("shortNameA")?,field("shortNameB")?];
    if teams[0]==teams[1]||shorts[0]==shorts[1]{return Err("Ambiguous teams".into());}
    let map=|s:&str|->Result<usize>{
        let v=s.strip_prefix("template:").unwrap_or(s);
        match(v=="{participantA}"||v=="{shortNameA}"||v==teams[0]||v==shorts[0],v=="{participantB}"||v=="{shortNameB}"||v==teams[1]||v==shorts[1]){
            (true,false)=>Ok(0),(false,true)=>Ok(1),_=>Err("Unverified team label".into())
        }
    };
    let mut assignments=[0usize,0usize];
    for i in 0..2{
        let r=map(role_names[i].as_str().ok_or("Invalid template role name")?)?;
        let raw=map(sides[i]["name"].as_str().ok_or("Invalid official token name")?)?;
        if raw!=r || spec[format!("side{i}Participant")]!=teams[raw] || spec[format!("side{i}Label")]!=shorts[raw] {return Err("Raw and derived sports teams disagree".into());}
        assignments[i]=raw;
    }
    if assignments[0]==assignments[1]{return Err("Duplicated sports team".into());}
    let id=manifest["outcomeId"].as_u64().ok_or("Missing outcome ID")?;
    for q in meta["questions"].as_array().ok_or("Missing questions")? {
        if q["fallbackOutcome"].as_u64().ok_or("Invalid fallback outcome")?==id ||
           q["namedOutcomes"].as_array().ok_or("Missing question outcomes")?.iter().any(|v|v.as_u64()==Some(id)) {
            return Err("Outcome belongs to a question".into());
        }
    }
    Ok(json!({"verifiedIndependentSportsRole":true,"side0":teams[assignments[0]],"side1":teams[assignments[1]],
        "scheduledStartMs":start,"resolutionDeadlineMs":resolution,"sessionEndBeforeStartMs":start-session_end}))
}

fn audit(dir: &Path) -> Result<Value> {
    let manifest: Value = serde_json::from_reader(File::open(dir.join("manifest.json"))?)?;
    let metadata: Value = serde_json::from_reader(File::open(dir.join("outcomeMeta.json"))?)?;
    if manifest["complete"] != true || manifest["network"] != "mainnet" || manifest["side"] != 0 {
        return Err("Require a completed mainnet side-zero capture".into());
    }
    let id = manifest["outcomeId"].as_u64().ok_or("Missing outcome identifier")?;
    let coin = format!("#{}", id.checked_mul(10).ok_or("Invalid outcome identifier")?);
    let selected = &manifest["selectedOutcome"];
    if manifest["instrument"] != coin || selected["outcome"] != id
       || metadata["outcomes"].as_array().ok_or("Invalid metadata")?.iter().filter(|v| *v == selected).count() != 1 {
        return Err("Manifest and venue metadata disagree".into());
    }
    let cov = &manifest["coverage"];
    let start = cov["captureStartMs"].as_i64().ok_or("Missing start")?;
    let end = cov["captureEndMs"].as_i64().ok_or("Missing end")?;
    if end <= start || cov["bothSubscriptionsAcknowledged"] != true {
        return Err("Invalid session boundaries or subscriptions".into());
    }
    let mut prev_receipt = start;
    let mut first_book = None;
    let mut last_book = None;
    let mut first_receipt = None;
    let mut previous_touch = None;
    let mut raw_trades = 0u64;
    let mut trade_packets = 0u64;
    let mut trades = BTreeMap::new();
    let mut ages = Vec::new();
    let mut gaps = Vec::new();
    let mut spreads = Vec::new();
    let (mut empty, mut crossed, mut changes) = (0, 0, 0);
    for line in BufReader::new(File::open(dir.join("events.jsonl"))?).lines() {
        let event: Value = serde_json::from_str(&line?)?;
        let received = event["receivedMs"].as_i64().ok_or("Missing receipt time")?;
        if received < prev_receipt || received > end { return Err("Invalid receipt clock".into()); }
        prev_receipt = received;
        let data = &event["data"];
        match event["channel"].as_str() {
            Some("l2Book") => {
                if data["coin"] != coin { return Err("Wrong book coin".into()); }
                let t = data["time"].as_i64().ok_or("Invalid book timestamp")?;
                if let Some(prev) = last_book {
                    if t < prev { return Err("Book time regressed".into()); }
                    gaps.push(t - prev);
                }
                first_book.get_or_insert(t);
                first_receipt.get_or_insert(received);
                last_book = Some(t);
                ages.push(received - t);
                let sides = data["levels"].as_array().ok_or("Missing levels")?;
                if sides.len() != 2 { return Err("Expected two sides".into()); }
                let mut top = [None, None];
                for (i, side) in sides.iter().enumerate() {
                    let mut last = None;
                    for row in side.as_array().ok_or("Invalid side")? {
                        let (price, _) = level(row)?;
                        if last.is_some_and(|prev| if i == 0 { price >= prev } else { price <= prev }) {
                            return Err("Duplicated or unordered depth".into());
                        }
                        top[i].get_or_insert(price);
                        last = Some(price);
                    }
                }
                if let [Some(bid),Some(ask)] = top {
                    crossed += usize::from(bid >= ask);
                    spreads.push(((ask - bid) * 1_000_000.0).round() as i64);
                } else { empty += 1; }
                if previous_touch.is_some_and(|previous| top != previous) {changes += 1;}
                previous_touch = Some(top);
            }
            Some("trades") => {
                trade_packets += 1;
                for trade in data.as_array().ok_or("Invalid trades")? {
                    if trade["coin"] != coin { return Err("Wrong trade coin".into()); }
                    let t = trade["time"].as_i64().ok_or("Invalid trade time")?;
                    let tid = trade["tid"].as_u64().ok_or("Missing trade identifier")?;
                    let (px, sz) = level(trade)?;
                    let side = match trade["side"].as_str() {Some("A") => false, Some("B") => true, _ => return Err("Invalid aggressor side".into())};
                    let value = (px.to_bits(), sz.to_bits(), side);
                    let (existing,_) = trades.entry((t,tid)).or_insert((value,received));
                    if *existing != value { return Err("Contradictory repeated trade".into()); }
                    raw_trades += 1;
                }
            }
            _ => return Err("Unrecognized captured channel".into()),
        }
    }
    let first = first_book.ok_or("No books")?;
    let last = last_book.ok_or("No books")?;
    let got = first_receipt.ok_or("No book receipts")?;
    let max_gap = gaps.iter().max().copied().unwrap_or(0);
    if cov["bookMessages"].as_u64() != Some(ages.len() as u64) || cov["rawTradeRows"] != raw_trades ||
       cov["firstBookMs"] != first || cov["lastBookMs"] != last || cov["maximumBookGapMs"] != max_gap {
        return Err("Reconstructed counts, bounds or gaps differ from manifest".into());
    }
    let inside = trades.iter().filter(|((t,_),(_,r))| first <= *t && *t <= last && *r >= got).count();
    let buys = trades.values().filter(|((_,_,buy),_)|*buy).count();
    let sports = if manifest.get("sports").is_some() {verify_sports(dir,&manifest,&metadata,end)?}else{Value::Null};
    Ok(json!({"sportsValidation":sports,"instrument":coin,"selectedOutcome":selected,"captureStartMs":start,"captureEndMs":end,
        "firstBookMs":first,"lastBookMs":last,"books":ages.len(),"tradePackets":trade_packets,"rawTrades":raw_trades,
        "uniqueTrades":trades.len(),"duplicateTrades":raw_trades-trades.len() as u64,"uniqueAggressorBuysAllTimes":buys,
        "uniqueAggressorSellsAllTimes":trades.len()-buys,"uniqueTradesWithinBookSpanAndAfterFirstBookReceipt":inside,
        "emptyBooks":empty,"lockedOrCrossedBooks":crossed,"touchChanges":changes,
        "maxBookGapMs":max_gap,"medianBookGapMs":median(&mut gaps),"medianBookAgeAtReceiptMs":median(&mut ages),
        "medianQuotedSpreadPerShare":median(&mut spreads).map(|v|v/1_000_000.0)}))
}

fn main() -> Result<()> {
    let path = std::env::args().nth(1).ok_or("Usage: audit_capture CAPTURE_DIRECTORY")?;
    println!("{}", serde_json::to_string_pretty(&audit(Path::new(&path))?)?);
    Ok(())
}
