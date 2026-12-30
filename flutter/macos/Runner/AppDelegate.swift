import Cocoa
import FlutterMacOS

class DockRemoteTabMenu: NSObject {
    static let shared = DockRemoteTabMenu()

    private struct TabItem {
        let id: String
        let label: String
    }

    private struct WindowTabs {
        weak var window: NSWindow?
        var channel: FlutterMethodChannel
        var selected: String
        var tabs: [TabItem]
    }

    private var windows: [Int: WindowTabs] = [:]
    private var windowOrder: [Int] = []

    private override init() {
        super.init()
    }

    func update(
        windowId: Int,
        window: NSWindow?,
        channel: FlutterMethodChannel,
        selected: String,
        rawTabs: [[String: Any]]
    ) {
        let tabs: [TabItem] = rawTabs.compactMap { entry in
            guard let id = entry["id"] as? String, !id.isEmpty else { return nil }
            let trimmed = (entry["label"] as? String)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return TabItem(id: id, label: trimmed.isEmpty ? id : trimmed)
        }

        if tabs.isEmpty {
            if let oldWindow = windows[windowId]?.window ?? window {
                oldWindow.isExcludedFromWindowsMenu = false
            }
            windows.removeValue(forKey: windowId)
            windowOrder.removeAll { $0 == windowId }
            return
        }

        if !windowOrder.contains(windowId) {
            windowOrder.append(windowId)
        }
        window?.isExcludedFromWindowsMenu = true
        windows[windowId] = WindowTabs(
            window: window,
            channel: channel,
            selected: selected,
            tabs: tabs
        )
    }

    func buildDockMenu() -> NSMenu? {
        windowOrder.removeAll { id in
            guard let entry = windows[id], entry.window != nil, !entry.tabs.isEmpty else {
                windows.removeValue(forKey: id)
                return true
            }
            return false
        }

        let menu = NSMenu()
        for windowId in windowOrder {
            guard let entry = windows[windowId], entry.window != nil else {
                continue
            }
            for tab in entry.tabs {
                let item = NSMenuItem(
                    title: tab.label,
                    action: #selector(onSelectDockTab(_:)),
                    keyEquivalent: ""
                )
                item.target = self
                item.representedObject = [
                    "windowId": windowId,
                    "tabId": tab.id,
                ]
                item.state = (tab.id == entry.selected) ? .on : .off
                if #available(macOS 11.0, *) {
                    item.image = NSImage(
                        systemSymbolName: "macwindow",
                        accessibilityDescription: nil
                    )
                }
                menu.addItem(item)
            }
        }
        return menu.items.isEmpty ? nil : menu
    }

    @objc private func onSelectDockTab(_ sender: NSMenuItem) {
        guard let payload = sender.representedObject as? [String: Any],
              let windowId = payload["windowId"] as? Int,
              let tabId = payload["tabId"] as? String,
              let entry = windows[windowId],
              let win = entry.window else {
            return
        }
        if NSApplication.shared.isHidden {
            NSApplication.shared.unhide(nil)
        }
        NSApplication.shared.activate(ignoringOtherApps: true)
        if win.isMiniaturized {
            win.deminiaturize(nil)
        }
        win.makeKeyAndOrderFront(nil)
        entry.channel.invokeMethod("selectDockRemoteTab", arguments: tabId)
    }
}

@main
class AppDelegate: FlutterAppDelegate {
    var launched = false;
  override func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
      dummy_method_to_enforce_bundling()
    // https://github.com/leanflutter/window_manager/issues/214
    return false
  }
    
    override func applicationShouldOpenUntitledFile(_ sender: NSApplication) -> Bool {
        if (launched) {
            handle_applicationShouldOpenUntitledFile();
        }
        return true
    }
    
    override func applicationDidFinishLaunching(_ aNotification: Notification) {
        launched = true;
        NSApplication.shared.activate(ignoringOtherApps: true);
    }

    override func applicationDockMenu(_ sender: NSApplication) -> NSMenu? {
        return DockRemoteTabMenu.shared.buildDockMenu()
    }
}
