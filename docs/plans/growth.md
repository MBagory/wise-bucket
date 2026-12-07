# Plan: Wise Bucket's first 20 real users

**Updated:** 2026-12-07 · **Goal:** about 20 engineers run Wise Bucket on their own recordings and report back, by 2027-01-15.

## Where things stand

- **Releases:** 0.3.0, published 2026-12-06: extraction checks in the notes, records kept as written, UTC times for ArduPilot and ASC logs.
- **GitHub page:** description, 20 topics, homepage [wisebucket.io](https://wisebucket.io) ([ADR 0033](../decisions/0033-website-on-github-pages.md)), Discussions on, feedback thread [#20](https://github.com/MBagory/wise-bucket/discussions/20), banner and social image for 0.2.0 and later.
- **Pitch:** the README's five values (fast, frugal, bring your own agent, faithful, works with your viewer) and the comparison with the agent alone, also on the website.
- **Reach on 2026-12-07:** 2 stars, 1 fork, 78 release downloads in total (17, 15, 16, 12 and 18 for 0.1.0 to 0.3.0), no field report yet.
- **Not posted yet:** the LinkedIn announcement (step 2), drafted on 2026-11-23.

## Similar projects

| Project | Stars | How it was announced | Result |
| --- | --- | --- | --- |
| robotmcp/ros-mcp-server | 1,493 | ROS Discourse post with demo videos, a Show HN, the weekly ROS News | Show HN: 26 points, 27 comments |
| Extelligence-ai/bagel | 400 | "What if your PX4 ULogs could talk?" on PX4 Discuss, the same for rosbags on ROS Discourse, mcp.so | steady growth over 16 months |
| mcp-ros2-logs | 4 | one ROS Discourse post, text and an install command | 1 like, 0 replies |

Posts with a demo and a concrete finding get noticed; text-only announcements don't. None of these projects targets marine robotics.

**Wise Bucket's angle:** questions across all recordings at once, one binary with no Python, Docker or ROS, long-term context per recording, peer comparison, extraction checks the agent reads first, full-resolution signals in Rerun, and the NMEA bus and the ROS 2 bags in one SQL store.

## Rules

- One step at a time; the maintainer reviews each step's material before anything is public.
- The maintainer posts and submits from their own accounts; Claude drafts.
- Each forum's and subreddit's rules on announcing tools are read before posting.
- Each number posted comes with the SQL behind it, and metrics are measurements, never causes.
- Growth artifacts (drafts, study logs and store, screenshots) live in a folder outside the repository.
- Distribution through the official MCP registry and crates.io is a possible feature, not part of this plan.

## Steps

| # | Step | When | Status |
| --- | --- | --- | --- |
| 1 | GitHub page and feedback thread | 2026-10-17 | done |
| 2 | Marine wave: LinkedIn to the maintainer's network, then marine communities | week of 2026-12-07 | drafted |
| 3 | Directories | week of 2026-12-07 | to do |
| 4 | PX4 public-flights study | 2026-12-08 to 12-16 | to do |
| 5 | Drone wave, ROS Discourse, LinkedIn video | 2026-12-16/17 if the study is reviewed, otherwise 2027-01-05 to 01-07 | to do |
| 6 | Log-review replies on PX4 and ArduPilot Discuss, 2–3 a week | from step 5 on | to do |
| 7 | Hacker News and Reddit | 2027-01-12 to 01-14, after 5 field reports | to do |

Nothing is posted from 2026-12-21 to 2027-01-01. Directories move ahead of the study: their reach is passive and grows with time.

**Risk:** many marine robots still run ROS 1, and ROS 1 bags are `unsupported`. The decoder is planned as its own crate ([spike](../spikes/ros1-reuse.md)); if marine contacts answer with ROS 1 bags, it becomes the next product step.

### Step 2: Marine wave

**Material:** `wisebucket demo nmea0183 nmea2000 ros2-mcap`, re-run on 0.3.0 before posting:
- the two heading sources of the `nmea2000` capture (a sailing yacht's bus): 342.53° and 97.37°, σ 0.01° and 0.19°;
- the sentence types and bad checksums of the `nmea0183` log;
- a ROS 2 bag's topic rates, in the same store.

**LinkedIn post,** with a 1080×1350 image of the heading exchange and the GitHub link in the first comment:

```text
In marine robotics, every sea trial ended the same way for me: a new script for each question, one log at a time, the NMEA bus on one side and the ROS bags on the other.

For the past two months, I've been building the tool I wanted then, as a side project: Wise Bucket 🪣, an open-source MCP server that lets your AI agent query every recording on your machine with SQL.

⚡ Fast: each recording is decoded once into Parquet, then every question is a SQL query answered in milliseconds, across all your recordings.
🪶 Frugal: the SQL runs on your machine and only the answer enters your agent's context.
🤖 Bring your own agent: Claude Code, Codex, Cursor… with your subscription and no extra API key; your files stay on your machine.
🎯 Faithful: each format is checked against its reference decoder (pyulog, pymavlink, canboat, asammdf…).
📈 Works with your viewer: your agent opens the recording at the right moment in Rerun or Foxglove.

It reads ROS 2 bags and MCAP, PX4 and ArduPilot logs, MAVLink, NMEA 0183 and 2000, CAN logs with your DBC files, MDF4, CSV and Parquet.

In the image, a public NMEA 2000 capture from a sailing yacht: one SQL query shows its two heading sources 115° apart.

It's an early alpha, written in Rust on Apache DataFusion. If you work with robots, drones, boats or test benches, try it on your own logs and tell me which question it couldn't answer.

Link in the first comment 👇

#robotics #marinerobotics #ROS2 #MCP #opensource
```

**Then, 2–3 days later,** a post adapted to each venue: Signal K (forum, Discord, GitHub Discussions), the CANboat project (credited: Wise Bucket decodes with its PGN database), OpenCPN / Cruisers Forum (electronics). Former colleagues who react get a personal follow-up.

### Step 3: Directories

A pull request to `punkpeye/awesome-mcp-servers`, listings on mcp.so and PulseMCP, the Glama listing claimed, and a "Known users" pull request to `apache/datafusion`. Each submission needs the maintainer's go.

### Step 4: PX4 public-flights study

**Data:** the Flight Review index `https://cdn.logs.px4.io/dbinfo.json` (public logs, CC BY 4.0).
- Filters: quadrotor, EKF2, firmware v1.13 or later, 60–600 s, one log per `vehicle_uuid`.
- Three groups of up to 100 logs: rated `crash_sw_hw`, labeled `Vibration`, rated `good` or `great`; about 5 GB of logs and 2–3 GB of store.
- A stdlib-only Python script writes a manifest (log id, group, board, firmware, airframe, duration) and downloads the logs 6 s apart.
- The study runs on its own Wise Bucket (`WB_CONFIG`, `WB_STATE_DIR`), not the maintainer's everyday store.

**Questions,** each answer with its SQL; the labels stay hidden until question 1 is answered:
1. Blind vibration ranking with the peer score on IMU vibration: how many `Vibration`-labeled flights land in the top 100. This is the headline number.
2. The most common logged errors and warnings, by board and firmware.
3. Logger dropouts, crash dumps, files cut short, and what the 0.3.0 extraction checks report (gaps, early stops, clock drift).
4. The last 10 s of crash-rated flights against good ones: attitude tracking error, motor saturation, battery voltage, estimator flags.
5. Parameters that differ from their defaults, crash against good.
6. The worst-vibration flight beside a median peer in Rerun, as screenshots.

**Write-up:** a GitHub Discussion in "Show and tell", *"What an AI agent found in 300 public PX4 flights"*: method, numbers with SQL, screenshots, limits (the labels are the pilots' own), a "Reproduce it" section, the credit "Flight logs: PX4 Flight Review public logs, CC BY 4.0", and a link to the feedback thread. Results are aggregated: no GPS tracks, vehicle names or quotes from the pilots' text.

**Video,** 60–90 s, recorded by the maintainer in a fresh agent session on the study store: a question over 300 flights, the SQL, the ranked answer, the outlier beside a peer in Rerun, with the session's tool calls, tokens and time.

### Step 5: Drone wave, ROS Discourse, LinkedIn video

- **PX4 Discuss:** the study as a story, linking the write-up and the feedback thread.
- **ArduPilot Discuss, the same week:** the study, plus the `dataflash` demo log (`PARM`, `ERR` and `EV` events, message types).
- **ROS Discourse, 2 days later:** "ROS General", tags `ros2`, `tools`, `mcp`; the study plus a ROS 2 example on the demo bags (topic rates, `/rosout` errors across bags).
- **LinkedIn, the same week:** the video, the link in the first comment, built on Apache DataFusion and Rerun.
- **LinkedIn for automotive and test benches:** CAN logs decoded with your DBC files, and MDF4, on the `can` demo (message rates and error frames per log).

### Step 6: Log-review replies

Each week, 2–3 threads on PX4 or ArduPilot Discuss that ask for a log review and link a log: the log goes into the study's Wise Bucket as a second root, and the reply gives the findings with their SQL, saying they were found with Wise Bucket by its author.

### Step 7: Hacker News and Reddit

- **Show HN,** Tuesday to Thursday, 8–10 am US Eastern: *"Show HN: Wise Bucket – let your AI agent query all your boat, robot, drone and vehicle logs with SQL"*, leading with the study's headline number; every comment answered in the first hours.
- **Reddit,** one post a day, each tailored: r/ROS, r/robotics, r/diydrones, r/ardupilot, r/CarHacking, r/embedded, r/ClaudeAI, r/rust.

### From 2027-01-15

- Review the count against the goal.
- Propose talks built on the study to ROSCon 2027 and the PX4 Developer Summit 2027.
- A marine counterpart study if a public corpus of NMEA or USV logs with a usable license turns up.

## Measurement

- **Field reports:** people who ran Wise Bucket on their own recordings and reported back, with the channel each came from. Target: 20 by 2027-01-15.
- **Weekly snapshot,** since GitHub keeps 14 days of traffic: `gh api repos/MBagory/wise-bucket/traffic/views`, `…/traffic/popular/referrers`, and each release asset's `download_count`.
