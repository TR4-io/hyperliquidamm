//! Bind paper sports replay to the captured venue rules and side, before looking at trades.
use chrono::NaiveDateTime;
use serde_json::{json,Value};
use std::{collections::BTreeMap,fs::File,path::Path};

type Result<T> = std::result::Result<T,String>;
const PREGAME_MARGIN:i64=15*60*1000;

pub struct Sport {
    pub coin:String,
    pub kickoff:i64,
    pub cutoff:i64,
    pub deadline:i64,
    pub capture_start:i64,
    pub metadata_ms:i64,
    pub details:Value,
}

fn read(path:&Path)->Result<Value>{
    serde_json::from_reader(File::open(path).map_err(|e|format!("{}: {e}",path.display()))?)
        .map_err(|e|format!("{}: {e}",path.display()))
}
fn has_record(v:&Value, exact:&Value)->bool {
    if v==exact {return true}
    match v {Value::Array(a)=>a.iter().any(|x|has_record(x,exact)),Value::Object(o)=>o.values().any(|x|has_record(x,exact)),_=>false}
}
fn field<'a>(v:&'a Value,key:&str)->Result<&'a str>{
    v[key].as_str().filter(|s|!s.trim().is_empty()).ok_or_else(||format!("missing sports field {key}"))
}
fn millis(text:&str)->Result<i64>{
    NaiveDateTime::parse_from_str(text,"%Y%m%d-%H%M").map(|v|v.and_utc().timestamp_millis()).map_err(|e|format!("invalid sports UTC datetime: {e}"))
}
fn verify(m:&Value,raw:&Value,templates:&Value)->Result<Sport>{
    let selected=&m["selectedOutcome"]; let mapped=&m["sports"];
    let template=&mapped["selectedTemplate"];
    if m["complete"]!=true || m["network"]!="mainnet" || m["side"]!=0 ||
        m["coverage"]["bothSubscriptionsAcknowledged"]!=true ||
        !has_record(raw,selected) || !template.is_object() || !has_record(templates,template) {
        return Err("missing complete official market/template evidence for side zero".into())
    }
    if template["id"]!="sportsContestWinner" || mapped["templateId"]!="sportsContestWinner" ||
       !field(template,"description")?.contains("resolves to 0.5") {
        return Err("unsupported sport template or undocumented half-payout rules".into())
    }
    let role=template.pointer("/role/standaloneOutcome/sideNames").and_then(Value::as_array)
        .filter(|v|v.len()==2).ok_or("unverified standalone outcome sides")?;
    let id=selected["outcome"].as_u64().ok_or("missing outcome id")?;
    let coin=format!("#{}",id.checked_mul(10).ok_or("outcome id overflow")?);
    if m["outcomeId"]!=id || m["instrument"]!=coin || selected["name"]!="template:sportsContestWinner" {
        return Err("wrong token or unsupported contract template".into())
    }
    let spec=field(selected,"description")?;
    let mut d=BTreeMap::new();
    for entry in spec.split('|'){
        let (k,v)=entry.split_once(':').ok_or("malformed description")?;
        if k.is_empty()||v.is_empty()||d.insert(k,v).is_some(){return Err("ambiguous description".into())}
    }
    let get=|key:&str|d.get(key).copied().ok_or_else(||format!("missing contract field {key}"));
    let short=[get("shortNameA")?,get("shortNameB")?];
    let names=[get("participantA")?,get("participantB")?];
    if short[0]==short[1]||names[0]==names[1]||get("contestType")?!="Match"{return Err("ambiguous matchup".into())}
    if selected["quoteToken"]!="USDC"||mapped["quoteToken"]!="USDC"{return Err("expected captured USDC collateral".into())}
    for k in ["participantA","participantB","shortNameA","shortNameB","sport","competition","officialSource","countedPlay"] {
        if field(mapped,k)?!=get(k)?{return Err(format!("sports metadata mismatch for {k}"))}
    }
    let sides=selected["sideSpecs"].as_array().filter(|s|s.len()==2).ok_or("not a binary contest")?;
    let mut idx=[0usize;2];
    for i in 0..2 {
        let actual=field(&sides[i],"name")?;
        idx[i]=if actual=="template:{shortNameA}"||actual==short[0]{0}
               else if actual=="template:{shortNameB}"||actual==short[1]{1}
               else {return Err("unresolved outcome label".into())};
        let official_role=if idx[i]==0 {"{shortNameA}"}else{"{shortNameB}"};
        if role[i]!=official_role {return Err("template role and selected side disagree".into())}
        if field(mapped,&format!("side{i}Participant"))?!=names[idx[i]]||field(mapped,&format!("side{i}Label"))?!=short[idx[i]]{
            return Err("outcome label orientation disagrees with venue sideSpecs".into())
        }
    }
    if idx[0]==idx[1]{return Err("duplicate outcome side".into())}
    let kickoff=millis(get("scheduledStart")?)?;
    let deadline=millis(get("resolutionDeadline")?)?;
    if mapped["scheduledStartMs"]!=kickoff || mapped["quoteCutoffMs"]!=kickoff ||
       mapped["resolutionDeadlineMs"]!=deadline || deadline<=kickoff{return Err("inconsistent sports schedule".into())}
    let cutoff=kickoff-PREGAME_MARGIN;
    let capture_start=m["coverage"]["captureStartMs"].as_i64().ok_or("missing capture start")?;
    let received=m["metadataReceivedMs"].as_i64().ok_or("missing metadata timestamp")?;
    if received>capture_start || capture_start>=cutoff {return Err("no scheduled pregame window after metadata discovery".into())}
    Ok(Sport{coin,kickoff,cutoff,deadline,capture_start,metadata_ms:received,details:json!({
        "sport":get("sport")?,"competition":get("competition")?,"sideZero":names[idx[0]],"sideOne":names[idx[1]],
        "sideZeroLabel":short[idx[0]],"sideOneLabel":short[idx[1]],"quoteToken":"USDC",
        "officialResultSource":get("officialSource")?,"countedPlay":get("countedPlay")?,
        "scheduledState":"pregame according to recorded official venue schedule",
        "liveEventStateIndependentlyVerified":false,"thresholdMinutesBeforeKickoff":15,
        "actualSettlementObserved":false,"promotionEligible":false,
        "settlementEvidence":"Archived template identifies the resolution rules. Cancellation, postponement, deadlines and special settlement may alter payouts. Endpoint wealths are scenarios; no hypothetical settlement enters P&L."
    })})
}
pub fn from_capture(events:&str)->Result<Sport>{
    let e=Path::new(events);
    let m=read(&e.with_file_name("manifest.json"))?;
    verify(&m,&read(&e.with_file_name("outcomeMeta.json"))?,&read(&e.with_file_name("outcomeTemplates.json"))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evidence()->(Value,Value,Value){
        let kickoff=millis("20261205-0000").unwrap();
        let desc="competition:NBA|contestType:Match|countedPlay:the full game including overtime|officialSource:nba.com|participantA:Team A|participantB:Team B|shortNameA:AAA|shortNameB:BBB|resolutionDeadline:20270205-0000|scheduledStart:20261205-0000|sport:Basketball";
        let outcome=json!({"name":"template:sportsContestWinner","outcome":1,"quoteToken":"USDC",
            "description":desc,"sideSpecs":[{"name":"template:{shortNameA}"},{"name":"template:{shortNameB}"}]});
        let template=json!({"id":"sportsContestWinner","description":"This market resolves to 0.5 for a draw.",
            "role":{"standaloneOutcome":{"sideNames":["{shortNameA}","{shortNameB}"]}}});
        let m=json!({"network":"mainnet","complete":true,"side":0,"outcomeId":1,"instrument":"#10","metadataReceivedMs":kickoff-2_100_001,
            "coverage":{"bothSubscriptionsAcknowledged":true,"captureStartMs":kickoff-2_100_000},
            "selectedOutcome":outcome,"sports":{"selectedTemplate":template,"templateId":"sportsContestWinner",
            "scheduledStartMs":kickoff,"quoteCutoffMs":kickoff,"resolutionDeadlineMs":millis("20270205-0000").unwrap(),
            "quoteToken":"USDC","participantA":"Team A","participantB":"Team B","side0Participant":"Team A","side1Participant":"Team B",
            "shortNameA":"AAA","shortNameB":"BBB","side0Label":"AAA","side1Label":"BBB","sport":"Basketball","competition":"NBA",
            "officialSource":"nba.com","countedPlay":"the full game including overtime"}});
        (m,json!({"outcomes":[outcome]}),json!([template]))
    }
    #[test]
    fn verified_market_is_bound_to_role_and_both_raw_sources(){
        let (mut m,r,t)=evidence();
        let s=verify(&m,&r,&t).unwrap();
        assert_eq!(s.coin,"#10");assert_eq!(s.kickoff-s.cutoff,900_000);
        m["sports"]["side0Label"]=json!("BBB");assert!(verify(&m,&r,&t).is_err());
        let (m,_,_)=evidence();assert!(verify(&m,&json!({}),&t).is_err());assert!(verify(&m,&r,&json!([])).is_err());
    }
    #[test]
    fn cutoff_and_wrong_template_rejected(){
        let (mut m,r,t)=evidence();
        let kickoff=m["sports"]["scheduledStartMs"].as_i64().unwrap();
        m["coverage"]["captureStartMs"]=json!(kickoff-899_999);assert!(verify(&m,&r,&t).is_err());
        let(mut m,r,_)=evidence();m["sports"]["selectedTemplate"]["role"]["standaloneOutcome"]["sideNames"]=json!(["{shortNameB}","{shortNameA}"]);
        let ts=json!([m["sports"]["selectedTemplate"].clone()]);assert!(verify(&m,&r,&ts).is_err());
    }
}
