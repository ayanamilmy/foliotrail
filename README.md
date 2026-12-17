# FolioTrail 1.0

[English](README.en.md) · [使用说明](GUIDE.md) · [实测结果](TESTS.md)

原生 Qt 双栏文件管理器，支持可恢复的多来源合并、离线盘库和旧盘只读核验。无需账号，不上传索引，无遥测。项目代码采用 MIT 许可，第三方组件各自遵循原许可。

## 启动

- Windows 11 解压完整目录，运行 FolioTrail.exe。请保留旁边的 _internal。
- Linux x86-64 在 Ubuntu 24.04 兼容环境下解压，执行 `./FolioTrail/FolioTrail`。使用 Wayland 时可执行 `QT_QPA_PLATFORM=wayland ./FolioTrail/FolioTrail`。X11 需系统提供 Qt XCB 依赖，详见使用说明。
- macOS 需从源码运行或本机构建，未实测。界面为中文。
- 在命令后传两个目录路径可指定双栏起点，无参数启动恢复上次正常关闭时的标签。

## 源码运行和验证

使用 Python 3.12 或 3.13。先在项目根目录运行以下命令。Windows 通过 `.venv\Scripts\Activate.ps1` 激活，macOS 和 Linux 使用 `source .venv/bin/activate`。

```sh
python -m venv .venv
```

激活后运行以下命令。

```sh
python -m pip install -r requirements.txt
python app.py
python -m unittest -v
python bench.py 20000
python -m pip install pyinstaller==6.22.3
python build.py
python smoke.py dist
```

构建输出在 dist。已有同名程序时请将新目录作为 build.py 的参数传入。CI 配置覆盖三个系统，未连接远端执行。

## 先了解这些边界

合并只向全新目录或本机识别的未完成目标写入。普通移动限同卷，跨卷请复制。自动撤销限通过检查的单文件操作。回收站失败时停止，不做永久删除。

只复制普通文件数据流和目录结构，不保证 ACL、时间戳、硬链接、稀疏结构、扩展属性或备用流。仅用于可信、稳定的本地目录，无法防御恶意并发替换。索引和核验均不提供清盘授权，异卷也可能在同一块物理盘上。
