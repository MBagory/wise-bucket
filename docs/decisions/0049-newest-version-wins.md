# 0049. The newest installed version wins, and files reach the disk before they count

**Date:** 2027-01-01 · **Status:** Accepted (updates [0012](0012-trade-storage-for-query-speed.md))

## Context

Every Wise Bucket of a computer uses the same store. An extraction is named after its `EXTRACTOR_VERSION`, and publishing one deletes the others of that recording. Two installed versions, such as the Claude Desktop bundle and the command line, therefore deleted each other's extractions each time a session looked for recordings, without end.

Extracted files were also not forced to the disk before the rename that publishes them. A power cut just after could leave empty files in a directory that looks complete, which nothing would extract again.

## Decision

- **Each published directory names its version**, in the file `extractor_version`, failures included. A directory without one counts as older.
- **An older version leaves a newer one's result alone**, even when the recording has changed since. It shows the recording as `failed`, with an error asking to be updated.
- **Files are synced before the rename.** On macOS each file goes to the drive, and the drive's cache is emptied once at the end rather than for each file.

The first rule was checked in TLA+ on two sessions of different versions, a changing file and a killed extraction: in every order of events, no newer result is removed. With an unchanged file and no crash, each version extracts it once at most.

## Alternatives

- **A copy per version:** both versions work, for up to twice the disk space and extraction time.
- **The older version reads the newer one's extraction:** a new version number means the content changed, so an older one could misread it without a word.

## Consequences

- Versions up to 0.4.1 don't know the rule, and still replace newer extractions until they are updated.
- Going back to an older version for good means deleting the store.
- Syncing took about 10 ms per recording on 8 PX4 flights of 2 to 13 MB, on a Linux virtual machine. It was not measured on macOS, nor on a hard disk.
- `METRICS_VERSION` has no such rule. It has never changed; raising it alone would make two versions replace each other's metrics.
