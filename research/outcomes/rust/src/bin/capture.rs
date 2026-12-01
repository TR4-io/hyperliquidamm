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
const SPORTS_TEMPLATE: &str = "sportsContestWinner";

fn official_template(templates: &Value) -> Result<&Value> {
    let rows = templates.as_array().ok_or("Expected outcomeTemplates array")?;
    let mut matches = rows.iter().filter(|r| r["id"] == SPORTS_TEMPLATE);
    let spec = matches.next().ok_or("Missing sportsContestWinner template")?;
    if matches.next().is_some() || spec["description"].as_str().is_none_or(|s| s.is_empty()) {
        return Err("Missing or ambiguous sports resolution terms".into());
    }
    if spec.pointer("/role/standaloneOutcome/sideNames").and_then(Value::as_array).map(Vec::len) != Some(2) {
        return Err("Expected standalone sports template with two side names".into());
    }
    Ok(spec)
}

fn utc_ms(raw: &str) -> Result<u64> {
    let d = NaiveDateTime::parse_from_str(raw,"%Y%m%d-%H%M")?;
    if d.format("%Y%m%d-%H%M").to_string() != raw {return Err("Noncanonical UTC sports timestamp".into());}
    Ok(d.and_utc().timestamp_millis().try_into()?)
}

fn questions_children(meta: &Value) -> Result<std::collections::BTreeSet<u64>> {
    let mut ids = std::collections::BTreeSet::new();
    for q in meta["questions"].as_array().ok_or("Missing official question membership")? {
        ids.insert(q["fallbackOutcome"].as_u64().ok_or("Invalid question fallback ID")?);
        for id in q["namedOutcomes"].as_array().ok_or("Missing named outcome IDs")? {
            ids.insert(id.as_u64().ok_or("Invalid question outcome ID")?);
        }
    }
    Ok(ids)
}

fn sports_spec(item: &Value, template: &Value) -> Result<Value> {
    let description = item["description"].as_str().ok_or("Missing sports description")?;
    let mut f = std::collections::BTreeMap::new();
    for pair in description.split('|') {
        let (k,v) = pair.split_once(':').ok_or("Malformed sports description")?;
        if k.is_empty() || v.trim().is_empty() || f.insert(k,v).is_some() {return Err("Ambiguous sports description".into());}
    }
    let get = |k| f.get(k).copied().ok_or("Missing sports metadata field");
    if item["name"] != "template:sportsContestWinner" || item["quoteToken"] != "USDC" || item["venue"] != "out"
        || get("competition")? != "NBA" || get("sport")? != "Basketball" || get("contestType")? != "Match"
        || get("stage")? != "Regular Season" || !matches!(get("officialSource")?, "nba.com" | "www.nba.com")
        || get("countedPlay")? != "the full game including overtime" {
        return Err("Outside the verified NBA regular-season market class".into());
    }
    let teams = [get("participantA")?, get("participantB")?];
    let names = [get("shortNameA")?, get("shortNameB")?];
    if teams[0] == teams[1] || names[0] == names[1] {return Err("Indistinguishable participants".into());}
    let sides = item["sideSpecs"].as_array().ok_or("Missing sports sides")?;
    if sides.len() != 2 {return Err("Expected two sports sides".into());}
    let role = template.pointer("/role/standaloneOutcome/sideNames").and_then(Value::as_array).ok_or("Unverified standalone role")?;
    if role.len() != 2 {return Err("Expected two official role side names".into());}
    let map = |label: &str| -> Result<usize> {
        let raw = label.strip_prefix("template:").unwrap_or(label);
        let a = raw == "{shortNameA}" || raw == "{participantA}" || raw == names[0] || raw == teams[0];
        let b = raw == "{shortNameB}" || raw == "{participantB}" || raw == names[1] || raw == teams[1];
        match (a,b) {(true,false) => Ok(0), (false,true) => Ok(1), _ => Err("Unverified sports side mapping".into())}
    };
    let mut which = [0usize; 2];
    for (i,side) in sides.iter().enumerate() {
        which[i]=map(side["name"].as_str().ok_or("Missing sports side label")?)?;
        if which[i]!=map(role[i].as_str().ok_or("Invalid template side label")?)? {
            return Err("Outcome side disagrees with official template role".into());
        }
    }
    if which[0] == which[1] {return Err("Duplicate mapped sports side".into());}
    let start = utc_ms(get("scheduledStart")?)?;
    let deadline = utc_ms(get("resolutionDeadline")?)?;
    if deadline <= start {return Err("Resolution deadline must follow game start".into());}
    Ok(json!({"templateId":SPORTS_TEMPLATE,"selectedTemplate":template,"competition":get("competition")?,
        "sport":get("sport")?,"officialSource":get("officialSource")?,"countedPlay":get("countedPlay")?,
        "participantA":teams[0],"participantB":teams[1],"shortNameA":names[0],"shortNameB":names[1],
        "side0Participant":teams[which[0]],"side1Participant":teams[which[1]],"side0Label":names[which[0]],"side1Label":names[which[1]],
        "quoteToken":"USDC","scheduledStartMs":start,"quoteCutoffMs":start,"resolutionDeadlineMs":deadline}))
}

