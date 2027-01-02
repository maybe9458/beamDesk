import Cocoa
import AVFoundation
import CoreVideo
import FlutterMacOS
import desktop_multi_window
// import bitsdojo_window_macos

import desktop_drop
import device_info_plus
import flutter_custom_cursor
import package_info_plus
import path_provider_foundation
import screen_retriever
import sqflite
// import tray_manager
import uni_links_desktop
import url_launcher_macos
import wakelock_plus
import window_manager
import window_size
import texture_rgba_renderer

// Global state for relative mouse mode
// All properties and methods must be accessed on the main thread since they
// interact with NSEvent monitors, CoreGraphics APIs, and Flutter channels.
// Note: We avoid @MainActor to maintain macOS 10.14 compatibility.
class RelativeMouseState {
    static let shared = RelativeMouseState()

    var enabled = false
    var eventMonitor: Any?
    var deltaChannel: FlutterMethodChannel?
    var accumulatedDeltaX: CGFloat = 0
    var accumulatedDeltaY: CGFloat = 0

    private init() {}
}

class MainFlutterWindow: NSWindow {
    private static let fullscreenWorkAreaSizes = NSMapTable<NSWindow, NSValue>(
        keyOptions: [.weakMemory, .objectPointerPersonality],
        valueOptions: .strongMemory
    )
    private static let fullscreenObserver = NotificationCenter.default.addObserver(
        forName: NSWindow.willEnterFullScreenNotification,
        object: nil,
        queue: .main
    ) { notification in
        guard let window = notification.object as? NSWindow,
              let screen = window.screen else {
            return
        }
        fullscreenWorkAreaSizes.setObject(
            NSValue(size: screen.visibleFrame.size),
            forKey: window
        )
    }

    override func awakeFromNib() {
        rustdesk_core_main();
        _ = MainFlutterWindow.fullscreenObserver
        let flutterViewController = FlutterViewController.init()
        let windowFrame = self.frame
        self.contentViewController = flutterViewController
        self.setFrame(windowFrame, display: true)
        // register self method handler
        let registrar = flutterViewController.registrar(forPlugin: "RustDeskPlugin")
        setMethodHandler(registrar: registrar)
        RemoteDropSenderController.shared.attach(registrar: registrar)
        MacosGpuTexturePlugin.register(with: flutterViewController.registrar(forPlugin: "MacosGpuTexturePlugin"))

        RegisterGeneratedPlugins(registry: flutterViewController)

        FlutterMultiWindowPlugin.setOnWindowCreatedCallback { controller in
            // Register the plugin which you want access from other isolate.
            // DesktopLifecyclePlugin.register(with: controller.registrar(forPlugin: "DesktopLifecyclePlugin"))
            // Note: copy below from above RegisterGeneratedPlugins
            self.setMethodHandler(registrar: controller.registrar(forPlugin: "RustDeskPlugin"))
            // desktop_drop 0.4.4 attaches its DropTarget only to mainFlutterWindow,
            // leaving secondary windows (RemotePage / FileManagerPage) unable to accept drops.
            SubWindowDropTargetView.attach(to: controller)
            DeviceInfoPlusMacosPlugin.register(with: controller.registrar(forPlugin: "DeviceInfoPlusMacosPlugin"))
            FlutterCustomCursorPlugin.register(with: controller.registrar(forPlugin: "FlutterCustomCursorPlugin"))
            FPPPackageInfoPlusPlugin.register(with: controller.registrar(forPlugin: "FPPPackageInfoPlusPlugin"))
            PathProviderPlugin.register(with: controller.registrar(forPlugin: "PathProviderPlugin"))
            SqflitePlugin.register(with: controller.registrar(forPlugin: "SqflitePlugin"))
            // TrayManagerPlugin.register(with: controller.registrar(forPlugin: "TrayManagerPlugin"))
            UniLinksDesktopPlugin.register(with: controller.registrar(forPlugin: "UniLinksDesktopPlugin"))
            UrlLauncherPlugin.register(with: controller.registrar(forPlugin: "UrlLauncherPlugin"))
            WakelockPlusMacosPlugin.register(with: controller.registrar(forPlugin: "WakelockPlusMacosPlugin"))
            WindowSizePlugin.register(with: controller.registrar(forPlugin: "WindowSizePlugin"))
            TextureRgbaRendererPlugin.register(with: controller.registrar(forPlugin: "TextureRgbaRendererPlugin"))
            MacosGpuTexturePlugin.register(with: controller.registrar(forPlugin: "MacosGpuTexturePlugin"))
        }

        super.awakeFromNib()
    }

