"""Size of Bagel's describe_data_source answer, the first call its tools ask for, on each log.
Usage: python survey_describe.py <log_dir> <out.json>"""
import asyncio, json, os, pathlib, sys
sys.path.insert(0, os.path.dirname(__file__))
from bench import Server, BAGEL, bagel_env

async def main(log_dir, out):
    res = {}
    async with Server([BAGEL, "--transport", "stdio"], bagel_env()) as s:
        for p in sorted(pathlib.Path(log_dir).glob("*.ulg")):
            x = await s.call("describe_data_source", {"path": str(p)})
            res[p.name] = {"bytes": x["bytes"], "s": x["s"], "error": x["error"]}
            print(p.name, x["bytes"], round(x["s"], 2), flush=True)
    json.dump(res, open(out, "w"), indent=1)

asyncio.run(main(sys.argv[1], sys.argv[2]))
