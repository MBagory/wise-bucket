# How notes are written

`recordings.notes` and `streams.notes` are the first thing the agent reads about a recording: what they leave out may never be looked at. Every note follows these rules, which apply the [engineering tenets](tenets.md) to notes. This page is edited as we learn; dropping a rule takes a new [decision record](decisions/README.md).

1. **Point to where to look.** Name the stream and the time. A note is a guide for the agent, not a report.
2. **State facts only.** Say what was measured and what it was compared with, never "abnormal" or "fault" (tenet 2). Quoting the recording's own messages is fine: they are its words, not ours.
3. **Never hide silently.** Name everything found, up to a limit, then say how many are left and where to find them.
4. **Put rare facts first.** Shorten what nearly every similar recording has. Two exceptions, because they matter however many recordings share them ([ADR 0046](decisions/0046-notes-lead-with-what-few-peers-share.md)): a pause of the whole recording comes before the silences of some streams, and what the recording itself calls an error is always quoted.
5. **Say what wasn't checked.** Otherwise a clean note reads as "all is well" (tenet 4).
6. **Be useful from the first recording,** before there are similar ones to compare with.
7. **Stay short.** Every word uses the agent's context (tenet 3).