    override public func order(_ place: NSWindow.OrderingMode, relativeTo otherWin: Int) {
        super.order(place, relativeTo: otherWin)
        hiddenWindowAtLaunch()
    }

    /// Override window theme.
    public func setWindowInterfaceMode(window: NSWindow, themeName: String) {
        window.appearance = NSAppearance(named: themeName == "light" ? .aqua : .darkAqua)
    }

    private func enableNativeRelativeMouseMode(channel: FlutterMethodChannel) -> Bool {
        assert(Thread.isMainThread, "enableNativeRelativeMouseMode must be called on the main thread")
        let state = RelativeMouseState.shared
        if state.enabled {
            // Already enabled: update the channel so this caller receives deltas.
            state.deltaChannel = channel
            return true
        }

        // Dissociate mouse from cursor position - this locks the cursor in place
        // Do this FIRST before setting any state
        let result = CGAssociateMouseAndMouseCursorPosition(0)
        if result != CGError.success {
            NSLog("[RustDesk] Failed to dissociate mouse from cursor position: %d", result.rawValue)
            return false
        }

        // Only set state after CG call succeeds
        state.deltaChannel = channel
        state.accumulatedDeltaX = 0
        state.accumulatedDeltaY = 0

        // Add local event monitor to capture mouse delta.
        // Note: Local event monitors are always called on the main thread,
        // so accessing main-thread-only state is safe here.
        state.eventMonitor = NSEvent.addLocalMonitorForEvents(matching: [.mouseMoved, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged]) { [weak state] event in
            guard let state = state else { return event }
            // Guard against race: mode may be disabled between weak capture and this check.
            guard state.enabled else { return event }
            let deltaX = event.deltaX
            let deltaY = event.deltaY

            if deltaX != 0 || deltaY != 0 {
                // Accumulate delta (main thread only - NSEvent local monitors always run on main thread)
                state.accumulatedDeltaX += deltaX
                state.accumulatedDeltaY += deltaY

                // Only send if we have integer movement
                let intX = Int(state.accumulatedDeltaX)
                let intY = Int(state.accumulatedDeltaY)

                if intX != 0 || intY != 0 {
                    state.accumulatedDeltaX -= CGFloat(intX)
                    state.accumulatedDeltaY -= CGFloat(intY)

                    // Send delta to Flutter (already on main thread)
                    state.deltaChannel?.invokeMethod("onMouseDelta", arguments: ["dx": intX, "dy": intY])
                }
            }

            return event
        }

        // Check if monitor was created successfully
        if state.eventMonitor == nil {
            NSLog("[RustDesk] Failed to create event monitor for relative mouse mode")
            // Re-associate mouse since we failed
            CGAssociateMouseAndMouseCursorPosition(1)
            state.deltaChannel = nil
            return false
        }

        // Set enabled LAST after everything succeeds
        state.enabled = true
        return true
    }

