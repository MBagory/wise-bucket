# ROS benchmark

Wise Bucket against two ROS bag MCP servers ([mcap-mcp-server](https://github.com/turkenberg/mcap_mcp_server) 0.5.1,
[rosbag-mcp](https://pypi.org/project/rosbag-mcp/) 0.2.0) and an agent with Python only.
Results: [RESULTS.md](RESULTS.md).

- `run_agents.sh [work_dir=~/wb-ros-bench] [reps=2]`: installs the tools (uv), downloads
  and converts the Go2 bags, indexes them with Wise Bucket, then runs Claude Code
  headless on 5 questions per tool (`agents.py`). Needs `claude` signed in, `uv`, and a
  `wisebucket` binary (`WB=`). `BENCH_TOOLS=a,b` re-runs only some tools, `BENCH_OUT=`
  picks the output file.
- `bench_ros.py`: the same questions as scripted tool calls, no LLM.
- `agent_alone.py`: the reference answers, computed with rosbags.
