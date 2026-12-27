# Tests on labelled recordings

[`truth.rs`](../crates/wb-server/tests/truth.rs) checks that Wise Bucket still points an agent to problems we know are in real recordings, and that ordinary recordings don't get noisier. The [sample tests](../crates/wb-server/tests/samples.rs) check decoding; these check what the notes say about it. No LLM is involved, so a result only changes when the code does.

## What is checked

Each dataset has two files in [`crates/wb-server/tests/truth/`](../crates/wb-server/tests/truth):

- `<dataset>.json`: recordings (where to download them, SHA-256) and their known problems (start, end, and the stream when it is known). The script next to it writes it, and never reads Wise Bucket's output.
- `<dataset>.expected.json`: what the notes do today for each of them.

| Outcome | Meaning |
| --- | --- |
| `summary` | `recordings.notes`, which the agent reads first, points to the problem |
| `stream` | only `streams.notes` does |
| `missed` | neither does |
| `pointers` | ordinary recording: how many streams and times its summary names |

A note points to a problem when it names its stream, if known, and either gives a time in the problem's first 10 seconds (give or take one; `19 s before` the end counts) or quotes a warning or error first logged then. The wording doesn't matter otherwise.

Any difference from the expected file fails the test, losses listed first. When the changes are wanted, accept them and commit the file, so that the pull request shows them:

```sh
cargo test -p wisebucket --test truth -- --ignored
WB_TRUTH_UPDATE=1 cargo test -p wisebucket --test truth -- --ignored
```

`missed` is not a bug by itself: it records what the notes don't show yet.

## The score

Each expected file starts with the totals. They are there to read: only a change to a recording's outcome fails the test.

A note that gives many times points to some problems by accident. `by_luck` is how many problems the times in the notes would hit if each problem were at a random moment of its recording: the closer `found` is to it, the less the result means. Quoted messages don't count as luck.

## What it doesn't protect

- **Only three kinds of remark:** the quoted log message, gaps, and streams that stop early. Removing the remarks on constant columns or clocks loses no problem: the test only reports quieter recordings. The unit tests of `checks.rs` cover those.
- **Fewer pointers isn't better by itself.** Read "quieter" as a change to explain, not as a gain.
- **It says nothing about the agent's answer**, only about where the notes send it.

## Comparing two versions

On the branch that changes the notes, with these tests merged in:

```sh
WB_TRUTH_UPDATE=1 cargo test -p wisebucket --test truth -- --ignored
python3 crates/wb-server/tests/truth/compare.py <branch or commit before the change>
```

It prints the score of each dataset before and after, then each problem lost or gained. CI posts the same table on a pull request that changes the results. The first run downloads 2.5 GB; a run then takes about 4 minutes on 4 cores.

## Datasets

| Dataset | Format | Recordings | Truth | Limits |
| --- | --- | --- | --- | --- |
| [UAV-SEAD](https://huggingface.co/datasets/aykutkabaoglu/uav-flight-anomaly-dataset) (CC BY 4.0) | PX4 ULog, real flights | 40 of 1,252 | attitude freezes, failsafes, impacts and position inputs that stop while armed, read with pyulog | the ordinary flights are those the experts labelled normal, which can still hold another problem; the ranges the experts labelled are not used: most have no clear beginning; used while designing the notes |
| [BASiC](https://zenodo.org/records/8195068) (CC BY 4.0) | ArduPilot DataFlash, simulated flights | 28 of 70 | the simulator parameter that causes the failure, read with pymavlink | simulated, one vehicle, sensor failures only |
| [CoreSense](https://zenodo.org/records/23243295) (CC BY 4.0) | ROS 2 bags (`.db3`), real flights of three small drones | 13 | failures caused by the authors, announced on an event topic and read with sqlite3 | one lab and one mission; the topics published only while a goal runs are reported as stopped streams, also in ordinary runs |
| [ALFA](https://github.com/castacks/alfa-dataset-tools) (CC BY 4.0) | ROS 1 bags, real flights of a fixed-wing plane | 22 of 39 | the authors disable the engine or a control surface in flight; a status topic says when, read with rosbags | one plane; bags over 130 MB are left out; 9 of the 11 failures found today are found because the plane's software logs an error when the engine is cut |
| [ROAD](https://zenodo.org/records/10462796) (CC BY 4.0) | candump logs of a real car on a dynamometer, with a DBC | 19 of 45 | the injection intervals the authors recorded, and one gap they describe | one car, attacks rather than breakdowns; an attack changes values, which the notes don't look at: none of the 16 is found today. Left out: the edited "masquerade" captures, the accelerator attacks (begun before the capture) and the long drives |

## Adding a dataset

- **Allowed:** natural faults, faults caused on purpose on a real machine, and simulated recordings. **Not allowed:** logs edited after recording, or converted to another format.
- The truth comes from the dataset's labels or the format's reference decoder, never from Wise Bucket or an agent's answer.
- A problem has a clear moment: a range marked by eye tests luck more than the notes.
- Choose the recordings with a rule before looking at their notes.
- The files are downloaded, never committed.
- **[ForEnt](https://zenodo.org/records/24692078) is held out:** nobody opens it while developing, so it can tell whether the notes work on data they were not tuned on.
