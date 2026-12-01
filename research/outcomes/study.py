"""Run the predeclared paper policies on the same checksum-verified official tape."""
import argparse
import datetime as dt
import json
import pathlib
import subprocess

SCENARIOS = {
    "primary": (500, 4, 7, 10, 1, 50),
    "delay_1s": (1000, 4, 7, 10, 1, 50),
    "larger_trade_required": (500, 4, 7, 10, 2, 50),
    "cost_stress": (500, 10, 20, 10, 1, 50),
    "combined_stress": (1000, 10, 20, 10, 2, 50),
}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("tape", type=pathlib.Path)
    p.add_argument("binary", type=pathlib.Path)
    p.add_argument("output", type=pathlib.Path)
    args = p.parse_args()
    root = args.tape.resolve()
    subprocess.run(["sha256sum", "--check", "--strict", "SHA256SUMS"], cwd=root, check=True)
    manifest = json.loads((root / "manifest.json").read_text())
    market = manifest["selectedOutcome"]
    if manifest["network"] != "mainnet" or manifest["complete"] is not True:
        raise ValueError("Need complete official mainnet capture")
    fields = dict(pair.split(":", 1) for pair in market["description"].split("|"))
    if (fields.get("class"), fields.get("period"), fields.get("underlying")) != ("priceBinary", "1d", "BTC"):
        raise ValueError("Unexpected contract specification")
    if [s["name"] for s in market["sideSpecs"]] != ["Yes", "No"]:
        raise ValueError("Unexpected claim orientation")
    coin = manifest["instrument"]
    if coin != "#" + str(10 * market["outcome"]) or manifest["outcomeId"] != market["outcome"]:
        raise ValueError("Outcome instrument mismatch")
    expiry = dt.datetime.strptime(fields["expiry"], "%Y%m%d-%H%M").replace(tzinfo=dt.timezone.utc)
    expiry_ms = int(expiry.timestamp()) * 1000
    capture_end = manifest["coverage"]["captureStartMs"] + 1000 * manifest["requestedSeconds"]
    if expiry_ms <= capture_end:
        raise ValueError("Capture overlaps settlement")
    args.output.mkdir(parents=True, exist_ok=True)
    reports = {}
    for name, scenario in SCENARIOS.items():
        cmd = [str(args.binary.resolve()), str(root / "events.jsonl"), coin, str(expiry_ms), *map(str,scenario)]
        reply = subprocess.run(cmd, check=True, capture_output=True, text=True)
        row = json.loads(reply.stdout)
        (args.output / (name + ".json")).write_text(json.dumps(row, indent=2) + "\n")
        reports[name] = {mode: {field: row[mode].get(field) for field in
            ("decisions","fillsBuy","fillsSell","netPnl","conditionalLastFrameNetPnl","flat","drawdownHalt","ambiguousLateThroughs","markouts30sObserved","quoteActivity")}
            for mode in ("riskAdjusted","touch","cash")}
    result = {"instrument": coin, "contract": market, "expiryMs": expiry_ms,
              "quoteToken": market.get("quoteToken"), "coverage": manifest["coverage"],
              "scope": "Single-contract development capture; fee and fill scenarios", "scenarios": reports}
    (args.output / "study.json").write_text(json.dumps(result, indent=2) + "\n")
    print("STUDY", json.dumps(result))


if __name__ == "__main__":
    main()
