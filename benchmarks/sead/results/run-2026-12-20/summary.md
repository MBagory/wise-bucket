# UAV-SEAD: each tool vs the LLM alone

## 1 flight

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 72 s | 100% | 37k | 100% | 19k | 100% | $0.38 | 100% | – | 0.00 | 1.00 | baseline |
| wisebucket | 1 (0) | 104 s | 146% | 40k | 111% | 26k | 142% | $0.53 | 141% | – | 0.00 | 1.00 | 100% |
| bagel | 1 (0) | 92 s | 129% | 33k | 91% | 20k | 108% | $0.35 | 94% | – | 0.00 | 1.00 | 100% |

## 600 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 451 s | 100% | 122k | 100% | 83k | 100% | $1.82 | 100% | 0.14 | 0.55 | 0.05 | baseline |
| wisebucket | 1 (0) | 235 s | 52% | 118k | 97% | 83k | 100% | $1.67 | 92% | 0.33 | 0.63 | 0.09 | 82% |
| bagel | 1 (0) | 47 s | 10% | 47k | 38% | 12k | 15% | $0.46 | 25% | 0.00 | – | 0.00 | 92% |

## 1252 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 724 s | 100% | 182k | 100% | 164k | 100% | $2.92 | 100% | 0.00 | – | 0.00 | baseline |
| wisebucket | 1 (0) | 280 s | 39% | 99k | 54% | 85k | 52% | $1.63 | 56% | 0.07 | 0.61 | 0.02 | 97% |
| bagel | 1 (0) | 24 s | 3% | 24k | 13% | 11k | 7% | $0.20 | 7% | 0.00 | – | 0.00 | 100% |

Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.
Cost = Claude Code's API-equivalent total_cost_usd. Wise Bucket's one-off indexing time is in run.log.