    private func disableNativeRelativeMouseMode() {
        assert(Thread.isMainThread, "disableNativeRelativeMouseMode must be called on the main thread")
        let state = RelativeMouseState.shared
        if !state.enabled { return }

        state.enabled = false

        // Remove event monitor
        if let monitor = state.eventMonitor {
            NSEvent.removeMonitor(monitor)
            state.eventMonitor = nil
        }

        state.deltaChannel = nil
        state.accumulatedDeltaX = 0
        state.accumulatedDeltaY = 0

        // Re-associate mouse with cursor position (non-blocking with async retry)
        let result = CGAssociateMouseAndMouseCursorPosition(1)
        if result != CGError.success {
            NSLog("[RustDesk] Failed to re-associate mouse with cursor position: %d, scheduling retry...", result.rawValue)
            // Non-blocking retry after 50ms
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                let retryResult = CGAssociateMouseAndMouseCursorPosition(1)
                if retryResult != CGError.success {
                    NSLog("[RustDesk] Retry failed to re-associate mouse: %d. Cursor may remain locked.", retryResult.rawValue)
                }
            }
        }
    }

    public func setMethodHandler(registrar: FlutterPluginRegistrar) {
        let dockMenuChannel = FlutterMethodChannel(
            name: "org.rustdesk.rustdesk/dock_menu",
            binaryMessenger: registrar.messenger
        )
        dockMenuChannel.setMethodCallHandler { call, result in
            guard call.method == "updateDockRemoteTabs" else {
                result(FlutterMethodNotImplemented)
                return
            }
            let args = call.arguments as? [String: Any]
            let windowId = (args?["windowId"] as? Int) ?? -1
            let selected = (args?["selected"] as? String) ?? ""
            let rawTabs = (args?["tabs"] as? [[String: Any]]) ?? []
            let window = registrar.view?.window ?? NSApplication.shared.windows.first(where: {
                $0.contentViewController?.view == registrar.view
            })
            DockRemoteTabMenu.shared.update(
                windowId: windowId,
                window: window,
                channel: dockMenuChannel,
                selected: selected,
                rawTabs: rawTabs
            )
            result(nil)
        }

        let channel = FlutterMethodChannel(name: "org.rustdesk.rustdesk/host", binaryMessenger: registrar.messenger)
        channel.setMethodCallHandler({
            (call, result) -> Void in
                switch call.method {
                case "setWindowTheme":
                    let arg = call.arguments as! [String: Any]
                    let themeName = arg["themeName"] as? String
                    guard let window = registrar.view?.window else {
                        result(nil)
                        return
                    }
                    self.setWindowInterfaceMode(window: window,themeName: themeName ?? "light")
                    result(nil)
                    break;
                case "terminate":
                    NSApplication.shared.terminate(self)
                    result(nil)
                case "canRecordAudio":
                    switch AVCaptureDevice.authorizationStatus(for: .audio) {
                    case .authorized:
                        result(1)
                        break
                    case .notDetermined:
                        result(0)
                        break
                    default:
                        result(-1)
                        break
                    }
                case "requestRecordAudio":
                    AVCaptureDevice.requestAccess(for: .audio, completionHandler: { granted in
                        DispatchQueue.main.async {
                            result(granted)
                        }
                    })
                    break
                case "bumpMouse":
                    var dx = 0
                    var dy = 0

                    if let argMap = call.arguments as? [String: Any] {
                        dx = (argMap["dx"] as? Int) ?? 0
                        dy = (argMap["dy"] as? Int) ?? 0
                    }
                    else if let argList = call.arguments as? [Any] {
                        dx = argList.count >= 1 ? (argList[0] as? Int) ?? 0 : 0
                        dy = argList.count >= 2 ? (argList[1] as? Int) ?? 0 : 0
                    }

                    var mouseLoc: CGPoint

                    if let dummyEvent = CGEvent(source: nil) { // can this ever fail?
                        mouseLoc = dummyEvent.location
                    }
                    else if let screenFrame = NSScreen.screens.first?.frame {
                        // NeXTStep: Origin is lower-left of primary screen, positive is up
                        // Cocoa Core Graphics: Origin is upper-left of primary screen, positive is down
                        let nsMouseLoc = NSEvent.mouseLocation

                        mouseLoc = CGPoint(
                            x: nsMouseLoc.x,
                            y: NSHeight(screenFrame) - nsMouseLoc.y)
                    }
                    else {
                        result(false)
                        break
                    }

                    let newLoc = CGPoint(x: mouseLoc.x + CGFloat(dx), y: mouseLoc.y + CGFloat(dy))

                    CGDisplayMoveCursorToPoint(0, newLoc)

                    // By default, Cocoa suppresses mouse events briefly after a call to warp the
                    // cursor to a new location. This is good if you want to draw the user's
                    // attention to the fact that the mouse is now in a particular location, but
                    // it's bad in this case; we get called as part of the handling of edge
                    // scrolling, which means the mouse is typically still in motion, and we want
                    // the cursor to keep moving smoothly uninterrupted.
                    //
                    // This function's main action is to toggle whether the mouse cursor is
                    // associated with the mouse position, but setting it to true when it's
                    // already true has the side-effect of cancelling this motion suppression.
                    //
                    // However, we must NOT call this when relative mouse mode is active,
                    // as it would break the pointer lock established by enableNativeRelativeMouseMode.
                    if !RelativeMouseState.shared.enabled {
                        CGAssociateMouseAndMouseCursorPosition(1 /* true */)
                    }

                    result(true)

                case "enableNativeRelativeMouseMode":
                    let success = self.enableNativeRelativeMouseMode(channel: channel)
                    result(success)

                case "disableNativeRelativeMouseMode":
                    self.disableNativeRelativeMouseMode()
                    result(true)

                case "getMacOSWorkAreaSize":
                    guard Thread.isMainThread,
                          let window = registrar.view?.window,
                          let size = MainFlutterWindow.fullscreenWorkAreaSizes
                            .object(forKey: window)?.sizeValue else {
                        result(nil)
                        break
                    }
                    result([Double(size.width), Double(size.height)])

                default:
                    result(FlutterMethodNotImplemented)
                }
        })
    }
}

