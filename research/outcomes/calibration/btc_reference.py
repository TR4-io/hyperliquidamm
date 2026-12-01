"""Fixed BTC last-trade proxy for settlement, independent of outcome candles and fills."""
import argparse
import hashlib
import json
import math
import statistics
import urllib.error
from datetime import datetime, timezone
from pathlib import Path

from score import Archive, URL

HOUR = 3_600_000
N_RETURNS = 48
PLANNED = list(range(64, 96))


def verified_spec(directory, oid, checks):
    path = "responses/settled-" + str(oid) + ".json"
    envelope = json.loads((directory / path).read_text())
    assert envelope["request"] == {"type":"settledOutcome", "outcome":oid} and envelope["url"] == URL
    assert hashlib.sha256(envelope["raw"].encode()).hexdigest() == envelope["sha256"] == checks[path]
    return json.loads(envelope["raw"])


def probability(bars, cutoff, strike):
    if not isinstance(bars,list) or not math.isfinite(strike) or strike <= 0:
        raise ValueError("Invalid input")
    starts = list(range(cutoff-(N_RETURNS+1)*HOUR, cutoff, HOUR))
    required = set(starts)
    prices = {}
    for c in bars:
        t = c["t"]
        if t not in required:
            continue
        if c["s"] != "BTC" or c["i"] != "1h" or c["T"] != t+HOUR-1 or c["T"] >= cutoff:
            raise ValueError("Mismatched candle")
        if int(c["n"]) <= 0 or not math.isfinite(float(c["v"])) or float(c["v"]) <= 0:
            continue
        px = float(c["c"])
        if not math.isfinite(px) or px <= 0:
            raise ValueError("Invalid close")
        if t in prices and prices[t] != px:
            raise ValueError("Conflicting hourly closes")
        prices[t] = px
    if len(prices) != len(starts):
        return {"status":"incomplete_hourly_history","usableHours":len(prices),"requiredHours":len(starts)}
    closes = [prices[t] for t in starts]
    returns = [math.log(b/a) for a,b in zip(closes,closes[1:])]
    sigma = statistics.stdev(returns)
    if sigma == 0:
        return {"status":"zero_volatility"}
    z = (math.log(closes[-1]/strike)-0.5*sigma**2)/sigma
    return {"status":"scored","pYes":0.5*math.erfc(-z/math.sqrt(2)),
            "btcCloseProxy":closes[-1],"hourlySigma":sigma,
            "lastCandleEndMs":starts[-1]+HOUR-1,"returnCount":len(returns)}


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--settlements",type=Path,required=True)
    ap.add_argument("--out",type=Path,required=True)
    args=ap.parse_args()
    original=json.loads((args.settlements/"summary.json").read_text())
    if original["plannedIds"]!=PLANNED or [r["outcome"] for r in original["rows"]] != PLANNED:
        raise ValueError("Expected complete frozen ID frame 64 through 95")
    checks={r["path"]:r["sha256"] for r in original["requests"]}
    archive=Archive(args.out)
    rows=[]
    for oid in PLANNED:
        s=verified_spec(args.settlements,oid,checks)
        if s is None:
            rows.append({"outcome":oid,"status":"unsettled"});continue
        spec=s["spec"]
        fields=dict(part.split(":",1) for part in spec["description"].split("|") if ":" in part)
        if spec["outcome"]!=oid:
            raise ValueError("Unexpected settlement instrument")
        if (spec["name"],fields.get("class"),fields.get("underlying"),fields.get("period")) != ("Recurring","priceBinary","BTC","1d"):
            rows.append({"outcome":oid,"status":"different_contract"});continue
        if [side["name"].lower() for side in spec["sideSpecs"]] != ["yes","no"]:
            raise ValueError("Unexpected side mapping")
        expiry=datetime.strptime(fields["expiry"],"%Y%m%d-%H%M").replace(tzinfo=timezone.utc)
        cutoff=int(expiry.timestamp())*1000-HOUR
        strike=float(fields["targetPrice"])
        y=float(s["settleFraction"])
        if y not in (0.0,1.0):
            rows.append({"outcome":oid,"status":"nonbinary_settlement"});continue
        if cutoff % HOUR:
            raise ValueError("Expiry not hour-aligned")
        row={"outcome":oid,"expiryUtc":expiry.isoformat(),"cutoffMs":cutoff,"target":strike,"yesPayoff":y}
        try:
            bars=archive.read("btc-hourly-"+str(oid),{"type":"candleSnapshot","req":{
                "coin":"BTC","interval":"1h","startTime":cutoff-(N_RETURNS+1)*HOUR,"endTime":cutoff-1}})
            row.update(probability(bars,cutoff,strike))
        except (urllib.error.URLError,TimeoutError) as e:
            row.update(status="btc_candle_request_error",error=str(e))
        if row["status"]=="scored":
            row["brier"]=(row["pYes"]-y)**2
        rows.append(row)
        print("BTC reference",json.dumps(row),flush=True)
    scored=[r for r in rows if r["status"]=="scored"]
    yes=sum(r["yesPayoff"] for r in scored)
    report={"frame":PLANNED,"network":"mainnet","settlementSourceRun":46725916449,
            "counts":{st:sum(r["status"]==st for r in rows) for st in sorted({r["status"] for r in rows})},
            "outcomesYes":yes,"outcomesNo":len(scored)-yes,"minorityCount":min(yes,len(scored)-yes),
            "brier":statistics.mean(r["brier"] for r in scored) if scored else None,
            "fixedHalfBrier":0.25 if scored else None,"rows":rows,"requests":archive.requests}
    (args.out/"summary.json").write_text(json.dumps(report,indent=2)+"\n")
    print("BTC forecast summary",json.dumps({k:v for k,v in report.items() if k not in ("requests","rows","frame")}))
    print("Outcome candle retrieval errors",json.dumps([r["error"] for r in original["rows"] if "error" in r]))


if __name__=="__main__":
    main()
