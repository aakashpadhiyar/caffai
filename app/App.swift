import AppKit
import SwiftUI
import Combine

/// Draws the template menu bar icon for a state at a given steam progress.
func menuIcon(on: Bool, lid: Bool, focus: Bool, steam: CGFloat) -> NSImage {
    MainActor.assumeIsolated { renderIcon(on: on, lid: lid, focus: focus, steam: steam) }
}

@MainActor
private func renderIcon(on: Bool, lid: Bool, focus: Bool, steam: CGFloat) -> NSImage {
    let v = CupView(fill: on ? 1 : 0, steam: on ? steam : 0, lid: lid, dot: focus).frame(width: 18, height: 18).foregroundColor(.black)
    let r = ImageRenderer(content: v)
    r.scale = 2
    let img = r.nsImage ?? NSImage(size: NSSize(width: 18, height: 18))
    img.isTemplate = true
    return img
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = Model()
    var item: NSStatusItem!
    let popover = NSPopover()
    var host: NSHostingController<PopoverView>!
    var settings: NSWindow?
    var wasOn = false
    var animTimer: Timer?

    func applicationDidFinishLaunching(_ n: Notification) {
        host = NSHostingController(rootView: PopoverView(m: model, onSettings: { [weak self] in self?.showSettings() }, onQuit: { NSApp.terminate(nil) }))
        host.sizingOptions = []                       // we size the popover ourselves: it otherwise grows upward
        popover.contentViewController = host
        popover.behavior = .transient
        popover.animates = false                      // opens at once, like a menu

        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.target = self
        item.button?.action = #selector(clicked)
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        item.button?.setAccessibilityLabel("caffai")
        updateIcon(animated: false)

        // the session lives in the core (CLI, hooks and timers change it too): follow it once a second
        Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            let open = self?.popover.isShown == true
            self?.model.refresh(apps: open)
            if open { self?.model.loadUsage() }
        }
        // agent limits follow in the background: the core asks only whoever is due, mostly nobody
        model.refreshUsage(all: true)
        Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in self?.model.refreshUsage() }.tolerance = 5
        model.objectWillChange.sink { [weak self] _ in DispatchQueue.main.async { self?.fit(); self?.updateIconIfNeeded() } }.store(in: &bag)
        NSApp.mainMenu = NSMenu()
        DispatchQueue.main.async { self.warnIfTemporary() }
    }

    var bag = Set<AnyCancellable>()

    private var iconKey = ""
    func updateIconIfNeeded() {
        let st = model.st
        let k = "\(st.on) \(st.spec?.lid == true) \(!(st.spec?.keep.isEmpty ?? true))"
        if k != iconKey { iconKey = k; updateIcon(animated: true) }
    }

    func updateIcon(animated: Bool) {
        let st = model.st
        let on = st.on, lid = st.spec?.lid == true, focus = on && !(st.spec?.keep.isEmpty ?? true)
        defer { wasOn = on }
        animTimer?.invalidate()
        guard animated, on, !wasOn, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else {
            item.button?.image = menuIcon(on: on, lid: lid, focus: focus, steam: 1)
            return
        }
        let t0 = Date()
        animTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30, repeats: true) { [weak self] t in
            let p = min(1, Date().timeIntervalSince(t0) / 0.52)
            self?.item.button?.image = menuIcon(on: on, lid: lid, focus: focus, steam: CGFloat(1 - (1 - p) * (1 - p)))   // easeOut
            if p >= 1 { t.invalidate() }
        }
    }

    func fit() {
        guard popover.isShown else { return }
        host.view.layoutSubtreeIfNeeded()          // apply pending SwiftUI changes first, or the size is stale
        let s = host.sizeThatFits(in: NSSize(width: 340, height: 1000))
        if abs(popover.contentSize.height - s.height) > 1 { popover.contentSize = s }
    }

    @objc func clicked() {
        if NSApp.currentEvent?.type == .rightMouseUp {
            let menu = NSMenu()
            menu.addItem(withTitle: "Settings…", action: #selector(showSettings), keyEquivalent: ",").target = self
            menu.addItem(withTitle: "About caffai", action: #selector(showAbout), keyEquivalent: "").target = self
            menu.addItem(.separator())
            menu.addItem(withTitle: "Quit caffai", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
            item.menu = menu; item.button?.performClick(nil); item.menu = nil
            return
        }
        if popover.isShown { popover.performClose(nil); return }
        model.refresh(sync: true)
        model.menuWillOpen()
        host.view.layoutSubtreeIfNeeded()
        popover.contentSize = host.sizeThatFits(in: NSSize(width: 340, height: 1000))
        popover.show(relativeTo: item.button!.bounds, of: item.button!, preferredEdge: .minY)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func showSettings() {
        popover.performClose(nil)
        if settings == nil { settings = settingsWindow(model) }
        settings?.center(); settings?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func showAbout() {
        let credits = NSMutableAttributedString(string: "Developed by \(Dev.name)\n", attributes: [.font: NSFont.systemFont(ofSize: 11), .foregroundColor: NSColor.labelColor])
        credits.append(NSAttributedString(string: Dev.website.absoluteString, attributes: [.font: NSFont.systemFont(ofSize: 11), .link: Dev.website]))
        NSApp.orderFrontStandardAboutPanel(options: [.credits: credits, .applicationName: "caffai", .applicationVersion: Dev.version])
        NSApp.activate(ignoringOtherApps: true)
    }

    private var keepSession = false

    /// A session started from the terminal or a hook isn't the menu's to end without asking.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard model.startedElsewhere else { return .terminateNow }
        let a = NSAlert()
        a.messageText = "A session is still running"
        a.informativeText = "\(model.st.by ?? "Something outside the menu") started a session that keeps your Mac awake (\(model.st.untilText ?? "")). Quit the menu app and leave it running, or end it?"
        a.addButton(withTitle: "Leave it running")
        a.addButton(withTitle: "End it and quit")
        a.addButton(withTitle: "Cancel")
        NSApp.activate(ignoringOtherApps: true)
        switch a.runModal() {
        case .alertFirstButtonReturn: keepSession = true; return .terminateNow
        case .alertSecondButtonReturn: return .terminateNow
        default: return .terminateCancel
        }
    }

    func applicationWillTerminate(_ n: Notification) {
        if !keepSession { _ = sendReq(Req(cmd: "stop")) }      // quitting caffai means back to normal sleep; the core restores any slowed apps
    }

    /// Opened from a disk image or Downloads: the lid helper would trust a path that goes away.
    private func warnIfTemporary() {
        let path = Bundle.main.bundlePath
        let readOnly = (try? URL(fileURLWithPath: path).resourceValues(forKeys: [.volumeIsReadOnlyKey]).volumeIsReadOnly) ?? false
        guard RunLocation.isTemporary(path: path, onReadOnlyVolume: readOnly) else { return }
        let a = NSAlert()
        a.messageText = "Move caffai to Applications"
        a.informativeText = "caffai is running from a disk image or the Downloads folder. Drag it into the Applications folder and open it from there, so closed-lid mode and open at login keep working."
        a.addButton(withTitle: "OK")
        NSApp.activate(ignoringOtherApps: true)
        a.runModal()
    }
}