private final class SubWindowDropTargetView: NSView {
    private let channel: FlutterMethodChannel

    static func attach(to controller: FlutterViewController) {
        let registrar = controller.registrar(forPlugin: "DesktopDropPlugin")
        let channel = FlutterMethodChannel(
            name: "desktop_drop",
            binaryMessenger: registrar.messenger
        )
        let dropView = SubWindowDropTargetView(frame: controller.view.bounds, channel: channel)
        dropView.translatesAutoresizingMaskIntoConstraints = false
        var types: [NSPasteboard.PasteboardType] = [.fileURL]
        types.append(contentsOf: NSFilePromiseReceiver.readableDraggedTypes.map {
            NSPasteboard.PasteboardType($0)
        })
        dropView.registerForDraggedTypes(types)
        controller.view.addSubview(dropView)
        NSLayoutConstraint.activate([
            dropView.leadingAnchor.constraint(equalTo: controller.view.leadingAnchor),
            dropView.trailingAnchor.constraint(equalTo: controller.view.trailingAnchor),
            dropView.topAnchor.constraint(equalTo: controller.view.topAnchor),
            dropView.bottomAnchor.constraint(equalTo: controller.view.bottomAnchor),
        ])
    }

    init(frame frameRect: NSRect, channel: FlutterMethodChannel) {
        self.channel = channel
        super.init(frame: frameRect)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func convertPoint(_ location: NSPoint) -> [Double] {
        let pt = convert(location, from: nil)
        return [Double(pt.x), Double(bounds.height - pt.y)]
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        channel.invokeMethod("entered", arguments: convertPoint(sender.draggingLocation))
        return .copy
    }

    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
        channel.invokeMethod("updated", arguments: convertPoint(sender.draggingLocation))
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        channel.invokeMethod("exited", arguments: nil)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        var urls: [String] = []
        let options: [NSPasteboard.ReadingOptionKey: Any] = [
            .urlReadingFileURLsOnly: true
        ]
        if let fileURLs = sender.draggingPasteboard.readObjects(
            forClasses: [NSURL.self],
            options: options
        ) as? [URL] {
            for url in fileURLs {
                urls.append(url.path)
            }
        }
        if !urls.isEmpty {
            channel.invokeMethod("performOperation", arguments: urls)
            return true
        }

        let group = DispatchGroup()
        let lock = NSLock()
        let workQueue = OperationQueue()
        workQueue.qualityOfService = .userInitiated
        let destDir = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("RustDeskDrops", isDirectory: true)
        try? FileManager.default.createDirectory(at: destDir, withIntermediateDirectories: true)

        sender.enumerateDraggingItems(
            options: [],
            for: self,
            classes: [NSFilePromiseReceiver.self],
            searchOptions: [:]
        ) { draggingItem, _, _ in
            guard let receiver = draggingItem.item as? NSFilePromiseReceiver else { return }
            group.enter()
            receiver.receivePromisedFiles(
                atDestination: destDir,
                options: [:],
                operationQueue: workQueue
            ) { fileURL, error in
                if error == nil {
                    lock.lock()
                    urls.append(fileURL.path)
                    lock.unlock()
                }
                group.leave()
            }
        }
        group.notify(queue: .main) { [weak self] in
            if !urls.isEmpty {
                self?.channel.invokeMethod("performOperation", arguments: urls)
            }
        }
        return true
    }
}

