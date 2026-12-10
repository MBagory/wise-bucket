"""Time Wise Bucket's one-time extraction of a folder of logs.
Starts `wisebucket serve` over MCP (extraction only runs while a session is open),
calls server_info, then polls the store until every recording is extracted and
its metrics are computed."""
import asyncio, json, os, sys, time
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

async def main(wb, out, expected):
    p = StdioServerParameters(command=wb, args=["serve"], env=dict(os.environ))
    t0 = time.monotonic(); marks = {}
    async with stdio_client(p) as (r, w):
        async with ClientSession(r, w) as s:
            await s.initialize()
            await s.call_tool("server_info", {})
            while True:
                res = await s.call_tool("sql", {"query":
                    "SELECT status, count(*) AS n, sum(CASE WHEN notes LIKE '%metrics pending%' THEN 1 ELSE 0 END) AS mp FROM recordings GROUP BY status"})
                txt = res.content[0].text
                el = time.monotonic() - t0
                try:
                    rows = json.loads(txt)["rows"]
                except Exception:
                    rows = txt
                print(f"{el:7.1f}s {rows}", flush=True)
                if isinstance(rows, list):
                    st = {r[0]: (r[1], r[2]) for r in rows}
                    busy = sum(v[0] for k, v in st.items() if k in ("pending", "extracting"))
                    total = sum(v[0] for v in st.values())
                    if total < expected: await asyncio.sleep(2); continue
                    if busy == 0 and "extracted" not in marks:
                        marks["extracted"] = el
                    if busy == 0 and sum(v[1] for v in st.values()) == 0:
                        marks["metrics"] = el; marks["status"] = st; break
                await asyncio.sleep(2)
    json.dump(marks, open(out, "w"), indent=1, default=str); print(marks)

asyncio.run(main(sys.argv[1], sys.argv[2], int(sys.argv[3])))
