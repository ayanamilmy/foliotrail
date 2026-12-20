# Reporting a security problem

[Report privately on GitHub](https://github.com/ayanamilmy/foliotrail/security/advisories/new). 请用这个入口私下报告安全问题，中文或英文都可以。

If a file can make FolioTrail write outside the chosen folder, expose clipboard data, or run unexpected code, keep the reproduction out of public issues. Include the release or commit, OS build, steps with disposable data, what you expected, and what crossed the boundary. Replace private paths and clipboard contents with synthetic examples. Do not attach credentials, personal files or full logs.

The current alpha is the first target for fixes. There is no backport commitment for older alphas. If the issue affects an older build, include its version without repeating a destructive operation on your own files.

## Before testing

- Use temporary folders and keep a separate backup. History needs an earlier checkpoint. A matching file can be a hard link.
- Windows builds are unsigned. The macOS app is ad hoc signed and not notarized. A checksum from the same release detects a mismatched download but cannot establish publisher identity.
- The Windows assistant can create a temporary PNG. Verify the destination before confirming Open. A website can start uploading immediately after selection.
