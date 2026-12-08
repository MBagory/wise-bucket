# 0039. Maintainer commits directly on develop

**Date:** 2026-12-08 · **Status:** Accepted (supersedes [0031](0031-gitflow-and-semver.md) for feature branches)

## Context

[0031](0031-gitflow-and-semver.md) has every change start on a `feature/<name>` branch and reach `develop` by pull request. Wise Bucket has one maintainer: each such branch and pull request is opened, reviewed and merged by the same person.

## Decision

- **The maintainer commits and pushes directly on `develop`**, without `feature/<name>` branches or pull requests.
- Contributors and Dependabot still open pull requests against `develop`.
- `main`, `release/X.Y.Z`, `hotfix/X.Y.Z`, merge commits into `main` and the versioning rules of 0031 stay.

## Alternatives

- **Feature branches for every change (0031):** a review step with no second reviewer.

## Consequences

- `develop` receives unreviewed commits; the CI gate runs on each push.
- Returning to feature branches takes a new ADR, for example when a second maintainer joins.
