"""Create a compact development replay packet from a verified public capture."""
import argparse
import hashlib
import json
import pathlib
import zipfile

def encoded(obj):
    return (json.dumps(obj, separators=(",", ":"), ensure_ascii=False) + "\n").encode()

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=pathlib.Path)
    p.add_argument("output", type=pathlib.Path)
    args = p.parse_args()
    source = args.source
    original = (source / "SHA256SUMS").read_bytes()
    for row in original.decode().splitlines():
        digest, name = row.split(maxsplit=1)
        if pathlib.Path(name).name != name or hashlib.sha256((source/name).read_bytes()).hexdigest() != digest:
            raise ValueError("Invalid original file manifest")
    m = json.loads((source/"manifest.json").read_bytes())
    if m["complete"] is not True:
        raise ValueError("Incomplete capture")
    data = bytearray()
    for row in (source/"events.jsonl").read_bytes().splitlines():
        event = json.loads(row)
        payload = event["data"]
        if event["channel"] == "l2Book":
            body = {k:payload[k] for k in ("coin","time")}
            body["levels"] = [[{k:v[k] for k in ("px","sz","n") if k in v} for v in side] for side in payload["levels"]]
        elif event["channel"] == "trades":
            body = [{k:t[k] for k in ("coin","time","px","sz","side","tid")} for t in payload]
        else:
            raise ValueError("Unexpected market channel")
        data.extend(encoded({"receivedMs":event["receivedMs"],"channel":event["channel"],"data":body}))
    files = {"manifest.json":encoded(m), "events.jsonl":bytes(data),
             "outcomeMeta.json":encoded({"outcomes":[m["selectedOutcome"]]}),
             "Cargo.lock":(source/"Cargo.lock").read_bytes(), "original-digests.txt":original}
    files["SHA256SUMS"] = "".join(hashlib.sha256(v).hexdigest()+"  "+k+"\n" for k,v in files.items()).encode()
    with zipfile.ZipFile(args.output,"w") as archive:
        for k,v in sorted(files.items()):
            archive.writestr(zipfile.ZipInfo(k, (2026,1,1,0,0,0)), v, compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)


if __name__ == "__main__":
    main()
