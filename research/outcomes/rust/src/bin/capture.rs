//! Read-only capture of one outcome's side-zero merged book and public trades.
use chrono::NaiveDateTime;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    error::Error, fs::{self, File}, io::{BufWriter, Write},
    path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{timeout, timeout_at, Instant};
use tokio_tungstenite::{connect_async_with_config,tungstenite::Message};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const INFO: &str = "https://api.hyperliquid.xyz/info";
const WS: &str = "wss://api.hyperliquid.xyz/ws";

fn now_ms() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis().try_into()?)
}
fn save(path: &Path, value: &Value) -> Result<()> {
    let mut f=File::create(path)?;
    serde_json::to_writer_pretty(&mut f,value)?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    Ok(())
}
fn automatic_id(meta: &Value, end_ms: u64) -> Result<u64> {
    let mut candidates = Vec::new();
    for item in meta["outcomes"].as_array().ok_or("Missing outcomes")? {
        let Some(description)=item["description"].as_str() else {continue};
        let fields:std::collections::BTreeMap<_,_>=description.split('|').filter_map(|kv|kv.split_once(':')).collect();
        if fields.get("class")!=Some(&"priceBinary") || fields.get("underlying")!=Some(&"BTC")
            || fields.get("period")!=Some(&"1d") || item["sideSpecs"][0]["name"]!="Yes" {continue;}
        let Some(expiry)=fields.get("expiry") else {continue;};
        let date=NaiveDateTime::parse_from_str(expiry,"%Y%m%d-%H%M")?.and_utc();
        let time=u64::try_from(date.timestamp_millis())?;
        if time>end_ms {candidates.push((time,item["outcome"].as_u64().ok_or("Missing outcome ID")?));}
    }
    candidates.sort_unstable();
    candidates.first().map(|p|p.1).ok_or_else(||"No unexpired daily BTC binary covers the requested window".into())
}
fn selected(meta: &Value, id: u64) -> Result<&Value> {
    let matches: Vec<_> = meta["outcomes"].as_array().ok_or("Missing outcomes")?.iter()
        .filter(|o| o["outcome"].as_u64()==Some(id)).collect();
    if matches.len()!=1 { return Err("Expected exactly one listed outcome with this ID".into()); }
    let item=matches[0];
    if item["sideSpecs"].as_array().map(Vec::len)!=Some(2) {
        return Err("Outcome needs two identified sides".into());
    }
    Ok(item)
}

