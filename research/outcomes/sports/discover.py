"""Offline pregame NBA discovery from a point-in-time official outcomeMeta response."""
import argparse
from collections import Counter, defaultdict
from datetime import datetime, timezone, timedelta
import hashlib
import json
from pathlib import Path
import re
from urllib.parse import urlsplit


FAMILY = "sportsContestWinner"
FIELDS = ("sport", "competition", "contestType", "stage", "countedPlay", "officialSource",
          "participantA", "participantB", "shortNameA", "shortNameB", "scheduledStart", "resolutionDeadline")
RULE_FLAGS = {"postponement": r"postpon|reschedul", "cancellation": r"cancel|abandon|no contest",
              "forfeit": r"forfeit|disqualif", "tie": r"\btie(?:s|d)?\b|draw",
              "fractional": r"0\.5|50\s*%|50/50|split equally|one.half", "void": r"void|invalid"}


def description(s):
    values = {}
    for item in s.split("|"):
        k, sep, v = item.partition(":")
        if not sep or not k or not v or k in values:
            raise ValueError("invalid_or_duplicate_description_field")
        values[k] = v
    return values


def utc(s):
    return datetime.strptime(s, "%Y%m%d-%H%M").replace(tzinfo=timezone.utc)


def family(row):
    return str(row.get("name","")).removeprefix("template:")


def official_nba(source):
    u = urlsplit(source if "://" in source else "https://"+source)
    return u.scheme.lower()=="https" and u.netloc.lower() in ("nba.com","www.nba.com") and u.path in ("","/") and not u.query and not u.fragment


def inspect(row, linked, as_of, minimum):
    oid = row["outcome"]
    result = {"outcome": oid, "family":family(row), "eligible":False}
    try:
        if type(oid) is not int or oid<0:
            raise ValueError("invalid_outcome_id")
        f = description(row["description"])
        if not all(isinstance(f.get(k),str) and f[k].strip() for k in FIELDS):
            raise ValueError("missing_contract_field")
        if (f["sport"].casefold(),f["competition"].casefold(),f["contestType"].casefold(),f["stage"].casefold()) != (
                "basketball","nba","match","regular season"):
            raise ValueError("different_competition_or_stage")
        if oid in linked: raise ValueError("linked_question_child")
        if row.get("venue")!="out" or row.get("quoteToken")!="USDC":
            raise ValueError("different_venue_or_collateral")
        if f["countedPlay"].strip().casefold()!="the full game including overtime":
            raise ValueError("unexpected_counted_play")
        if not official_nba(f["officialSource"]): raise ValueError("unverified_resolution_source")
        start,deadline = utc(f["scheduledStart"]),utc(f["resolutionDeadline"])
        result.update(scheduledStartUtc=start.isoformat(), resolutionDeadlineUtc=deadline.isoformat(), fields=f)
        if deadline<=start: raise ValueError("deadline_not_after_start")
        if start<=as_of+minimum: raise ValueError("insufficient_pregame_time")
        if any(f[k+"A"].strip().casefold()==f[k+"B"].strip().casefold() for k in ("participant","shortName")):
            raise ValueError("ambiguous_participants")
        sides=row["sideSpecs"]
        if len(sides)!=2: raise ValueError("not_two_sides")
        for side,letter in zip(sides,("A","B")):
            if side["name"] not in ("template:{shortName"+letter+"}",f["shortName"+letter],f["participant"+letter]):
                raise ValueError("unverified_side_mapping")
        result.update(eligible=True, venue=row["venue"], quoteToken=row["quoteToken"],
                      sides=[{"side":i,"coin":"#"+str(10*oid+i),"rawLabel":sides[i]["name"],
                              "team":f["participant"+l],"shortName":f["shortName"+l]} for i,l in enumerate(("A","B"))],
                      deployerFeeScale=row.get("deployerFeeScale"))
    except (TypeError,ValueError,KeyError) as e:
        result["reason"] = str(e)
    return result


