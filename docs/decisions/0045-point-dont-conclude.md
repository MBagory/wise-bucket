# 0045. Wise Bucket points, it doesn't conclude

**Date:** 2026-12-26 · **Status:** Accepted (adds [tenet 2](../tenets.md))

## Context

Engineering teams often don't know they have a problem, so Wise Bucket has to show them where to look before they ask. Showing one thing first is already a choice, and so is what gets measured: the extraction checks ([0032](0032-extraction-checks-in-notes.md)) call an interval a gap only over 1 s and 5 times the median. "Only facts" is therefore not a rule Wise Bucket can keep.

A choice can also hide what matters. In the PX4 flight `2019-01-18/08_16_34`, the attitude stopped for 14.2 s in the air. The stream's own notes say so, but `recordings.notes` names only the longest gap, 66 s in `sensor_preflight`, a stream that normally stops before takeoff.

Two kinds of choice are mixed up here:

- **Where to look** can follow a rule that is stated, checked and changed.
- **What a finding means** (a fault, its cause, its severity) takes knowledge of the machine and the test that Wise Bucket doesn't have.

## Decision

A new tenet, ranked second: **Point, don't conclude.** For every feature that selects, orders or flags something:

- **The rule is stated** with the result, with what it compared: "2 of 1,252 flights", not "top 5".
- **What is left out is counted**, and stays reachable in the store.
- **The words can be counted or measured.** "Rare" and "longer than" can; "abnormal", "faulty" and "serious" can't.

The agent may suggest causes, as hypotheses; the engineer concludes.

The notes get their own seven rules, in [`docs/notes-rules.md`](../notes-rules.md): a page edited as we learn, while a released ADR is never changed.

The tenet ranks above frugality: naming the rule and what was left out costs a few words, but a number without them can mislead.

## Alternatives

- **"Facts, not verdicts":** claims a neutrality that no selection has.
- **No selection, every fact listed:** neutral, but it moves the choice to the agent's context, against frugality.
- **Severity set by Wise Bucket:** needs rules per machine and per test, and a wrong diagnosis costs the engineer's trust.
- **A rule for the notes only:** rankings and notices make the same choices.
- **The seven notes rules as tenets:** tenets guide every decision, and these say how to write one thing.

## Consequences

- Rare is not important: a battery drained too far on every flight is common, and ranks low. A ranking says what it ranks by, and leaves severity to the agent and the engineer.
- The tenet alone would not have shown the gap in attitude: `recordings.notes` already states its rule ("largest", "first") and counts the rest. The notes rules go further: name everything found up to a limit, rare facts first. Changing the notes to follow them is a separate decision.
- The README, the guide, the website and the agent instructions still speak of "abnormal recordings", a word this tenet rules out. They are to be reworded separately.
- The tenets after the first move down by one. Earlier records keep the numbers of their time: "tenet 2" in [0040](0040-events-and-phases.md) is now tenet 3, and "tenet 4" in [0041](0041-metrics-per-log-and-phase.md) is now tenet 5.
