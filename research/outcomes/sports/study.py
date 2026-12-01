"""Evaluate frozen sports policies separately for each game. The account resets per game."""
import json, pathlib, subprocess, sys
root, binary, out = map(pathlib.Path, sys.argv[1:])
out.mkdir(parents=True,exist_ok=True)
summary={}
scenarios={"primary":[500,8,14,10,1,50,1.10],"delay":[1000,8,14,10,1,50,1.10],"cost":[500,16,28,10,1,50,1.10],"size_2x":[500,8,14,10,2,50,1.10],"shock_2x":[500,8,14,10,1,50,2.0]}
for oid in (52516,52569,52585):
    directory=root/str(oid)
    subprocess.run(["sha256sum","--check","--strict","SHA256SUMS"],cwd=directory,check=True)
    summary[oid]={}
    for name,params in scenarios.items():
        raw=subprocess.check_output([str(binary.resolve()),"sports",str((directory/"events.jsonl").resolve()),*map(str,params)],text=True)
        row=json.loads(raw)
        (out/f"{oid}-{name}.json").write_text(raw)
        summary[oid][name]={p:{f:row[p].get(f) for f in ("decisions","fillsBuy","fillsSell","netPnl","conditionalLastFrameNetPnl","flat","drawdownHalt","markouts30sObserved","markout30sAfterMakerFees","maxDrawdownFractionAtPricedEvents","tradeNotional","inventoryRevaluationAndExitBasis","rejectedAtActivation","ambiguousLateThroughs","ambiguousStaleThroughs")} for p in ("sportsShock","riskAdjusted","touch","cash")}
    print("GAME_RESULT",oid,json.dumps(summary[oid]["primary"]))
    print("STRESSES",oid,json.dumps({name:v["sportsShock"]["netPnl"] for name,v in summary[oid].items()}))
(out/"summary.json").write_text(json.dumps(summary,indent=2)+"\n")
