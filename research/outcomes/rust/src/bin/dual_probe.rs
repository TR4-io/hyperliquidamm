//! Coverage probe only. Never combine these series into simulated executions.
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{collections::{BTreeMap,BTreeSet},error::Error,fs::{self,File},io::{BufWriter,Write},path::PathBuf,time::{Duration,SystemTime,UNIX_EPOCH}};
use tokio::time::{timeout,timeout_at,Instant};
use tokio_tungstenite::{connect_async_with_config,tungstenite::Message};
type R<T> = Result<T,Box<dyn Error>>;
const URL:&str="wss://api.hyperliquid.xyz/ws";
const ONE:u128=1_000_000_000_000;
fn now()->R<i64>{Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis().try_into()?)}
fn fixed(s:&str)->R<u128>{
    let (a,b)=s.split_once('.').unwrap_or((s,""));
    let b=b.trim_end_matches('0');
    if a.is_empty() || !a.bytes().chain(b.bytes()).all(|x|x.is_ascii_digit()) || b.len()>12{return Err("Bad decimal precision".into());}
    let frac=if b.is_empty(){0}else{b.parse::<u128>()?*10u128.pow(12-b.len() as u32)};
    Ok(a.parse::<u128>()?.checked_mul(ONE).and_then(|v|v.checked_add(frac)).ok_or("Amount overflow")?)
}
#[derive(PartialEq,Eq,Clone)]
struct Trade{px:u128,sz:u128,buy:bool,hash:Option<String>}
type Trades=BTreeMap<(i64,u64),Trade>;
type Key=(i64,u128,u128,bool);
fn trade(v:&Value)->R<((i64,u64),Trade)>{
    let px=fixed(v["px"].as_str().ok_or("Missing price")?)?;
    let sz=fixed(v["sz"].as_str().ok_or("Missing size")?)?;
    if px>ONE||sz==0{return Err("Out-of-range trade".into());}
    Ok(((v["time"].as_i64().ok_or("Missing time")?,v["tid"].as_u64().ok_or("Missing tid")?),
       Trade{px,sz,buy:match v["side"].as_str(){Some("B")=>true,Some("A")=>false,_=>return Err("Missing aggressor side".into())},
             hash:v["hash"].as_str().map(str::to_owned)}))
}
fn insert(map:&mut Trades,k:(i64,u64),v:&Trade)->R<()>{
    if let Some(a)=map.get(&k){if a!=v{return Err("Conflicting same-side trade key".into());}}
    else{map.insert(k,v.clone());}
    Ok(())
}
fn stats(sides:&[Trades;2])->Value{
    let mut groups:BTreeMap<Key,[usize;2]>=BTreeMap::new();
    for (i,side) in sides.iter().enumerate(){for (&(time,_),v) in side{
        let (px,buy)=if i==0{(v.px,v.buy)}else{(ONE-v.px,!v.buy)};
        groups.entry((time,px,v.sz,buy)).or_default()[i]+=1;
    }}
    let(mut unique,mut ambiguous_groups,mut ambiguous_primary,mut ambiguous_dual,mut p_unmatched,mut d_unmatched,mut pair_max)=(0,0,0,0,0,0,0);
    for [a,b] in groups.into_values(){
        pair_max+=a.min(b);
        match (a,b){(1,1)=>unique+=1,(n,0)=>p_unmatched+=n,(0,n)=>d_unmatched+=n,_=>{ambiguous_groups+=1;ambiguous_primary+=a;ambiguous_dual+=b;}}
    }
    let mut exact=0;let mut exact_comp=0;let mut exact_same_hash=0;
    for(k,a)in &sides[0]{if let Some(b)=sides[1].get(k){exact+=1;exact_comp+=usize::from(a.px+b.px==ONE&&a.sz==b.sz&&a.buy!=b.buy);exact_same_hash+=usize::from(a.hash.is_some()&&a.hash==b.hash);}}
    json!({"uniquePrimary":sides[0].len(),"uniqueDual":sides[1].len(),"sameTimeAndTid":exact,
      "sameTimeTidAndComplementaryEconomics":exact_comp,"sameTimeTidAndNonNullHash":exact_same_hash,
      "unambiguousComplementPairs":unique,"ambiguousComplementGroups":ambiguous_groups,"ambiguousPrimaryRows":ambiguous_primary,
      "ambiguousDualRows":ambiguous_dual,"primaryWithNoComplementCandidate":p_unmatched,"dualWithNoComplementCandidate":d_unmatched,
      "maximumPossibleComplementPairs":pair_max})
}
async fn capture(id:u64, seconds:u64,folder:PathBuf)->R<()>{
    let base=id.checked_mul(10).ok_or("Invalid id")?;
    let coins=[format!("#{base}"),format!("#{}",base.checked_add(1).ok_or("Invalid id")?)];
    fs::create_dir(&folder)?;
    let mut out=BufWriter::new(File::create(folder.join("diagnostic-events.jsonl"))?);
    let(mut sock,_)=timeout(Duration::from_secs(20),connect_async_with_config(URL,None,true)).await??;
    let mut ack=BTreeSet::new();let mut cutoff=None;let mut deadline=Instant::now()+Duration::from_secs(20);
    let mut next_ping=Instant::now()+Duration::from_secs(20);
    for coin in &coins{sock.send(Message::Text(json!({"method":"subscribe","subscription":{"type":"trades","coin":coin}}).to_string().into())).await?;}
    let mut first_packet:[Option<usize>;2]=[None,None];let mut packets=0usize;
    let(mut early,mut boundary,mut by_time,mut strict):([Trades;2],[Trades;2],[Trades;2],[Trades;2])=Default::default();
    while Instant::now()<deadline{
        if Instant::now()>=next_ping{sock.send(Message::Text(json!({"method":"ping"}).to_string().into())).await?;next_ping=Instant::now()+Duration::from_secs(20);}
        let Ok(frame)=timeout_at(deadline.min(next_ping),sock.next()).await else{continue;};
        let received=now()?;
        let msg=match frame.ok_or("Socket ended early")??{Message::Text(v)=>v,Message::Ping(_)=>{sock.flush().await?;continue;},Message::Close(_)=>return Err("Socket closed early".into()),_=>continue};
        let event:Value=serde_json::from_str(&msg)?;
        let data=&event["data"];
        match event["channel"].as_str(){
            Some("subscriptionResponse")=>{
                let sub=&data["subscription"];
                if sub["type"]!="trades"{return Err("Unexpected subscription".into());}
                let i=coins.iter().position(|c|sub["coin"]==c.as_str()).ok_or("Wrong ack coin")?;
                ack.insert(i);
                if ack.len()==2&&cutoff.is_none(){cutoff=Some(received);deadline=Instant::now()+Duration::from_secs(seconds);}
            }
            Some("trades")=>{
                packets+=1;
                for v in data.as_array().ok_or("Bad trades frame")?{
                    let i=coins.iter().position(|c|v["coin"]==c.as_str()).ok_or("Wrong trade coin")?;
                    let first=*first_packet[i].get_or_insert(packets)==packets;
                    let(k,t)=trade(v)?;
                    if first{insert(&mut boundary[i],k,&t)?;}
                    if cutoff.is_some_and(|c|k.0>=c){insert(&mut by_time[i],k,&t)?;if !first{insert(&mut strict[i],k,&t)?;}}
                    else{insert(&mut early[i],k,&t)?;}
                }
            },
            Some("pong")=>(),
            _=>return Err(format!("Unexpected response: {event}").into())
        }
        serde_json::to_writer(&mut out,&json!({"receivedMs":received,"event":event}))?;
        out.write_all(b"\n")?;
    }
    if cutoff.is_none(){return Err("Did not receive both acknowledgements".into());}
    out.flush()?;out.get_ref().sync_all()?;
    let summary=json!({"outcomeId":id,"coins":coins,"url":URL,"captureStartAfterBothAckMs":cutoff,"captureEndMs":now()?,
        "tradeMessages":packets,"earlyOrPreAcknowledgement":stats(&early),"firstNonemptyPacketsAllTimes":stats(&boundary),
        "postAcknowledgementByExchangeTime":stats(&by_time),"postAcknowledgementExcludingFirstNonemptyPacketEachSide":stats(&strict)});
    fs::write(folder.join("diagnostic-summary.json"),serde_json::to_vec_pretty(&summary)?)?;
    println!("{summary}");Ok(())
}
fn main()->R<()>{
    let a:Vec<_>=std::env::args().collect();if a.len()!=4{return Err("Usage: dual_probe OUTCOME_ID SECONDS NEW_DIRECTORY".into());}
    let id=a[1].parse()?;let seconds=a[2].parse()?;if !(1..=3600).contains(&seconds){return Err("Expected 1–3600 seconds".into());}
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(capture(id,seconds,PathBuf::from(&a[3])))
}
