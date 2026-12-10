#!/bin/sh
# Builds the MCP bundles of a release from its published binaries, and writes
# server.json for the MCP Registry with their checksums (ADR 0043).
#
#   packaging/mcpb/build.sh 0.4.0 [OUT_DIR]
#
# OUT_DIR (default target/mcpb) receives wisebucket-mcp-macos.mcpb,
# wisebucket-mcp-linux.mcpb and server.json. Needs curl, jq and the mcpb CLI
# (npm install -g @anthropic-ai/mcpb).
set -eu

version=${1:?usage: build.sh VERSION [OUT_DIR]}
out=${2:-target/mcpb}
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../.." && pwd)
base="https://github.com/MBagory/wise-bucket/releases/download/v$version"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"
out=$(CDPATH='' cd -- "$out" && pwd)

# bundle OS PLATFORM TARGET...: one bundle per OS, with a binary per CPU
bundle() {
  os=$1 platform=$2
  shift 2
  dir="$work/$os"
  mkdir -p "$dir/server"
  for target in "$@"; do
    arch=${target%%-*}
    curl --fail --location --silent --show-error --output "$work/$target.tar.gz" \
      "$base/wisebucket-$target.tar.gz"
    curl --fail --location --silent --show-error --output "$work/$target.tar.gz.sha256" \
      "$base/wisebucket-$target.tar.gz.sha256"
    (cd "$work" && sed "s| .*| $target.tar.gz|" "$target.tar.gz.sha256" | sha256sum -c - >&2)
    mkdir -p "$dir/server/bin/$arch"
    tar -xzf "$work/$target.tar.gz" -C "$work"
    mv "$work/wisebucket-$target/wisebucket" "$dir/server/bin/$arch/wisebucket"
    cp "$work/wisebucket-$target/LICENSE" "$work/wisebucket-$target/README.md" "$dir/"
    rm -rf "$work/wisebucket-$target" "$work/$target.tar.gz"*
  done
  cp "$here/wisebucket" "$dir/server/wisebucket"
  cp "$here/icon.png" "$dir/icon.png"
  jq --arg v "$version" --arg p "$platform" \
    '.version = $v | .compatibility.platforms = [$p]' \
    "$here/manifest.json" >"$dir/manifest.json"
  mcpb validate "$dir/manifest.json" >&2
  mcpb pack "$dir" "$out/wisebucket-mcp-$os.mcpb" >&2
  rm -rf "$dir"
}

bundle macos darwin aarch64-apple-darwin x86_64-apple-darwin
bundle linux linux aarch64-unknown-linux-musl x86_64-unknown-linux-musl

sha() { sha256sum "$out/wisebucket-mcp-$1.mcpb" | cut -d ' ' -f 1; }
jq --arg v "$version" --arg base "$base" --arg mac "$(sha macos)" --arg linux "$(sha linux)" '
  .version = $v
  | .packages = [
      {os: "macos", sha: $mac}, {os: "linux", sha: $linux}
      | {registryType: "mcpb",
         identifier: "\($base)/wisebucket-mcp-\(.os).mcpb",
         version: $v,
         fileSha256: .sha,
         transport: {type: "stdio"}}
    ]' "$root/server.json" >"$out/server.json"
echo "$out" >&2
ls -l "$out" >&2
