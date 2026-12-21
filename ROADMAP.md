# Where testing helps most · 测试路线图

These are investigation priorities for the alpha. Dates depend on reproducible results.

| Priority | Test with disposable data | Evidence needed |
| --- | --- | --- |
| 1 · Windows Open dialog | Attach the assistant, fill a screenshot of a blank test document, then cancel. Repeat with a local test form and confirm. | Windows build, host app, whether the expected image was selected, and whether Cancel left the input empty. [Test steps](docs/acceptance/DIALOG_ASSISTANT_AND_COMPARE.md) |
| 2 · Folder navigation | Open a folder with spaces and Chinese characters in a FolioTrail tab. Try jumping there from Open and Save As. | Report each dialog separately. Confirm the directory changed without opening or saving a file, or describe the fallback. |
| 3 · Folder comparison | Run the [sample](docs/demo/README.md), then put back one missing file under a new name. | 381 relocated and 9 missing. Next case to document is an edited photo at the old path with its original elsewhere. |
| 4 · Recovery | Save a checkpoint in a scratch folder on Windows, overwrite one file, restore it, then undo. | Compare file contents after both operations. [History guide](docs/FILE_HISTORY.md) |

[Share a result](https://github.com/ayanamilmy/foliotrail/issues/new?template=field_test.md) if it adds a new environment or reproduction. Add to an existing thread when possible. 中文反馈欢迎附系统版本、应用名称和复现步骤。请勿上传私人文件。

See [tested behavior](docs/dev/ACCEPTANCE.md) and [release history](CHANGELOG.md). The [parity matrix](docs/dev/PARITY_MATRIX.md) describes longer-term goals.
