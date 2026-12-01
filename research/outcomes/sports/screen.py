"""Predeclared public-book feasibility screen for standalone pregame sports contracts."""
import concurrent.futures
import datetime as dt
import json
import pathlib
import sys
import time
import urllib.request
from decimal import Decimal

ROOT = pathlib.Path(sys.argv[1])
ROOT.mkdir(parents=True,exist_ok=True)

def info(payload):
    data=json.dumps(payload).encode()
    req=urllib.request.Request("https://api.hyperliquid.xyz/info",data=data,headers={"Content-Type":"application/json"})
    with urllib.request.urlopen(req,timeout=15) as response:
        return json.load(response)

def parse_utc(value):
    return dt.datetime.strptime(value,"%Y%m%d-%H%M").replace(tzinfo=dt.timezone.utc)

def save(name,obj):
    (ROOT/name).write_text(json.dumps(obj,indent=2)+"\n")

now=dt.datetime.now(dt.timezone.utc)
meta=info({"type":"outcomeMeta"})
templates=info({"type":"outcomeTemplates"})
save("active.json",meta)
save("templates.json",templates)
terms=[t for t in templates if t.get("id")=="sportsContestWinner"]
print("TERMS",json.dumps(terms))
eligible=[]
for m in meta["outcomes"]:
    if m["name"]!="template:sportsContestWinner" or m.get("quoteToken")!="USDC":
        continue
    spec=dict(x.split(":",1) for x in m["description"].split("|") if ":" in x)
    if spec.get("competition")!="NBA" or spec.get("contestType")!="Match" or spec.get("officialSource")!="nba.com" or "including overtime" not in spec.get("competitionScope","").lower() and "including overtime" not in spec.get("contestTypeDetails","").lower() and "including overtime" not in m["description"].lower():
        continue
    start=parse_utc(spec["scheduledStart"])
    if now+dt.timedelta(minutes=35)<start and parse_utc(spec["resolutionDeadline"])>start:
        eligible.append((start,m["outcome"],m,spec))
eligible.sort(key=lambda r:(r[0],r[1]))
results=[]
for start,i,m,spec in eligible[:16]:
    coin="#"+str(i*10)
    try:
        book=info({"type":"l2Book","coin":coin})
        if book.get("coin")!=coin: raise ValueError("unexpected symbol")
        save(f"book-{i}.json",book)
        bids,asks=book["levels"]
        b,a=Decimal(bids[0]["px"]),Decimal(asks[0]["px"])
        size=min(Decimal(bids[0]["sz"]),Decimal(asks[0]["sz"]))
        age=int(time.time()*1000)-book["time"]
        valid=0<b<a<1 and 0<=age<=30000
        result={"id":i,"name":spec["participantA"]+" vs "+spec["participantB"],"start":start.isoformat(),"bid":str(b),"ask":str(a),"spread":str(a-b),"bothDepth":str(size),"bookAgeMs":age,"valid":valid,"venue":m.get("venue")}
    except Exception as e:
        result={"id":i,"valid":False,"reason":str(e)[:160]}
    results.append(result)
    time.sleep(.15)
valid=[r for r in results if r["valid"] and Decimal(r["bothDepth"])>=50]
valid.sort(key=lambda r:(Decimal(r["spread"]),r["start"],r["id"]))
summary={"asOf":now.isoformat(),"listed":len(meta["outcomes"]),"eligiblePregameNBA":len(eligible),"checked":len(results),"books":results,"selected":valid[0] if valid else None}
save("screen.json",summary)
print("SCREEN",json.dumps(summary))
