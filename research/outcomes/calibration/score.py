"""Empirically score a last-trade reference at one hour before daily BTC binary expiry."""
import argparse
import hashlib
import json
import math
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

URL = "https://api.hyperliquid.xyz/info"
MINUTE = 60_000
HORIZON = 60 * MINUTE
LOOKBACK = 15 * MINUTE


class Archive:
    def __init__(self, directory):
        self.directory = directory
        self.raw = directory / "responses"
        self.raw.mkdir(parents=True, exist_ok=True)
        self.last = 0.0
        self.requests = []

    def read(self, name, payload):
        file = self.raw / (name + ".json")
        if file.exists():
            envelope = json.loads(file.read_text())
            if envelope["request"] != payload or envelope["url"] != URL:
                raise ValueError("Cache request mismatch for " + name)
            raw = envelope["raw"].encode()
            if hashlib.sha256(raw).hexdigest() != envelope["sha256"]:
                raise ValueError("Cache checksum mismatch for " + name)
        else:
            for attempt in range(3):
                time.sleep(max(0, 1.6 - (time.monotonic() - self.last)))
                req = urllib.request.Request(URL, data=json.dumps(payload).encode(),
                                             headers={"Content-Type": "application/json"})
                self.last = time.monotonic()
                try:
                    with urllib.request.urlopen(req, timeout=15) as response:
                        raw = response.read(2_000_001)
                    break
                except (urllib.error.URLError, TimeoutError) as exc:
                    if attempt == 2 or getattr(exc, "code", 503) not in (429, 500, 502, 503, 504):
                        raise
                    time.sleep(2 ** (attempt + 1))
            if len(raw) > 2_000_000:
                raise ValueError("Response too large")
            json.loads(raw)
            envelope = {"url": URL, "request": payload, "retrievedUtc": datetime.now(timezone.utc).isoformat(),
                        "sha256": hashlib.sha256(raw).hexdigest(), "raw": raw.decode()}
            tmp = file.with_suffix(".tmp")
            tmp.write_text(json.dumps(envelope) + "\n")
            tmp.replace(file)
        self.requests.append({"path": str(file.relative_to(self.directory)), "sha256": envelope["sha256"]})
        return json.loads(raw)


def forecast(candles, coin, cutoff):
    if not isinstance(candles, list):
        raise ValueError("Unexpected candle response")
    eligible = []
    for c in candles:
        if c["s"] != coin or c["i"] != "1m" or c["T"] != c["t"] + MINUTE - 1:
            raise ValueError("Unexpected candle identity or interval")
        if c["t"] < cutoff - LOOKBACK or c["T"] >= cutoff:
            continue
        volume = float(c["v"])
        if not math.isfinite(volume) or volume < 0:
            raise ValueError("Invalid candle volume")
        if int(c["n"]) <= 0 or volume == 0:
            continue
        p = float(c["c"])
        if not math.isfinite(p) or not 0 <= p <= 1:
            raise ValueError("Invalid binary trade price")
        eligible.append((c["T"], p, c["t"], int(c["n"])))
    return max(eligible) if eligible else None


def assess(a, oid):
    row = {"outcome": oid}
    s = a.read("settled-" + str(oid), {"type": "settledOutcome", "outcome": oid})
    if s is None:
        return dict(row, status="unsettled_or_unknown")
    spec = s["spec"]
    if spec["outcome"] != oid:
        raise ValueError("Settlement ID mismatch")
    fields = dict(p.split(":", 1) for p in spec["description"].split("|") if ":" in p)
    if (spec["name"], fields.get("class"), fields.get("underlying"), fields.get("period")) != ("Recurring", "priceBinary", "BTC", "1d"):
        return dict(row, status="different_contract")
    if [x["name"].lower() for x in spec["sideSpecs"]] != ["yes","no"]:
        return dict(row, status="unrecognized_side_order")
    expiry = datetime.strptime(fields["expiry"], "%Y%m%d-%H%M").replace(tzinfo=timezone.utc)
    cutoff = int(expiry.timestamp()) * 1000 - HORIZON
    y = float(s["settleFraction"])
    row.update(expiryUtc=expiry.isoformat(), cutoffMs=cutoff, target=fields["targetPrice"], yesPayoff=y)
    if y not in (0.0, 1.0):
        return dict(row, status="nonbinary_settlement")
    coin = "#" + str(10 * oid)
    try:
        bars = a.read("yes-candles-" + str(oid), {"type":"candleSnapshot","req":{
            "coin":coin,"interval":"1m","startTime":cutoff - LOOKBACK,"endTime":cutoff - 1}})
    except (urllib.error.URLError, TimeoutError) as exc:
        return dict(row, status="candle_request_error", error=str(exc))
    f = forecast(bars, coin, cutoff)
    if f is None:
        return dict(row, status="no_pre_cutoff_trade_candle")
    end, p, start, n = f
    return dict(row, status="scored", coin=coin, lastTradeClose=p, candleOpenMs=start, candleEndMs=end,
                tradesInCandle=n, brier=(p-y)**2)


def summarize(rows):
    scored = [r for r in rows if r["status"] == "scored"]
    bins = []
    for i in range(5):
        rs = [r for r in scored if min(4, int(5 * r["lastTradeClose"])) == i]
        if rs:
            bins.append({"bin":i, "n":len(rs), "meanYesPrice":sum(r["lastTradeClose"] for r in rs)/len(rs),
                         "yesFrequency":sum(r["yesPayoff"] for r in rs)/len(rs)})
    return {"counts":{s: sum(r["status"] == s for r in rows) for s in sorted({r["status"] for r in rows})},
            "brier":sum(r["brier"] for r in scored)/len(scored) if scored else None,
            "constantHalfBrier":0.25 if scored else None,"calibrationFifths":bins,"rows":rows}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--ids", required=True, help="Comma-separated outcome IDs, selected before fetching labels")
    p.add_argument("--out", required=True, type=Path)
    args = p.parse_args()
    ids = [int(s) for s in args.ids.split(",")]
    if len(ids) > 128 or len(ids) != len(set(ids)) or min(ids)<0:
        p.error("Provide up to 128 distinct nonnegative IDs")
    archive = Archive(args.out)
    rows = []
    for oid in ids:
        try:
            row = assess(archive, oid)
        except (urllib.error.URLError, TimeoutError) as exc:
            row = {"outcome":oid,"status":"settlement_request_error","error":str(exc)}
        rows.append(row)
        report = summarize(rows)
        report.update(plannedIds=ids, horizonMs=HORIZON, candleLookbackMs=LOOKBACK,
                      network="mainnet", requests=archive.requests)
        tmp=args.out/"summary.tmp"
        tmp.write_text(json.dumps(report, indent=2) + "\n")
        tmp.replace(args.out/"summary.json")
        print(oid, row["status"], flush=True)


if __name__ == "__main__":
    main()
