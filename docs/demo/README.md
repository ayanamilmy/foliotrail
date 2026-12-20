# FolioTrail · 1,000 vs 1,000

[下载离线样本 / Download the offline kit](FolioTrail-Demo.zip?raw=1)

解压后用桌面浏览器打开 `index.html`。点击四个分类查看路径。想复算时，点“试试我的文件夹”，左选 `old`，右选 `backup`，然后开始核对。若浏览器提示上传，先确认地址以 `file://` 开头且文件来自本项目。页面没有服务器、分析脚本或外部依赖。不要选择私密目录。

Extract the ZIP and open `index.html` in a desktop browser. Click a category to inspect paths. To recompute, choose **Check my folders**, select `old` on the left and `backup` on the right, then **Compare**. Browsers may call this an upload. Verify you opened the local copy from this project before selecting folders. The page has no server, analytics or external dependencies.

| Category / 分类 | Count | Example |
|---|---:|---|
| Same path and bytes / 原位相同 | 600 | report-0001.txt |
| Moved / 改名或移位 | 380 | report-0601.txt → rearranged/new-0601.txt |
| Changed / 内容不同 | 10 | report-0981.txt |
| Missing / 未找到 | 10 | report-0991.txt |

The direction matters. The right side includes 10 unrelated files. Both sides contain 19,000 bytes of file data. The web page checks contents, not physical independence. It cannot see omitted files or identify hard links. Never use a match as permission to delete an original.

右侧多了 10 个无关文件。两边的文件内容分别合计 19,000 字节。网页按左侧逐项查找，无法识别硬链接和浏览器未提供的文件。请保留原件。

## Reproduce from source

From the repository root, use Python 3, Node 20+ and Rust. Use a fresh directory for the sample.

```sh
python3 tests/torture/folder_demo.py --create target/folder-sample
cargo run --quiet -p core-ops --bin trail -- compare "$PWD/target/folder-sample/old" "$PWD/target/folder-sample/backup" > target/report.json
node tests/torture/folder_demo.mjs target/folder-sample target/report.json
```

Rebuild the downloadable archive with `python3 tests/torture/folder_demo.py --pack docs/demo/FolioTrail-Demo.zip`. Serve only the demo directory if previewing on a static host. The project runs offline without a deployment.

[GitHub · ayanamilmy/foliotrail](https://github.com/ayanamilmy/foliotrail)