// A numeric selector goes through the same sport, identity, collateral and pregame checks.
fn select_sports<'a>(meta: &'a Value, template: &Value, pinned: Option<u64>, now: u64, seconds: u64) -> Result<(&'a Value, Value)> {
    let children = questions_children(meta)?;
    let min_start = now.checked_add(2_100_000_u64.max(seconds.checked_mul(1000).and_then(|v|v.checked_add(30_000)).ok_or("Duration overflow")?)).ok_or("Timestamp overflow")?;
    let mut seen = std::collections::BTreeSet::new();
    let mut eligible = Vec::new();
    for item in meta["outcomes"].as_array().ok_or("Missing outcome list")? {
        let id=item["outcome"].as_u64().ok_or("Invalid outcome ID")?;
        if !seen.insert(id) {return Err("Duplicate outcome ID".into());}
        if item["name"] != "template:sportsContestWinner" {continue;}
        if pinned.is_some_and(|x|x!=id) || children.contains(&id) {continue;}
        let Ok(spec) = sports_spec(item,template) else {continue;};
        let time = spec["scheduledStartMs"].as_u64().ok_or("Invalid start")?;
        if time > min_start {eligible.push((time,id,item,spec));}
    }
    eligible.sort_by_key(|v|(v.0,v.1));
    eligible.into_iter().next().map(|(_,_,item,spec)|(item,spec)).ok_or_else(||"No eligible standalone NBA contract covers the full pregame window".into())
}

async fn stream(dir: &Path, coin: &str, seconds: u64, cutoff: u64) -> Result<Value> {
    let (mut socket,_)=timeout(Duration::from_secs(20),connect_async_with_config(WS,None,true)).await??;
    for channel in ["l2Book","trades"] {
        let command=json!({"method":"subscribe","subscription":{"type":channel,"coin":coin}});
        socket.send(Message::Text(command.to_string().into())).await?;
    }
    let start=now_ms()?;
    if start+seconds*1000 >= cutoff {return Err("Handshake left insufficient pregame coverage".into());}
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
    if args.len()!=4 {return Err("Usage: capture nba-pregame|OUTCOME_ID SECONDS NEW_DIRECTORY".into());}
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
    manifest["metadataReceivedMs"]=json!(now_ms()?);
    let meta=serde_json::from_slice(&metadata)?;
    let raw_templates=client.post(INFO).json(&json!({"type":"outcomeTemplates"})).send()?.error_for_status()?.bytes()?;
    fs::write(dir.join("outcomeTemplates.json"),&raw_templates)?;
    let templates:Value=serde_json::from_slice(&raw_templates)?;
    let template=official_template(&templates)?;
    let pinned=if args[1]=="nba-pregame"{None}else{Some(args[1].parse()?)};
    let (contract,sports)=select_sports(&meta,template,pinned,now_ms()?,seconds)?;
    let id=contract["outcome"].as_u64().ok_or("Invalid outcome ID")?;
    let cutoff=sports["quoteCutoffMs"].as_u64().ok_or("Invalid sports cutoff")?;
    let coin=format!("#{}",id.checked_mul(10).ok_or("Invalid outcome ID")?);
    manifest["outcomeId"]=json!(id);
    manifest["instrument"]=json!(coin);
    manifest["selectedOutcome"]=contract.clone();
    manifest["sports"]=sports;
    save(&dir.join("manifest.json"),&manifest)?;
    let result=tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(stream(&dir,&coin,seconds,cutoff));
    match result {
        Ok(value)=>{manifest["coverage"]=value;manifest["complete"]=json!(true);},
        Err(e)=>{manifest["failure"]=json!(e.to_string());save(&dir.join("manifest.json"),&manifest)?;return Err(e);}
    }
    save(&dir.join("manifest.tmp"),&manifest)?;
    fs::rename(dir.join("manifest.tmp"),dir.join("manifest.json"))?;
    println!("{}",manifest);
    Ok(())
}

