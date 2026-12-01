"""Observed at-risk time before the first censor, using the same frozen touch opportunities."""
import json,sys
from bisect import bisect_right
from collections import Counter
from pathlib import Path
from opportunities import read, D, STEP, FRESH, GRACE, CLIP

def exposure(start,end,books,trades,delay=500):
    stamps=[b[0] for b in books]
    def known(t):
        i=bisect_right(stamps,t)-1
        if i<0: return None
        b=books[i]
        return b if b[2] is not None and b[3] is not None and 0<=t-b[1]<=FRESH else None
    out={}
    for side,i,aggressor in (("bid",2,"A"),("ask",3,"B")):
        reasons=Counter(); risk=[0,0,0]; hits=[0,0,0]; spells=[]
        for t in range(start,end,STEP):
            at=t+delay; stop=t+STEP
            if stop+GRACE>end: continue
            q=known(t); a=known(at)
            if not q or not a: continue
            px=q[i]
            if not 0<px<1 or px*CLIP<10 or (px>=a[3] if side=="bid" else px<=a[2]): continue
            until=stop; reason="full_no_hit"; current=a
            for nxt in books[bisect_right(stamps,at):bisect_right(stamps,stop)]:
                stale=current[1]+FRESH+1
                if stale<nxt[0]:
                    until=stale;reason="stale_book";break
                if nxt[2] is None or nxt[3] is None or not 0<=nxt[0]-nxt[1]<=FRESH:
                    until=nxt[0];reason="invalid_book";break
                current=nxt
            if current[1]+FRESH+1<until:
                until=current[1]+FRESH+1;reason="stale_book"
            candidates=[]
            for ts,r,s,p,z in trades:
                if s!=aggressor or not at<ts<until or z<CLIP or r>=end:continue
                if not (p<px if side=="bid" else p>px): continue
                candidates.append((r,ts))
            # A through timestamp preceding a censor but reported later makes its prefix ambiguous.
            for r,ts in candidates:
                if ts<until and (r<ts or r>=until):
                    until=ts;reason="ambiguous_print"
            observed=sorted(r for r,ts in candidates if at<ts<=r<until)
            if observed:until=observed[0];reason="observed_through"
            age=until-at
            if age<0:raise ValueError("negative exposure")
            reasons[reason]+=1
            for j,(lower,upper) in enumerate(((0,2000),(2000,5000),(5000,STEP-delay))):
                risk[j]+=max(0,min(age,upper)-lower)
                if reason=="observed_through" and lower<=age<upper: hits[j]+=1
            spells.append({"decisionMs":t,"liveMs":age,"ending":reason})
        out[side]={"activated":len(spells),"exposureMs":sum(risk),"binExposureMs":risk,
                   "binObservedHits":hits,"endReasons":dict(reasons),"spells":spells}
    return out
if __name__=="__main__":
    coin,start,end,books,trades=read(Path(sys.argv[1]))
    print(json.dumps({"coin":coin,"activationDelayMs":500,"binLowerMs":[0,2000,5000],
                      "touch":exposure(start,end,books,trades)},sort_keys=True))
