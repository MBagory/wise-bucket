# 0043. Listed in the MCP Registry with MCP bundles

**Date:** 2026-12-10 · **Status:** Accepted

## Context

The official MCP Registry (`registry.modelcontextprotocol.io`) is where MCP clients and directories look servers up. It lists a server by its `server.json` and one or more packages it can verify: npm, PyPI, NuGet, crates.io, an OCI image, or an MCP bundle (`.mcpb`) attached to a GitHub release. A plain release archive or a shell installer is not a package type.

Wise Bucket ships as static binaries built by dist, with a shell installer, and is not on crates.io: its own crates are git dependencies ([0037](0037-own-crates-as-git-dependencies.md)). It reads recording folders on the user's disk, declared once with `wisebucket setup` or `roots add`.

## Decision

- **The registry entry is `io.github.MBagory/wise-bucket`**, described by `server.json` at the repository root, with **two MCP bundles** as its packages: `wisebucket-mcp-macos.mcpb` (Apple Silicon and Intel) and `wisebucket-mcp-linux.mcpb` (x86_64 and arm64, musl). The name holds `mcp`, as the registry requires of a bundle URL.
- **A bundle is built from the released binaries**, never rebuilt: `packaging/mcpb/build.sh` downloads them, checks their SHA-256, and packs them with `manifest.json`, the icon and a launcher. Each bundle holds both CPUs of its OS, because a bundle can only declare an OS (`compatibility.platforms`), not a CPU.
- **The launcher** (`server/wisebucket`, POSIX `sh`) picks the binary for `uname -m`, adds each folder picked in the client's "Recording folders" setting as a root (named after the folder; already-declared folders and the user's own configuration are kept), then runs `wisebucket serve`. A folder it cannot add is reported on stderr and the server still starts.
- **The `MCP Registry` workflow** runs after the release workflow succeeds on a tag: it builds the bundles, attaches them to the GitHub release, fills `server.json`'s version and checksums, and publishes it with `mcp-publisher`, logged in through GitHub OIDC (no token stored). It can be run by hand for a release already out. `mcp-publisher` is pinned and checked with Sigstore.

## Alternatives

- **crates.io (`cargo`):** the smallest entry, but every crate and git dependency would have to be published there first, and users would compile for several minutes, with a C compiler, before the first query.
- **An OCI image on GHCR:** one multi-arch image, as Bagel does, but it needs Docker, runs Linux only, and needs each recording folder and the state directory mounted into the container: the opposite of "one binary, no Docker".
- **One bundle with all four binaries:** one package, but 230 MB to download, half of it for another OS.
- **A launcher that downloads the binary on first start:** a 30 kB bundle, but the first start downloads 55 MB while the client waits, and the client's checksum no longer covers what runs.

## Consequences

- A user of a bundle-aware client (Claude Desktop) installs Wise Bucket in one click and picks recording folders in its settings, without a terminal. Wise Bucket's other commands stay inside the bundle; the shell installer remains the way to get `wisebucket` on the `PATH`.
- Each release attaches two more assets of about 110 MB each.
- Windows is not offered as a bundle; WSL2 stays the way there.
- Bundles are not signed (`mcpb sign`), and the macOS binaries are not notarized: the client's SHA-256 check is the integrity guarantee.
- The registry is in preview: a reset or a schema change may need a new `server.json` and a re-run of the workflow.