#[cfg(test)]
mod sports_tests {
    use super::*;
    fn item(id:u64)->Value {
        // Actual outcome 54724 as published in the official Dec 1 outcomeMeta response.
        json!({"outcome":id,"name":"template:sportsContestWinner",
            "description":"competition:NBA|contestType:Match|countedPlay:the full game including overtime|officialSource:nba.com|participantA:Atlanta Hawks|participantB:Philadelphia 76ers|resolutionDeadline:20270305-0000|scheduledStart:20261205-0000|season:2026/27|shortNameA:ATL|shortNameB:PHI|sport:Basketball|stage:Regular Season",
            "sideSpecs":[{"name":"template:{shortNameA}"},{"name":"template:{shortNameB}"}],"quoteToken":"USDC","venue":"out","deployerFeeScale":"1.0"})
    }
    fn rule()->Value{json!({"id":"sportsContestWinner","role":{"standaloneOutcome":{"sideNames":["{shortNameA}","{shortNameB}"]}},"description":"Synthetic terms; sideNames follow observed official role."})}
    #[test] fn selects_earliest_then_id_and_preserves_orientation(){
        let mut flipped=item(8);flipped["sideSpecs"].as_array_mut().unwrap().reverse();
        let m=json!({"outcomes":[item(9),flipped],"questions":[]});
        assert!(select_sports(&m,&rule(),Some(8),0,600).is_err());
        let mut role=rule();role["role"]["standaloneOutcome"]["sideNames"].as_array_mut().unwrap().reverse();
        let (c,s)=select_sports(&m,&role,None,0,600).unwrap();
        assert_eq!(c["outcome"],8);assert_eq!(s["side0Participant"],"Philadelphia 76ers");assert_eq!(s["side1Label"],"ATL");
        assert_eq!(s["quoteCutoffMs"],utc_ms("20261205-0000").unwrap());
        assert_ne!(s["quoteCutoffMs"],s["resolutionDeadlineMs"]);
    }
    #[test] fn rejects_fallback_generic_sides_wrong_collateral_and_insufficient_lead(){
        let t=rule();
        let mut wrong=item(1);wrong["quoteToken"]=json!("USDH");
        let mut generic=item(2);generic["sideSpecs"]=json!([{"name":"Yes"},{"name":"No"}]);
        let mut malformed=item(3);malformed["description"]=json!(format!("{}|scheduledStart:20261206-0000",malformed["description"].as_str().unwrap()));
        let m=json!({"outcomes":[wrong,generic,malformed,item(4),item(5),item(6)],"questions":[{"namedOutcomes":[5],"fallbackOutcome":4}]});
        for id in 1..=5 {assert!(select_sports(&m,&t,Some(id),0,60).is_err());}
        let start=utc_ms("20261205-0000").unwrap();
        assert!(select_sports(&m,&t,Some(6),start-2_100_000,60).is_err());
        assert!(select_sports(&m,&t,None,start+1,60).is_err());
        assert!(official_template(&json!([t.clone(),t])).is_err());
    }
}
