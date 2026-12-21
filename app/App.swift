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
        popover.animates = true

        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.target = self
        item.button?.action = #selector(clicked)
        item.button?.sendAction(on: [.leftMouseUp, .rightMouseUp])
        item.button?.setAccessibilityLabel("caffai")
        updateIcon(animated: false)

        // the session lives in the core (CLI, hooks and timers change it too): follow it once a second
        Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in self?.model.refresh(apps: self?.popover.isShown == true) }
        model.objectWillChange.sink { [weak self] _ in DispatchQueue.main.async { self?.fit(); self?.updateIconIfNeeded() } }.store(in: &bag)
        NSApp.mainMenu = NSMenu()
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
        model.refresh()
        host.view.layoutSubtreeIfNeeded()
        popover.contentSize = host.sizeThatFits(in: NSSize(width: 340, height: 1000))
        popover.show(relativeTo: item.button!.bounds, of: item.button!, preferredEdge: .minY)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func showSettings() {
        popover.performClose(nil)
        if settings == nil {
            let w = NSWindow(contentViewController: NSHostingController(rootView: SettingsView(m: model)))
            w.title = "caffai Settings"; w.styleMask = [.titled, .closable]; w.isReleasedWhenClosed = false
            settings = w
        }
        settings?.center(); settings?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func showAbout() {
        let credits = NSMutableAttributedString(string: "Developed by \(Dev.name)\n", attributes: [.font: NSFont.systemFont(ofSize: 11), .foregroundColor: NSColor.labelColor])
        credits.append(NSAttributedString(string: Dev.website.absoluteString, attributes: [.font: NSFont.systemFont(ofSize: 11), .link: Dev.website]))
        NSApp.orderFrontStandardAboutPanel(options: [.credits: credits, .applicationName: "caffai", .applicationVersion: Dev.version])
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationWillTerminate(_ n: Notification) {
        _ = sendReq(Req(cmd: "stop"))      // quitting caffai means back to normal sleep; the core restores any slowed apps
    }
}
