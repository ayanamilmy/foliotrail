import AppKit

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var bridge: EngineBridge?
    private var mainWindow: MainWindowController?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let args = Array(CommandLine.arguments.dropFirst())
        let leftPath = args.first
        let rightPath = args.count > 1 ? args[1] : nil

        let engine = EngineBridge(leftPath: leftPath, rightPath: rightPath)
        self.bridge = engine

        let wc = MainWindowController(bridge: engine)
        self.mainWindow = wc
        installMainMenu(controller: wc)

        wc.showWindow(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    private func installMainMenu(controller: MainWindowController) {
        let mainMenu = NSMenu()

        // App menu
        let appItem = NSMenuItem()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "About FolioTrail", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit FolioTrail", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        mainMenu.addItem(appItem)

        // File menu
        let fileItem = NSMenuItem()
        let fileMenu = NSMenu(title: "File")
        addItem(fileMenu, "New Tab", target: controller, action: #selector(MainWindowController.actNewTab), key: "t")
        addItem(fileMenu, "Reopen Closed Tab", target: controller, action: #selector(MainWindowController.actReopenClosedTab), key: "T")
        addItem(fileMenu, "New Folder", target: controller, action: #selector(MainWindowController.actNewFolder), key: "N")
        fileItem.submenu = fileMenu
        mainMenu.addItem(fileItem)

        // Edit menu
        let editItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        addItem(editMenu, "Undo", target: controller, action: #selector(MainWindowController.actUndo), key: "z")
        addItem(editMenu, "Redo", target: controller, action: #selector(MainWindowController.actRedo), key: "Z")
        editItem.submenu = editMenu
        mainMenu.addItem(editItem)

        // View menu
        let viewItem = NSMenuItem()
        let viewMenu = NSMenu(title: "View")
        addItem(viewMenu, "Toggle Sidebar", target: controller, action: #selector(MainWindowController.actToggleSidebar), key: "b")
        addItem(viewMenu, "Toggle Dual Pane", target: controller, action: #selector(MainWindowController.actToggleDualPane), key: "\\")
        addItem(viewMenu, "Toggle Preview Pane", target: controller, action: #selector(MainWindowController.actTogglePreview), key: "")
        addItem(viewMenu, "Cycle View Mode", target: controller, action: #selector(MainWindowController.actCycleViewMode), key: "")
        addItem(viewMenu, "Cycle Row Density", target: controller, action: #selector(MainWindowController.actCycleDensity), key: "")
        addItem(viewMenu, "Toggle Dark / Light Theme", target: controller, action: #selector(MainWindowController.actToggleTheme), key: "")
        viewItem.submenu = viewMenu
        mainMenu.addItem(viewItem)

        // Go menu
        let goItem = NSMenuItem()
        let goMenu = NSMenu(title: "Go")
        addItem(goMenu, "Back", target: controller, action: #selector(MainWindowController.actGoBack), key: "[")
        addItem(goMenu, "Forward", target: controller, action: #selector(MainWindowController.actGoForward), key: "]")
        addItem(goMenu, "Enclosing Folder (Up)", target: controller, action: #selector(MainWindowController.actGoUp), key: "")
        addItem(goMenu, "Instant Search (Command Palette)", target: controller, action: #selector(MainWindowController.actOpenCommandPalette), key: "k")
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

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = AppDelegate()
app.delegate = delegate
app.run()