async fn stream(dir: &Path, coin: &str, seconds: u64) -> Result<Value> {
    let (mut socket,_)=timeout(Duration::from_secs(20),connect_async_with_config(WS,None,true)).await??;
    for channel in ["l2Book","trades"] {
        let command=json!({"method":"subscribe","subscription":{"type":channel,"coin":coin}});
        socket.send(Message::Text(command.to_string().into())).await?;
    }
    let start=now_ms()?;
    let end=Instant::now()+Duration::from_secs(seconds);
    let mut file=BufWriter::new(File::create(dir.join("events.jsonl"))?);
    let mut books=0u64;
    let mut trades=0u64;
    let mut acks=(false,false);
    let mut last_book=None;
    let mut max_book_gap=0;
    let mut first_book=None;
    loop {
        let frame=match timeout_at(end,socket.next()).await {
            Err(_)=>break, Ok(None)=>return Err("WebSocket closed during capture".into()),
            Ok(Some(frame))=>frame?,
        };
        let receipt=now_ms()?;
        let msg=match frame {
            Message::Text(s)=>s,
            Message::Ping(_)=>{socket.flush().await?;continue;},
            Message::Close(_)=>return Err("Venue closed capture socket".into()),
            _=>continue,
        };
        let mut event:Value=serde_json::from_str(&msg)?;
        let data=&event["data"];
        match event["channel"].as_str() {
            Some("subscriptionResponse")=>{
                let sub=&data["subscription"];
                if sub["coin"]==coin {match sub["type"].as_str(){Some("l2Book")=>acks.0=true,Some("trades")=>acks.1=true,_=>()}}
                continue
            },
            Some("l2Book")=>{
                if data["coin"]!=coin || data["levels"].as_array().map(Vec::len)!=Some(2){return Err("Mismatched book".into());}
                let t=data["time"].as_u64().ok_or("Book lacks exchange time")?;
                if let Some(prev)=last_book {
                    if t<prev{return Err("Book clock regressed".into());}
                    max_book_gap=max_book_gap.max(t-prev);
                }
                first_book.get_or_insert(t);
                last_book=Some(t);
                books+=1;
            },
            Some("trades")=>{
                let rows=data.as_array().ok_or("Invalid trades packet")?;
                for r in rows {
                    if r["coin"]!=coin || r["time"].as_u64().is_none() || r["tid"].as_u64().is_none() ||
                           !matches!(r["side"].as_str(),Some("A"|"B")) {
                        return Err("Mismatched trade".into());
                    }
                }
                trades+=rows.len() as u64;
            },
            Some("pong")=>continue,
            Some("error")=>return Err(format!("Venue subscription error: {data}").into()),
            _=>return Err("Unrecognized channel".into())
        }
        event["receivedMs"]=json!(receipt);
        serde_json::to_writer(&mut file,&event)?;
        file.write_all(b"\n")?;
        file.flush()?;
    }
    file.flush()?;
    file.get_ref().sync_all()?;
    if books==0 || acks!=(true,true) {return Err("Both subscriptions must acknowledge and at least one book must arrive".into());}
    Ok(json!({"captureStartMs":start,"captureEndMs":now_ms()?,"firstBookMs":first_book,"lastBookMs":last_book,
              "maximumBookGapMs":max_book_gap,"bookMessages":books,"rawTradeRows":trades,"bothSubscriptionsAcknowledged":true}))
}

fn main() -> Result<()> {
    let args:Vec<_>=std::env::args().collect();
    if args.len()!=4 {return Err("Usage: capture OUTCOME_ID|btc-daily SECONDS NEW_DIRECTORY".into());}
    let seconds:u64=args[2].parse()?;
    if !(1..=86400).contains(&seconds){return Err("Choose a positive capture duration of at most one day".into());}
    let dir=PathBuf::from(&args[3]);
    fs::create_dir(&dir)?;
    let mut manifest=json!({"network":"mainnet","selector":args[1],"side":0,"infoUrl":INFO,
            "wsUrl":WS,"requestedSeconds":seconds,"complete":false,"startedMs":now_ms()?});
    save(&dir.join("manifest.json"),&manifest)?;
    let client=reqwest::blocking::Client::builder().timeout(Duration::from_secs(15)).build()?;
    let metadata=client.post(INFO).json(&json!({"type":"outcomeMeta"})).send()?.error_for_status()?.bytes()?;
    fs::write(dir.join("outcomeMeta.json"),&metadata)?;
    let meta=serde_json::from_slice(&metadata)?;
    let id=if args[1]=="btc-daily"{automatic_id(&meta,now_ms()?+seconds*1000)?}else{args[1].parse()?};
    let coin=format!("#{}",id.checked_mul(10).ok_or("Invalid outcome ID")?);
    manifest["outcomeId"]=json!(id);
    manifest["instrument"]=json!(coin);
    manifest["selectedOutcome"]=selected(&meta,id)?.clone();
    manifest["metadataReceivedMs"]=json!(now_ms()?);
    save(&dir.join("manifest.json"),&manifest)?;
    let result=tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(stream(&dir,&coin,seconds));
    match result {
        Ok(value)=>{manifest["coverage"]=value;manifest["complete"]=json!(true);},
        Err(e)=>{manifest["failure"]=json!(e.to_string());save(&dir.join("manifest.json"),&manifest)?;return Err(e);}
    }
    save(&dir.join("manifest.tmp"),&manifest)?;
    fs::rename(dir.join("manifest.tmp"),dir.join("manifest.json"))?;
    println!("{}",manifest);
    Ok(())
}