def inventory(meta, templates, as_of, lead_seconds=1800):
    if as_of.utcoffset() is None:
        raise ValueError("An explicit UTC offset is required")
    if lead_seconds<0: raise ValueError("Lead time must be nonnegative")
    rows=meta["outcomes"]
    ids=[r["outcome"] for r in rows]
    if len(set(ids))!=len(ids): raise ValueError("Duplicate outcome IDs in metadata")
    linked=set()
    for q in meta.get("questions",[]):
        linked.update(q["namedOutcomes"]); linked.add(q["fallbackOutcome"])
    sports=[r for r in rows if family(r).startswith("sports")]
    target=[r for r in sports if family(r)==FAMILY]
    inspected=[inspect(r,linked,as_of,timedelta(seconds=max(1800,lead_seconds))) for r in target]
    groups=defaultdict(list)
    for r in inspected:
        if r["eligible"]:
            names=sorted(s["team"].casefold().strip() for s in r["sides"])
            groups[(r["scheduledStartUtc"],*names)].append(r)
    for duplicates in groups.values():
        if len(duplicates)>1:
            for r in duplicates:
                r.update(eligible=False,reason="duplicate_event_identifiers")
    eligible=sorted((r for r in inspected if r["eligible"]),key=lambda r:(r["scheduledStartUtc"],r["outcome"]))
    selected=eligible[0] if eligible else None
    matched=[r for r in templates if r.get("id")==FAMILY] if templates is not None else []
    if len(matched)>1: raise ValueError("Conflicting winner templates")
    tmpl=matched[0] if matched else None
    expected_role={"standaloneOutcome":{"sideNames":["{shortNameA}","{shortNameB}"]}}
    if tmpl is not None and tmpl.get("role")!=expected_role:
        raise ValueError("Unexpected sportsContestWinner role or side orientation")
    rules=tmpl.get("description","") if tmpl else ""
    return {"asOfUtc":as_of.astimezone(timezone.utc).isoformat(),"minPregameSeconds":max(1800,lead_seconds),
            "scope":"Standalone out venue, USDC, NBA regular season full match including overtime",
            "selection":"Earliest scheduledStart, then smallest outcome ID, without using books, trades or results",
            "outcomeCount":len(rows),"sportsFamilies":dict(sorted(Counter(map(family,sports)).items())),
            "winnerRows":len(inspected),"eligibleCount":len(eligible),"selectedOutcome":selected["outcome"] if selected else None,
            "selected":selected, "candidates":eligible,
            "rejections":dict(sorted(Counter(r["reason"] for r in inspected if not r["eligible"]).items())),
            "questionCount":len(meta.get("questions",[])),
            "templateRules":{"template":tmpl,"verifiedRole":tmpl is not None,"status":"terms_available" if rules else "terms_missing",
                             "textMatches":{k:bool(re.search(p,rules,re.I)) if rules else None for k,p in RULE_FLAGS.items()},
                             "interpretation":"Keyword flags locate potential exceptions. Apply the complete template terms and official settled fractions."}}


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--meta",required=True,type=Path)
    p.add_argument("--templates",type=Path)
    p.add_argument("--as-of",required=True,help="Observation time with UTC offset, e.g. 2026-12-01T19:24:24Z")
    p.add_argument("--capture-seconds",type=int,default=300)
    p.add_argument("--out",required=True,type=Path)
    a=p.parse_args()
    if a.capture_seconds<=0: p.error("Capture duration must be positive")
    raw=a.meta.read_bytes()
    traw=a.templates.read_bytes() if a.templates else None
    r=inventory(json.loads(raw),json.loads(traw) if traw else None,
                datetime.fromisoformat(a.as_of.replace("Z","+00:00")),a.capture_seconds+30)
    r["metaSha256"]=hashlib.sha256(raw).hexdigest()
    r["templatesSha256"]=hashlib.sha256(traw).hexdigest() if traw else None
    a.out.parent.mkdir(parents=True,exist_ok=True)
    a.out.write_text(json.dumps(r,indent=2)+"\n")
    print("Sports universe",json.dumps({k:r[k] for k in ("asOfUtc","sportsFamilies","eligibleCount","rejections","selectedOutcome","templateRules")},default=str))
    if r["selected"]: print("NBA selection",json.dumps(r["selected"]))


if __name__=="__main__":
    main()
