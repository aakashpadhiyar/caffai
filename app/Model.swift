import AppKit
import SwiftUI
import ServiceManagement

struct AppRow: Identifiable {
    var id: String { name }
    var name: String
    var icon: NSImage
    var state: String      // keep | slow | freeze | run
}

/// UI state. The session itself lives in the Rust core; this polls it and sends it commands.
final class Model: ObservableObject {
    @Published var st = Status()
    @Published var apps: [AppRow] = []
    @Published var error: String?
    @Published var draft: Draft {
        didSet {
            var c = Config.load(); c.draft = draft; c.save()
            guard st.on, draft != oldValue else { return }
            // Choosing a new duration replaces the session. Any other change (display, lid, Focus Run) edits it in place,
            // so flipping a toggle can't turn "until the signal lapses" or "2h" into "forever".
            if draft.dur != oldValue.dur { startNow() } else { updateNow() }
        }
    }
    private var inFlight = false
    private var icons: [String: NSImage] = [:]

    init() {
        draft = Config.load().draft
        refresh()
    }

    /// Called every second by the app delegate; the app list only while the menu is open. Publishes only changes,
    /// so an idle menu bar app doesn't re-render every second.
    /// The socket call happens off the main thread, so a stuck core can never freeze the menu. `sync` is for the moment
    /// the popover opens, when it needs fresh numbers before it is sized.
    func refresh(apps withApps: Bool = true, sync: Bool = false) {
        if sync { apply(Model.fetch(), withApps); return }
        guard !inFlight else { return }
        inFlight = true
        DispatchQueue.global(qos: .utility).async { [weak self] in
            let new = Model.fetch()
            DispatchQueue.main.async { self?.inFlight = false; self?.apply(new, withApps) }
        }
    }

    private static func fetch() -> Status {
        sendReq(Req(cmd: "status"))?.status ?? Status(helper: FileManager.default.fileExists(atPath: "/Library/LaunchDaemons/io.github.aakashpadhiyar.caffai.lid.plist"))
    }

    private func apply(_ new: Status, _ withApps: Bool) {
        if new != st { st = new }
        if withApps { let a = runningApps(); if a.map({ "\($0.name)\($0.state)" }) != apps.map({ "\($0.name)\($0.state)" }) { apps = a } }
    }

    func spec() -> SessionSpec {
        var s = SessionSpec()
        s.displayAwake = draft.displayAwake
        s.lid = draft.lid
        if draft.focus { s.keep = draft.keep; s.others = draft.others; s.pause = draft.pause }
        s.profile = draft.focus && !draft.keep.isEmpty ? "focus" : nil
        return s
    }

    /// The core parses the duration; "quiet" needs kept apps, so without them it means until you stop it.
    var dur: String { draft.dur.hasPrefix("quiet") && spec().keep.isEmpty ? "forever" : draft.dur }

    func startNow() {
        let r = call(Req(cmd: "start", spec: spec(), dur: dur))
        error = r == nil ? "couldn't start the caffai background process" : (r!.ok ? nil : r!.msg)
        refresh(sync: true)
    }

    /// Edit the running session (display, lid, Focus Run) without touching when it ends.
    func updateNow() {
        let r = call(Req(cmd: "update", spec: spec()))
        // "nothing is running": the session ended a moment before the toggle, so there is nothing to edit. Not an error.
        error = r == nil ? "couldn't reach the caffai background process" : (r!.ok || r!.msg == "nothing is running" ? nil : r!.msg)
        refresh(sync: true)
    }

    /// A session someone else started (a terminal command or a hook), which quitting the app would end.
    var startedElsewhere: Bool { st.on && !(st.by ?? "").isEmpty && st.by != "menu bar" }

    /// What to tell the user about the lid helper, from the core's own check of this copy of caffai.
    var helperText: String {
        switch st.helperState ?? "" {
        case "ready": return "Ready"
        case "untrusted": return "Installed, but it doesn't trust this copy of caffai. Reinstall it."
        case "stopped": return "Installed but not running. Reinstall it."
        case "missing": return "Not installed"
        default: return st.helper ? "Installed" : "Not installed"
        }
    }
    var helperOK: Bool { (st.helperState ?? "").isEmpty ? st.helper : st.helperState == "ready" }

    func toggle() {
        if st.on { _ = sendReq(Req(cmd: "stop")); error = nil } else { startNow() }
        refresh(sync: true)
    }

    func setFocus(_ on: Bool) {
        draft.focus = on
        if on && !st.on { startNow() }
    }

    func toggleKeep(_ name: String) {
        if let i = draft.keep.firstIndex(of: name) { draft.keep.remove(at: i) } else { draft.keep.append(name) }
    }


    private func runningApps() -> [AppRow] {
        var seen = Set<String>(), rows: [AppRow] = []
        for a in NSWorkspace.shared.runningApplications where a.activationPolicy == .regular {
            guard let url = a.bundleURL, appRoots.contains(where: { url.path.hasPrefix($0) }) else { continue }
            let name = url.deletingPathExtension().lastPathComponent
            guard !protectedApps.contains(norm(name)), seen.insert(name).inserted else { continue }
            let icon = icons[name] ?? { let i = NSWorkspace.shared.icon(forFile: url.path); i.size = NSSize(width: 22, height: 22); icons[name] = i; return i }()
            let kept = draft.keep.contains(name)
            let state = kept ? "keep" : (st.on ? st.states?[name] ?? "run" : "run")
            rows.append(AppRow(name: name, icon: icon, state: state))
        }
        return rows.sorted { ($0.state == "keep" ? 0 : 1, $0.name.lowercased()) < ($1.state == "keep" ? 0 : 1, $1.name.lowercased()) }
    }

    // MARK: settings helpers

    var loginEnabled: Bool { SMAppService.mainApp.status == .enabled }
    func setLogin(_ on: Bool) throws { if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() } }

    var cliSource: URL? { Bundle.main.resourceURL?.appendingPathComponent("bin/caffai") }
    var cliLink: URL { FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".local/bin/caffai") }
    var cliInstalled: Bool { (try? FileManager.default.destinationOfSymbolicLink(atPath: cliLink.path)) == cliSource?.path }

    func installCLI() throws {
        guard let src = cliSource else { return }
        try FileManager.default.createDirectory(at: cliLink.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? FileManager.default.removeItem(at: cliLink)
        try FileManager.default.createSymbolicLink(at: cliLink, withDestinationURL: src)
    }

    func installLid() throws { try runCLI(["lid", "install"]) }
    func removeLid() throws { try runCLI(["lid", "uninstall"]) }
}