private final class RemoteDropSenderPillView: NSView {
    private static let beaconBlue = NSColor(srgbRed: 0x22 / 255.0, green: 0x3E / 255.0, blue: 0xF4 / 255.0, alpha: 1.0)
    private static let beaconSoftBg = NSColor(srgbRed: 0xEE / 255.0, green: 0xF2 / 255.0, blue: 0xFF / 255.0, alpha: 1.0)
    private static let idleBorderColor = NSColor(srgbRed: 0xC7 / 255.0, green: 0xD2 / 255.0, blue: 0xFE / 255.0, alpha: 1.0)
    private static let primaryInk = NSColor(srgbRed: 0x11 / 255.0, green: 0x13 / 255.0, blue: 0x18 / 255.0, alpha: 1.0)

    private let badgeView = NSView()
    private let iconView = NSImageView()
    private let brandField = NSTextField(labelWithString: "BeamDesk")
    private let labelField = NSTextField(labelWithString: "")
    private var hovered = false {
        didSet { updateAppearance() }
    }
    var onHoverChanged: ((Bool) -> Void)?
    var onFilesDropped: (([String]) -> Void)?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.cornerRadius = 14
        layer?.masksToBounds = true

        badgeView.wantsLayer = true
        badgeView.layer?.cornerRadius = 9
        badgeView.translatesAutoresizingMaskIntoConstraints = false

        iconView.imageScaling = .scaleProportionallyDown
        iconView.translatesAutoresizingMaskIntoConstraints = false
        badgeView.addSubview(iconView)

        brandField.font = NSFont.systemFont(ofSize: 11, weight: .semibold)
        brandField.textColor = Self.beaconBlue
        brandField.translatesAutoresizingMaskIntoConstraints = false

        labelField.font = NSFont.systemFont(ofSize: 13, weight: .medium)
        labelField.textColor = Self.primaryInk
        labelField.lineBreakMode = .byTruncatingTail
        labelField.translatesAutoresizingMaskIntoConstraints = false

