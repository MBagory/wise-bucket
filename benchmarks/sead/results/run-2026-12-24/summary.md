# UAV-SEAD: each tool vs the LLM alone

## 1 flight

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 93 s | 100% | 83k | 100% | 65k | 100% | $0.82 | 100% | – | 0.00 | 1.00 | baseline |
| wisebucket | 1 (0) | 87 s | 93% | 79k | 96% | 65k | 100% | $0.83 | 101% | – | 0.00 | 1.00 | 100% |
| bagel | 1 (0) | 175 s | 188% | 110k | 132% | 96k | 149% | $1.27 | 154% | – | 0.00 | 1.00 | 100% |

## 600 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone | Recall | Precision | False alarms | Same verdict as alone |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 781 s | 100% | 349k | 100% | 309k | 100% | $4.86 | 100% | 0.04 | 0.80 | 0.00 | baseline |
| wisebucket | 1 (0) | 350 s | 45% | 207k | 59% | 172k | 55% | $2.64 | 54% | 0.04 | 0.67 | 0.01 | 98% |
| bagel | 1 (1) | no answer | – | – | – | – | – | – | – | – | – | – | – |

Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.
Cost = Claude Code's API-equivalent total_cost_usd.

Known limits of this run: one run per setting; Wise Bucket's store held all 1,252 flights at every
size (2,014 s to index), so at 600 flights it could compare with flights outside the question.
Fixed since in `prepare.py`: one store per size.
