# FolioTrail 原生版

当前是 v2-rust 分支的 Windows 测试版。解压后将三个 exe 放在同一目录，双击 app-win.exe。首次使用请先用非重要文件试用。无须注册为默认文件管理器。

## 操作

- Ctrl+L 编辑地址，Alt+左右键前进后退，Alt+上箭头进入上级，F5 刷新。Ctrl+T 新标签，Ctrl+W 关闭，Ctrl+\ 切换双栏。
- Ctrl+F 筛选当前目录，Ctrl+K 搜索。空格预览。F2 编辑主文件名，Tab 正向连续重命名，Shift+Tab 反向。
- Ctrl+Shift+N 新建目录。Ctrl+C、X、V 用于内部复制、剪切、粘贴。跨栏拖放默认复制。Ctrl+Shift+V 从系统剪贴板导入实体文件，始终按复制处理。冲突保留双方。
- Ctrl+Shift+B 将选中项压缩为 ZIP。选中 ZIP、TAR 或 TGZ 后按 Ctrl+Shift+E 解压到新文件夹。已有同名文件会中止解压。展开上限为 64 GiB。
- Ctrl+Shift+P 暂停或恢复队首任务。Ctrl+Shift+K 请求取消。系统调用、校验及归档扫描期间可能延迟响应。
- Del 请求系统回收。Shift+Delete 会请求永久删除，必须在提示有效且选择未变时按 Ctrl+Shift+Enter 确认，Esc 取消。永久删除不可撤销。
- 新建目录遇到拒绝访问时可以申请 UAC。提权助手只允许确认后新建名为 New Folder 的空目录，不能自动撤销。

## 数据保护及恢复

Ctrl+J 分页查看最近 60 条日志的相对时间、状态和路径，每条最多显示三个项目，长路径可能截断。Ctrl+Z 撤销，Ctrl+Y 重做。复制撤销会把副本改名保存在同级的 .foliotrail-undo-*，仍占用磁盘。新建目录撤销要求目录身份匹配且仍为空。校验拒绝时请检查文件及目录变化，避免强行删除。

默认日志在 %LOCALAPPDATA%\FolioTrail\undo.redb。可通过 FOLIOTRAIL_PROFILE 指定独立目录。请保留日志和恢复文件。中断时 .foliotrail-part-* 可能不完整，应与来源逐项核实。未完成的撤销事务会隔离，当前无自动续传。部分失败的批次可能留有已复制的文件，无法整批撤销。不要将本版本作为唯一备份工具，尤其涉及 NTFS 备用流、权限和稀疏文件时。

## 构建和验证

在 Windows MSVC 开发环境进入仓库，执行以下命令。

~~~powershell
cargo build --release -p app-win -p shell-host-win -p elev-worker-win
.\target\release\app-win.exe "$PWD\crates" "$PWD\tests"
cargo test --workspace
python tests/torture/gui_windows.py target/release/app-win.exe
~~~

[验收记录](ACCEPTANCE.md) 包含逐项差距和实测范围。[英文说明](README.md) 包含 macOS 构建方式及插件接口。
