# 0043. Releases tag themselves

**Date:** 2026-12-17 · **Status:** Accepted

## Context

A release started when someone pushed a `vX.Y.Z` tag on the merge commit of the release pull request into `main`. Claude sessions prepare and merge releases but cannot push tags: the git proxy refuses it, and creating the tag through the GitHub API is refused too. So every release waited for the maintainer to tag it by hand on their own machine.

## Decision

The `tag-release` workflow runs when a `release/X.Y.Z` or `hotfix/X.Y.Z` pull request merges into `main`. It checks that the branch name, the `[workspace.package]` version in `Cargo.toml` and a `## [X.Y.Z]` section of `CHANGELOG.md` agree, pushes an annotated `vX.Y.Z` tag on the merge commit with `GITHUB_TOKEN`, and starts the `release` workflow with a `workflow_dispatch` on that tag.

A tag pushed with `GITHUB_TOKEN` starts no workflow, so dist's `dispatch-releases = true` makes `release` start from a `workflow_dispatch` (with the tag as input) instead of a tag push. It can also be run by hand on `main` to retry: an existing tag on the same commit is kept, and a tag with a GitHub release already is left alone.

## Alternatives

- **A personal access token or GitHub App token** to push the tag, so the tag push starts `release` as before: a secret to create, scope and renew, for no gain over a dispatch.
- **Keep tagging by hand:** every release waits on the maintainer's machine.
- **Edit the generated `release.yml`** to add `workflow_call`: `dist generate` would undo it.

## Consequences

Merging the release pull request is the one step that releases. A tag pushed by hand no longer publishes anything: run `tag-release` instead. The workflow fires only once it is on `main`, so the first release that carries it is the first to tag itself.
