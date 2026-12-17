import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var bridge: EngineBridge?
    private var mainWindow: MainWindowController?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let rawArgs = Array(CommandLine.arguments.dropFirst())
        var snapshotPath: String?
        var forceDark: Bool?
        var forceDual: Bool?
        var forcePreview: Bool?
        var selectRow: Int?
        var pathArgs: [String] = []

        var i = 0
        while i < rawArgs.count {
            switch rawArgs[i] {
            case "--snapshot":
                if i + 1 < rawArgs.count {
                    snapshotPath = rawArgs[i + 1]
                    i += 2
                    continue
                }
            case "--lang":
                if i + 1 < rawArgs.count {
                    if let lang = AppLanguage(rawValue: rawArgs[i + 1]) {
                        L10n.current = lang
                    }
                    i += 2
                    continue
                }
            case "--dark": forceDark = true
            case "--light": forceDark = false
            case "--dual": forceDual = true
            case "--single": forceDual = false
            case "--preview": forcePreview = true
            case "--select":
                if i + 1 < rawArgs.count {
                    selectRow = Int(rawArgs[i + 1])
                    i += 2
                    continue
                }
            default:
                if !rawArgs[i].hasPrefix("--") {
                    pathArgs.append(rawArgs[i])
                }
            }
            i += 1
        }

        let ud = UserDefaults.standard
        let savedLeft = ud.string(forKey: "ft.lastLeftPath").flatMap {
            FileManager.default.fileExists(atPath: $0) ? $0 : nil
        }
        let savedRight = ud.string(forKey: "ft.lastRightPath").flatMap {
            FileManager.default.fileExists(atPath: $0) ? $0 : nil
        }
        let leftPath = pathArgs.first ?? savedLeft
        let rightPath = (pathArgs.count > 1 ? pathArgs[1] : nil) ?? savedRight

        let engine = EngineBridge(leftPath: leftPath, rightPath: rightPath)
        self.bridge = engine

        let wc = MainWindowController(bridge: engine)
        self.mainWindow = wc
        wc.onLanguageChanged = { [weak self, weak wc] in
            guard let self, let wc else { return }
            self.installMainMenu(controller: wc)
        }
        installMainMenu(controller: wc)

        wc.showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)

        if let outPath = snapshotPath {
            wc.applySnapshotOptions(dark: forceDark, dual: forceDual, preview: forcePreview, selectRow: selectRow)
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.2) {
                wc.captureWindowPNG(to: outPath)
                NSApp.terminate(nil)
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    private func installMainMenu(controller: MainWindowController) {
        let mainMenu = NSMenu()

        // App menu
        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: L10n.t("关于 FolioTrail", "About FolioTrail"), action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: L10n.t("退出 FolioTrail", "Quit FolioTrail"), action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        // File menu
        let fileItem = NSMenuItem()
        let fileMenu = NSMenu(title: L10n.t("文件", "File"))
        addItem(fileMenu, L10n.t("新建标签页", "New Tab"), target: controller, action: #selector(MainWindowController.actNewTab), key: "t")
        addItem(fileMenu, L10n.t("重新打开关闭的标签页", "Reopen Closed Tab"), target: controller, action: #selector(MainWindowController.actReopenClosedTab), key: "T")
        addItem(fileMenu, L10n.t("新建文件夹", "New Folder"), target: controller, action: #selector(MainWindowController.actNewFolder), key: "N")
        fileMenu.addItem(.separator())
        addItem(fileMenu, L10n.t("批量重命名…", "Batch Rename…"), target: controller, action: #selector(MainWindowController.actBatchRename), key: "R")
        addItem(fileMenu, L10n.t("快速查看", "Quick Look"), target: controller, action: #selector(MainWindowController.actToggleQuickLook), key: "")
        fileItem.submenu = fileMenu
        mainMenu.addItem(fileItem)

        // Edit menu
        let editItem = NSMenuItem()
        let editMenu = NSMenu(title: L10n.t("编辑", "Edit"))
        addItem(editMenu, L10n.t("撤销", "Undo"), target: controller, action: #selector(MainWindowController.actUndo), key: "z")
        addItem(editMenu, L10n.t("重做", "Redo"), target: controller, action: #selector(MainWindowController.actRedo), key: "Z")
        editItem.submenu = editMenu
        mainMenu.addItem(editItem)

        // View menu
        let viewItem = NSMenuItem()
        let viewMenu = NSMenu(title: L10n.t("显示", "View"))
        addItem(viewMenu, L10n.t("显示 / 隐藏边栏", "Toggle Sidebar"), target: controller, action: #selector(MainWindowController.actToggleSidebar), key: "b")
        addItem(viewMenu, L10n.t("切换双栏分屏视图", "Toggle Dual Pane"), target: controller, action: #selector(MainWindowController.actToggleDualPane), key: "\\")
        addItem(viewMenu, L10n.t("显示 / 隐藏预览栏", "Toggle Preview Pane"), target: controller, action: #selector(MainWindowController.actTogglePreview), key: "")
        viewMenu.addItem(.separator())
        addItem(viewMenu, L10n.t("切换视图模式", "Cycle View Mode"), target: controller, action: #selector(MainWindowController.actCycleViewMode), key: "")
        addItem(viewMenu, L10n.t("显示 / 隐藏点文件", "Toggle Hidden Files"), target: controller, action: #selector(MainWindowController.actToggleHidden), key: ".")
        addItem(viewMenu, L10n.t("切换行高密度", "Cycle Row Density"), target: controller, action: #selector(MainWindowController.actCycleDensity), key: "")
        addItem(viewMenu, L10n.t("切换深色 / 浅色外观", "Toggle Dark / Light Theme"), target: controller, action: #selector(MainWindowController.actToggleTheme), key: "")
        viewMenu.addItem(.separator())
        addItem(viewMenu, L10n.t("切换语言：English", "Switch Language: 简体中文"), target: controller, action: #selector(MainWindowController.actToggleLanguage), key: "")
        viewItem.submenu = viewMenu
        mainMenu.addItem(viewItem)

        // Go menu
        let goItem = NSMenuItem()
        let goMenu = NSMenu(title: L10n.t("前往", "Go"))
        addItem(goMenu, L10n.t("后退", "Back"), target: controller, action: #selector(MainWindowController.actGoBack), key: "[")
        addItem(goMenu, L10n.t("前进", "Forward"), target: controller, action: #selector(MainWindowController.actGoForward), key: "]")
        addItem(goMenu, L10n.t("上层文件夹", "Enclosing Folder (Up)"), target: controller, action: #selector(MainWindowController.actGoUp), key: "")
        goMenu.addItem(.separator())
        addItem(goMenu, L10n.t("全局极速搜索", "Instant Search (Files)"), target: controller, action: #selector(MainWindowController.actOpenCommandPalette), key: "k")
        addItem(goMenu, L10n.t("命令启动器 (>)", "Command Launcher (>)"), target: controller, action: #selector(MainWindowController.actOpenCommandLauncher), key: "P")
        goItem.submenu = goMenu
        mainMenu.addItem(goItem)

        NSApp.mainMenu = mainMenu
    }

    private func addItem(_ menu: NSMenu, _ title: String, target: AnyObject, action: Selector, key: String) {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = target
        menu.addItem(item)
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let delegate = AppDelegate()
    app.delegate = delegate
    app.run()
}