        addSubview(badgeView)
        addSubview(brandField)
        addSubview(labelField)
        NSLayoutConstraint.activate([
            badgeView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            badgeView.centerYAnchor.constraint(equalTo: centerYAnchor),
            badgeView.widthAnchor.constraint(equalToConstant: 36),
            badgeView.heightAnchor.constraint(equalToConstant: 36),

            iconView.centerXAnchor.constraint(equalTo: badgeView.centerXAnchor),
            iconView.centerYAnchor.constraint(equalTo: badgeView.centerYAnchor),
            iconView.widthAnchor.constraint(equalToConstant: 18),
            iconView.heightAnchor.constraint(equalToConstant: 18),

            brandField.leadingAnchor.constraint(equalTo: badgeView.trailingAnchor, constant: 10),
            brandField.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -14),
            brandField.topAnchor.constraint(equalTo: topAnchor, constant: 11),

            labelField.leadingAnchor.constraint(equalTo: brandField.leadingAnchor),
            labelField.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor, constant: -14),
            labelField.topAnchor.constraint(equalTo: brandField.bottomAnchor, constant: 2),
        ])

        updateAppearance()

        var types: [NSPasteboard.PasteboardType] = [.fileURL]
        types.append(contentsOf: NSFilePromiseReceiver.readableDraggedTypes.map {
            NSPasteboard.PasteboardType($0)
        })
        registerForDraggedTypes(types)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    func setLabel(_ text: String) {
        labelField.stringValue = text
    }

    private func makeUploadIcon(color: NSColor) -> NSImage {
        return NSImage(size: NSSize(width: 18, height: 18), flipped: false) { _ in
            color.setStroke()
            let path = NSBezierPath()
            path.lineWidth = 1.75
            path.lineCapStyle = .round
            path.lineJoinStyle = .round
            path.move(to: NSPoint(x: 9, y: 6.5))
            path.line(to: NSPoint(x: 9, y: 15))
            path.move(to: NSPoint(x: 5.5, y: 11.5))
            path.line(to: NSPoint(x: 9, y: 15))
            path.line(to: NSPoint(x: 12.5, y: 11.5))
            path.move(to: NSPoint(x: 3.5, y: 6.5))
            path.line(to: NSPoint(x: 3.5, y: 3.5))
            path.line(to: NSPoint(x: 14.5, y: 3.5))
            path.line(to: NSPoint(x: 14.5, y: 6.5))
            path.stroke()
            return true
        }
    }

    private func updateAppearance() {
        layer?.backgroundColor = (hovered
            ? Self.beaconSoftBg.withAlphaComponent(0.98)
            : NSColor.white.withAlphaComponent(0.98)).cgColor
        layer?.borderWidth = hovered ? 2.0 : 1.5
        layer?.borderColor = (hovered ? Self.beaconBlue : Self.idleBorderColor).cgColor
        badgeView.layer?.backgroundColor = (hovered ? Self.beaconBlue : Self.beaconSoftBg).cgColor
        iconView.image = makeUploadIcon(color: hovered ? .white : Self.beaconBlue)
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        hovered = true
        onHoverChanged?(true)
        return .copy
    }

    override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        hovered = false
        onHoverChanged?(false)
    }

    override func draggingEnded(_ sender: NSDraggingInfo) {
        hovered = false
        onHoverChanged?(false)
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        hovered = false
        onHoverChanged?(false)

        var urls: [String] = []
        let options: [NSPasteboard.ReadingOptionKey: Any] = [
            .urlReadingFileURLsOnly: true
        ]
        if let fileURLs = sender.draggingPasteboard.readObjects(
            forClasses: [NSURL.self],
            options: options
        ) as? [URL] {
            for url in fileURLs {
                urls.append(url.path)
            }
        }
        if !urls.isEmpty {
            onFilesDropped?(urls)
            return true
        }

        let group = DispatchGroup()
        let lock = NSLock()
        let workQueue = OperationQueue()
        workQueue.qualityOfService = .userInitiated
        let destDir = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("RustDeskRemoteDrops", isDirectory: true)
        try? FileManager.default.createDirectory(at: destDir, withIntermediateDirectories: true)

        sender.enumerateDraggingItems(
            options: [],
            for: self,
            classes: [NSFilePromiseReceiver.self],
            searchOptions: [:]
        ) { draggingItem, _, _ in
            guard let receiver = draggingItem.item as? NSFilePromiseReceiver else { return }
            group.enter()
            receiver.receivePromisedFiles(
                atDestination: destDir,
                options: [:],
                operationQueue: workQueue
            ) { fileURL, error in
                if error == nil {
                    lock.lock()
                    urls.append(fileURL.path)
                    lock.unlock()
                }
                group.leave()
            }
        }
        group.notify(queue: .main) { [weak self] in
            if !urls.isEmpty {
                self?.onFilesDropped?(urls)
            }
        }
        return true
    }
}

private final class RemoteDropSenderController {
    static let shared = RemoteDropSenderController()

    private let pillWidth: CGFloat = 316
    private let pillHeight: CGFloat = 58
    private let pillMargin: CGFloat = 24

    private var channel: FlutterMethodChannel?
    private var panel: NSPanel?
    private var pillView: RemoteDropSenderPillView?
    private var timer: Timer?
    private var enabled = false
    private var labelText = "Drop files here to send to controller"
    private var lastDragChangeCount: Int = 0
    private var dragActive = false
    private var hovering = false
    private var releaseTicks = 0

    private init() {}

    func attach(registrar: FlutterPluginRegistrar) {
        let ch = FlutterMethodChannel(
            name: "remote_drop_sender",
            binaryMessenger: registrar.messenger
        )
        ch.setMethodCallHandler { [weak self] call, result in
            guard let self = self else {
                result(nil)
                return
            }
            if call.method == "setEnabled" {
                let args = call.arguments as? [String: Any]
                let enable = args?["enabled"] as? Bool ?? false
                if let label = args?["label"] as? String, !label.isEmpty {
                    self.labelText = label
                    self.pillView?.setLabel(label)
                }
                self.setEnabled(enable)
                result(true)
            } else {
                result(FlutterMethodNotImplemented)
            }
        }
        self.channel = ch
    }

