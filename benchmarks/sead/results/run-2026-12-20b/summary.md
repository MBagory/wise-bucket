# UAV-SEAD: each tool vs the LLM alone

## 1 flight

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 54 s | 100% | 30k | 100% | 12k | 100% | $0.29 | 100% | – | 0.00 | 1.00 | baseline |
| wisebucket | 1 (0) | 66 s | 122% | 37k | 123% | 23k | 188% | $0.41 | 143% | – | 0.00 | 1.00 | 100% |
| bagel | 1 (0) | 112 s | 208% | 33k | 109% | 20k | 161% | $0.40 | 138% | – | 0.00 | 1.00 | 100% |

## 600 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 564 s | 100% | 145k | 100% | 105k | 100% | $2.38 | 100% | 0.29 | 0.64 | 0.08 | baseline |
| wisebucket | 1 (0) | 439 s | 78% | 151k | 104% | 115k | 109% | $2.73 | 115% | 0.16 | 0.52 | 0.07 | 92% |
| bagel | 1 (0) | 1455 s | 258% | 323k | 223% | 288k | 273% | $8.58 | 361% | 0.06 | 0.55 | 0.02 | 89% |

## 1252 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (1) | – s | – | –k | – | –k | – | $– | – | 0.00 | – | 0.00 | baseline |
| wisebucket | 1 (0) | 339 s | – | 165k | – | 151k | – | $2.58 | – | 0.05 | 0.44 | 0.03 | 97% |
| bagel | 1 (1) | – s | – | –k | – | –k | – | $– | – | 0.00 | – | 0.00 | 100% |

Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.
Cost = Claude Code's API-equivalent total_cost_usd. Wise Bucket's one-off indexing time is in run.log.
