"""Paired stress comparisons for frozen, separate pregame paper accounts."""
import json, math, sys
from pathlib import Path

GAMES=("52516","52569","52585")
SCENARIOS=("primary","delay","cost","size_2x","shock_2x")
BASELINES=("riskAdjusted","touch","cash")

def compare(study):
    result={}
    for game in GAMES:
        rows=study[game]
        by_scenario={}
        for scenario in SCENARIOS:
            arms=rows[scenario]; candidate=arms["sportsShock"]
            def valid(row):
                pnl=row.get("netPnl")
                return (isinstance(pnl,(int,float)) and math.isfinite(pnl) and
                        row.get("flat") is True and row.get("drawdownHalt") is False)
            deltas={arm:(candidate["netPnl"]-arms[arm]["netPnl"] if valid(candidate) and valid(arms[arm]) else None)
                    for arm in BASELINES}
            by_scenario[scenario]={"pairedNetPnlDifference":deltas,
                     "sportsShockFills":candidate["fillsBuy"]+candidate["fillsSell"],
                     "candidateNetPnl":candidate["netPnl"]}
        by_base={}
        for arm in BASELINES:
            observed=[v["pairedNetPnlDifference"][arm] for v in by_scenario.values() if v["pairedNetPnlDifference"][arm] is not None]
            by_base[arm]={"validScenarios":len(observed),"wins":sum(v>1e-9 for v in observed),
                          "ties":sum(abs(v)<=1e-9 for v in observed),"losses":sum(v< -1e-9 for v in observed),
                          "minDelta":min(observed,default=None),"maxDelta":max(observed,default=None)}
        result[game]={"byScenario":by_scenario,"byBaseline":by_base}
    return result

if __name__=="__main__":
    summary=json.loads(Path(sys.argv[1]).read_text())
    print(json.dumps(compare(summary),sort_keys=True))
