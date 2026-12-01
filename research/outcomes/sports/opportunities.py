"""Fixed non-overlapping pregame quote opportunity diagnostic. No inventory or P&L."""
import json,sys
from bisect import bisect_right
from collections import Counter
from decimal import Decimal as D
from pathlib import Path

STEP=10000
FRESH=10000
GRACE=2000
CLIP=D("50")

def read(directory):
    m=json.loads((directory/"manifest.json").read_text())
    assert m["complete"] is True
    coin=m["instrument"]; mirror="#"+str(int(coin[1:])+1)
    start=m["coverage"]["captureStartMs"]; end=start+m["requestedSeconds"]*1000
    books=[]; trades={}; last=-1
    for line in (directory/"events.jsonl").read_text().splitlines():
        e=json.loads(line); r=e["receivedMs"]; d=e["data"]
        if r<last: raise ValueError("regressive receipt time")
        last=r
        if e["channel"]=="l2Book":
            if d["coin"]==mirror: continue
            if d["coin"]!=coin: raise ValueError("unexpected coin")
            lv=d["levels"]; b=D(lv[0][0]["px"]) if lv[0] else None; a=D(lv[1][0]["px"]) if lv[1] else None
            if b is not None and a is not None and not 0<b<a<1: raise ValueError("invalid two-sided book")
            if books and d["time"]<books[-1][1]: raise ValueError("regressive book")
            books.append((r,d["time"],b,a))
        elif e["channel"]=="trades":
            for t in d:
                if t["coin"]==mirror: continue
                if t["coin"]!=coin or t["side"] not in ("A","B"): raise ValueError("unexpected print")
                k=(t["time"],t["tid"]); fields=(t["side"],D(t["px"]),D(t["sz"]))
                if k in trades and trades[k][1:]!=fields: raise ValueError("inconsistent duplicate")
                trades.setdefault(k,(r,*fields))
    return coin,start,end,books,[(ts,r,s,p,q) for (ts,_),(r,s,p,q) in trades.items()]

def study(start,end,books,trades,delay,factor,pad):
    times=[b[0] for b in books]; result={}
    def book(t):
        i=bisect_right(times,t)-1
        if i<0: return None
        b=books[i];return b if b[2] is not None and b[3] is not None and 0<=t-b[1]<=FRESH else None
    for side,idx,opp in (("bid",2,"A"),("ask",3,"B")):
        counts=Counter(); ages=[]; bounds=[0,2000,5000]; at_risk=[0]*3; hits=[0]*3
        for t in range(start,end,STEP):
            counts["scheduled"]+=1; act=t+delay; stop=t+STEP
            if stop+GRACE>end:
                counts["rightCensored"]+=1;continue
            q=book(t)
            if q is None: counts["noFreshDecisionBook"]+=1;continue
            px=q[idx]+(-pad if side=="bid" else pad)
            if not 0<px<1 or px*CLIP<10:
                counts["outsidePriceOrMinimum"]+=1;continue
            arrival=book(act)
            if arrival is None: counts["noFreshActivationBook"]+=1;continue
            if (px>=arrival[3] if side=="bid" else px<=arrival[2]):
                counts["crossAtActivation"]+=1;continue
            counts["activated"]+=1
            bad=False; prev=act
            for b in books[bisect_right(times,act):bisect_right(times,stop)]:
                if book(b[0]-1) is None or b[2] is None or b[3] is None or not 0<=b[0]-b[1]<=FRESH: bad=True;break
                prev=b[0]
            if bad or book(stop-1) is None:
                counts["gapCensored"]+=1;continue
            candidates=[]
            for ts,r,s,p,z in trades:
                if s!=opp or not act<ts<stop or r>=end: continue
                if not (p<px if side=="bid" else p>px):continue
                if z<CLIP*factor: continue
                candidates.append((r,ts))
            if any(r<ts or r>=stop for r,ts in candidates):
                counts["printTimingCensored"]+=1;continue
            counts["evaluableActivated"]+=1
            age=None
            if candidates:
                r,ts=min(candidates);age=ts-act;ages.append(age);counts["strictThroughProxy"]+=1
            else: counts["noObservedThrough"]+=1
            for i,lo in enumerate(bounds):
                if age is None or age>=lo: at_risk[i]+=1
                if age is not None and lo<=age<([2000,5000,STEP-delay][i]): hits[i]+=1
        result[side]={"counts":dict(counts),"proxyAgeMs":sorted(ages),"ageBinsLowerMs":bounds,"atRisk":at_risk,"proxyFirstHits":hits}
    return result

def main():
    coin,start,end,books,trades=read(Path(sys.argv[1]))
    scenarios={}
    for name,delay,factor,pad in (("touch",500,1,D(0)),("oneCentWider",500,1,D("0.01")),("delay1500Size2x",1500,2,D(0))):
        scenarios[name]=study(start,end,books,trades,delay,factor,pad)
    print(json.dumps({"instrument":coin,"startMs":start,"endMs":end,"primaryBooks":len(books),"primaryUniquePrints":len(trades),
                      "clipShares":50,"cutoffGraceMs":GRACE,"quotePeriodMs":STEP,"scenarios":scenarios},sort_keys=True))
if __name__=="__main__": main()