    private func ensurePanel() -> NSPanel {
        if let existing = panel {
            return existing
        }
        let frame = NSRect(x: 0, y: 0, width: pillWidth, height: pillHeight)
        let p = NSPanel(
            contentRect: frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        p.level = .floating
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = true
        p.hidesOnDeactivate = false
        p.ignoresMouseEvents = false
        p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]

        let view = RemoteDropSenderPillView(frame: frame)
        view.setLabel(labelText)
        view.onHoverChanged = { [weak self] isHovering in
            self?.hovering = isHovering
        }
        view.onFilesDropped = { [weak self] paths in
            guard let self = self else { return }
            self.hidePanel()
            self.channel?.invokeMethod("onFilesDropped", arguments: paths)
        }
        p.contentView = view
        self.panel = p
        self.pillView = view
        return p
    }

    private func setEnabled(_ enable: Bool) {
        enabled = enable
        if enable {
            lastDragChangeCount = NSPasteboard(name: .drag).changeCount
            dragActive = false
            releaseTicks = 0
            if timer == nil {
                timer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
                    self?.pollDragState()
                }
            }
        } else {
            timer?.invalidate()
            timer = nil
            dragActive = false
            hovering = false
            releaseTicks = 0
            hidePanel()
        }
    }

    private func dragPasteboardHasFiles(_ pb: NSPasteboard) -> Bool {
        guard let types = pb.types else { return false }
        let fileTypes: Set<NSPasteboard.PasteboardType> = [
            .fileURL,
            NSPasteboard.PasteboardType("NSFilenamesPboardType"),
            NSPasteboard.PasteboardType("public.file-url"),
        ]
        return types.contains { fileTypes.contains($0) }
    }

    private func showPanelBottomRight() {
        let p = ensurePanel()
        pillView?.setLabel(labelText)
        let mouse = NSEvent.mouseLocation
        let screen = NSScreen.screens.first(where: { NSMouseInRect(mouse, $0.frame, false) })
            ?? NSScreen.main
        if let vf = screen?.visibleFrame {
            let origin = NSPoint(
                x: vf.maxX - pillWidth - pillMargin,
                y: vf.minY + pillMargin
            )
            p.setFrameOrigin(origin)
        }
        p.orderFrontRegardless()
    }

    private func hidePanel() {
        panel?.orderOut(nil)
    }

    private func pollDragState() {
        guard enabled else { return }
        let leftDown = (NSEvent.pressedMouseButtons & 1) != 0
        let pb = NSPasteboard(name: .drag)
        let currentCount = pb.changeCount
        if currentCount != lastDragChangeCount {
            lastDragChangeCount = currentCount
            if leftDown && dragPasteboardHasFiles(pb) {
                dragActive = true
            }
        }
        if leftDown {
            releaseTicks = 0
            if dragActive && panel?.isVisible != true {
                showPanelBottomRight()
            }
        } else {
            dragActive = false
            if panel?.isVisible == true {
                releaseTicks += 1
                if (!hovering && releaseTicks >= 3) || releaseTicks >= 6 {
                    hovering = false
                    hidePanel()
                    releaseTicks = 0
                }
            }
        }
    }
}

private final class MacosGpuTextureEntry: NSObject, FlutterTexture {
    private let lock = NSLock()
    private var latestBuffer: CVPixelBuffer?
    private weak var registry: FlutterTextureRegistry?
    private var textureId: Int64 = -1

    init(registry: FlutterTextureRegistry) {
        self.registry = registry
        super.init()
    }

    func setTextureId(_ id: Int64) {
        lock.lock()
        textureId = id
        lock.unlock()
    }

    func update(pixelBuffer: CVPixelBuffer) {
        lock.lock()
        latestBuffer = pixelBuffer
        let tid = textureId
        let reg = registry
        lock.unlock()
        if tid >= 0 {
            reg?.textureFrameAvailable(tid)
        }
    }

    func clear() {
        lock.lock()
        latestBuffer = nil
        registry = nil
        textureId = -1
        lock.unlock()
    }

    func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
        lock.lock()
        let buffer = latestBuffer
        lock.unlock()
        guard let pixelBuffer = buffer else {
            return nil
        }
        return Unmanaged.passRetained(pixelBuffer)
    }
}

private final class MacosGpuTextureStore {
    static let shared = MacosGpuTextureStore()

    private let lock = NSLock()
    private var nextHandle: UInt = 1
    private var entries: [UInt: MacosGpuTextureEntry] = [:]

    private init() {}

    func insert(_ entry: MacosGpuTextureEntry) -> UInt {
        lock.lock()
        defer { lock.unlock() }
        var handle = nextHandle
        if handle == 0 {
            handle = 1
        }
        nextHandle = handle &+ 1
        if nextHandle == 0 {
            nextHandle = 1
        }
        entries[handle] = entry
        return handle
    }

    func lookup(_ handle: UInt) -> MacosGpuTextureEntry? {
        lock.lock()
        defer { lock.unlock() }
        return entries[handle]
    }

    func remove(_ handle: UInt) {
        lock.lock()
        entries.removeValue(forKey: handle)
        lock.unlock()
    }
}

private final class MacosGpuTexturePlugin: NSObject, FlutterPlugin {
    private static let keepSetPixelBufferSymbol:
        @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void =
        BeamDeskMacosGpuTextureSetPixelBuffer

    private let textures: FlutterTextureRegistry
    private var localEntries: [Int64: (handle: UInt, entry: MacosGpuTextureEntry)] = [:]

    init(textures: FlutterTextureRegistry) {
        self.textures = textures
        super.init()
    }

    deinit {
        for (textureId, item) in localEntries {
            MacosGpuTextureStore.shared.remove(item.handle)
            item.entry.clear()
            textures.unregisterTexture(textureId)
        }
        localEntries.removeAll()
    }

    static func register(with registrar: FlutterPluginRegistrar) {
        _ = Self.keepSetPixelBufferSymbol
        let channel = FlutterMethodChannel(
            name: "beamdesk/macos_gpu_texture",
            binaryMessenger: registrar.messenger
        )
        let instance = MacosGpuTexturePlugin(textures: registrar.textures)
        registrar.addMethodCallDelegate(instance, channel: channel)
    }

    func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
        switch call.method {
        case "registerTexture":
            let entry = MacosGpuTextureEntry(registry: textures)
            let textureId = textures.register(entry)
            if textureId <= 0 {
                result(nil)
                return
            }
            entry.setTextureId(textureId)
            let handle = MacosGpuTextureStore.shared.insert(entry)
            localEntries[textureId] = (handle, entry)
            result(textureId)

        case "output":
            guard let args = call.arguments as? [String: Any],
                  let idNum = args["id"] as? NSNumber,
                  let item = localEntries[idNum.int64Value] else {
                result(nil)
                return
            }
            result(Int(item.handle))

        case "unregisterTexture":
            if let args = call.arguments as? [String: Any],
               let idNum = args["id"] as? NSNumber {
                let textureId = idNum.int64Value
                if let item = localEntries.removeValue(forKey: textureId) {
                    MacosGpuTextureStore.shared.remove(item.handle)
                    item.entry.clear()
                    textures.unregisterTexture(textureId)
                }
            }
            result(nil)

        default:
            result(FlutterMethodNotImplemented)
        }
    }
}

@_cdecl("BeamDeskMacosGpuTextureSetPixelBuffer")
public func BeamDeskMacosGpuTextureSetPixelBuffer(
    _ output: UnsafeMutableRawPointer?,
    _ pixelBuffer: UnsafeMutableRawPointer?
) {
    guard let output = output, let pixelBuffer = pixelBuffer else {
        return
    }
    let handle = UInt(bitPattern: output)
    guard let entry = MacosGpuTextureStore.shared.lookup(handle) else {
        return
    }
    let buffer = Unmanaged<CVPixelBuffer>.fromOpaque(pixelBuffer).takeUnretainedValue()
    entry.update(pixelBuffer: buffer)
}
