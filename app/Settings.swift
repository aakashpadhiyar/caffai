import SwiftUI
import AppKit

// @State is a macro in this SDK and its plugin isn't in the Command Line Tools, so form state lives in a class.
final class SettingsForm: ObservableObject {
    @Published var note = ""
    @Published var floor = Config.load().floor
    @Published var pause = Config.load().draft.pause.joined(separator: ", ")
    @Published var login = false
}

enum SettingsTab: String, CaseIterable {
    case general = "General", power = "Lid & Power", heat = "Temperature", about = "About"
    var icon: String {
        switch self {
        case .general: return "gearshape"
        case .power: return "battery.75"
        case .heat: return "thermometer.medium"
        case .about: return "info.circle"
        }
    }
}

/// The standard Settings window: tabs in the toolbar, and a height that follows the open tab.
final class SettingsTabs: NSTabViewController {
    private var sizes: [NSKeyValueObservation] = []

    convenience init(_ m: Model) {
        self.init()
        tabStyle = .toolbar
        for t in SettingsTab.allCases {
            let host = NSHostingController(rootView: SettingsView(m: m, tab: t))
            host.sizingOptions = .preferredContentSize
            host.title = t.rawValue
            let item = NSTabViewItem(viewController: host)
            item.label = t.rawValue
            item.image = NSImage(systemSymbolName: t.icon, accessibilityDescription: nil)
            addTabViewItem(item)
            sizes.append(host.observe(\.preferredContentSize) { [weak self] _, _ in DispatchQueue.main.async { self?.fit() } })
        }
    }

    override func tabView(_ v: NSTabView, didSelect item: NSTabViewItem?) { super.tabView(v, didSelect: item); fit() }
    override func viewWillAppear() { super.viewWillAppear(); fit() }

    func fit() {
        guard let w = view.window, tabViewItems.indices.contains(selectedTabViewItemIndex),
              let size = tabViewItems[selectedTabViewItemIndex].viewController?.preferredContentSize, size.height > 0 else { return }
        var f = w.frameRect(forContentRect: NSRect(origin: .zero, size: size))
        f.origin = NSPoint(x: w.frame.minX, y: w.frame.maxY - f.height)      // the title bar stays where it is
        if f != w.frame { w.setFrame(f, display: true) }
    }
}

func settingsWindow(_ m: Model) -> NSWindow {
    let w = NSWindow(contentViewController: SettingsTabs(m))
    w.styleMask = [.titled, .closable]; w.toolbarStyle = .preference; w.isReleasedWhenClosed = false
    return w
}

struct SettingsView: View {
    @ObservedObject var m: Model
    var tab = SettingsTab.general
    @StateObject private var f = SettingsForm()
    private var note: String { get { f.note } nonmutating set { f.note = newValue } }
    private var login: Bool { get { f.login } nonmutating set { f.login = newValue } }

    var body: some View {
        VStack(spacing: 0) {
            switch tab {
            case .general: general
            case .power: power
            case .heat: heat
            case .about: about
            }
        }
        .frame(width: 520).fixedSize(horizontal: false, vertical: true)
        .onAppear { login = m.loginEnabled }
    }

    func message(_ s: String) -> some View { Text(s).font(.system(size: 12)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true) }

    func run(_ f: () throws -> Void, ok: String) {
        do { try f(); note = ok } catch { note = "\(error)" }
        m.refresh()
    }

    var general: some View {
        Form {
            Section {
                Toggle("Open at login", isOn: Binding(get: { login }, set: { v in
                    let path = Bundle.main.bundlePath
                    let ro = (try? URL(fileURLWithPath: path).resourceValues(forKeys: [.volumeIsReadOnlyKey]).volumeIsReadOnly) ?? false
                    if v, RunLocation.isTemporary(path: path, onReadOnlyVolume: ro) { NSSound.beep(); note = "Move caffai to Applications first."; return }
                    do { try m.setLogin(v); login = v; note = "" } catch { note = "\(error)"; login = m.loginEnabled }
                })).tint(accent)
            }
            Section("Focus Run") {
                TextField("Always pause", text: $f.pause, prompt: Text("Dropbox, Google Drive")).textFieldStyle(.roundedBorder)
                    .onSubmit { m.draft.pause = f.pause.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }; f.pause = m.draft.pause.joined(separator: ", ") }
                    .help("App names, separated by commas")
                if f.pause != m.draft.pause.joined(separator: ", ") { message("Press Return to save.") }
            }
            Section("Terminal") {
                LabeledContent("caffai command") {
                    status(m.cliInstalled ? "Installed" : "Not installed", ok: m.cliInstalled)
                    if !m.cliInstalled { Button("Install") { run({ try m.installCLI() }, ok: "Installed. Make sure ~/.local/bin is on your PATH.") } }
                }
                LabeledContent("Profiles") {
                    Button("Open file") { run({ try runCLI(["profile", "edit"]) }, ok: "") }   // the core writes the template first
                }
            }
            if !note.isEmpty { message(note) }
        }.formStyle(.grouped)
    }

    /// A state in words, with a mark so it doesn't rest on colour.
    func status(_ text: String, ok: Bool, bad: Bool = false) -> some View {
        Label(text, systemImage: ok ? "checkmark.circle.fill" : bad ? "exclamationmark.triangle.fill" : "circle.dashed")
            .labelStyle(.titleAndIcon).foregroundColor(bad ? .red : .secondary)
    }

    var power: some View {
        Form {
            Section("Lid closed") {
                LabeledContent("Lid helper") {
                    status(m.helperOK ? "Ready" : m.st.helper ? "Needs reinstall" : "Not installed", ok: m.helperOK, bad: m.st.helper && !m.helperOK).help(m.helperText)
                    Button(m.st.helper ? "Reinstall" : "Install") { run({ try m.installLid() }, ok: "") }      // also how an update reaches the helper
                    if m.st.helper { Button("Remove") { run({ try m.removeLid() }, ok: "") } }
                }
                .help("Lets the Mac run with the lid closed. It changes sleep only during a caffai session. Asks for your password.")
                Toggle("Sleep when agents hit their limit", isOn: $m.sleepOnLimit).tint(accent)
                    .help("After 10 quiet minutes, when your ticked agents are all out. None ticked: any agent you used.")
            }
            Section("Battery") {
                picker("Stop below", f.floor, [0, 10, 15, 20, 30, 40, 50], standard: 20, unit: "%") { v in f.floor = v; var c = Config.load(); c.floor = v; c.save() }
            }
            if !note.isEmpty { message(note) }
        }.formStyle(.grouped)
    }

    /// Stop-when-hot limits for each lid position. The core applies them, also to a running session.
    var heat: some View {
        Form {
            Section {
                LabeledContent("Battery now") { Text(m.limits.temp.map { String(format: "%.0f°C", $0) } ?? "–").monospacedDigit() }
            }
            Section("Lid open") {
                picker("Stop above", Int(m.limits.openTemp), Self.temps, standard: 50, unit: "°C") { t in m.setLimits { $0.openTemp = Double(t) } }
                levelPicker(m.limits.openHeat, ["serious", "critical"]) { h in m.setLimits { $0.openHeat = h } }
            }
            Section("Lid closed") {
                picker("Stop above", Int(m.limits.maxTemp), Self.temps, standard: 45, unit: "°C") { t in m.setLimits { $0.maxTemp = Double(t) } }
                levelPicker(m.limits.lidHeat, ["fair", "serious"]) { h in m.setLimits { $0.lidHeat = h } }.help("On battery")
            }
            Section {
                // only the heat level can be log-only: the temperature limits always end the session
                Picker("At that heat level", selection: Binding(get: { Config.load().hot }, set: { h in m.setLimits { $0.hot = h } })) {
                    Text("End the session").tag("end"); Text("Only log it").tag("warn")
                }
                Button("Reset to defaults") { m.resetLimits() }
            }
        }
        .formStyle(.grouped)
        .onAppear { m.loadLimits() }
    }

    static let temps = [0, 40, 42, 45, 48, 50, 55]

    func picker(_ title: String, _ value: Int, _ options: [Int], standard: Int, unit: String, set: @escaping (Int) -> Void) -> some View {
        // a value set in a config file stays selectable
        Picker(title, selection: Binding(get: { value }, set: set)) {
            ForEach(Array(Set(options + [value])).sorted(), id: \.self) { v in Text(v == 0 ? "Off" : "\(v)\(unit)\(v == standard ? " (default)" : "")").tag(v) }
        }
    }

    /// macOS's own thermal level. The first one listed is the default.
    func levelPicker(_ value: String, _ levels: [String], set: @escaping (String) -> Void) -> some View {
        Picker("Or macOS heat level", selection: Binding(get: { value }, set: set)) {
            ForEach(levels, id: \.self) { Text($0.capitalized + ($0 == levels[0] ? " (default)" : "")).tag($0) }
        }
    }

    var about: some View {
        VStack(spacing: 8) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 64, height: 64)
            Text("caffai").font(.system(size: 20, weight: .semibold))
            Text("Version \(Dev.version)").foregroundColor(.secondary)
            Text("Keeps your Mac awake from the menu bar or the terminal.").multilineTextAlignment(.center)
            Text("Developed by \(Dev.name)")
            Link(Dev.website.absoluteString, destination: Dev.website)
        }.font(.system(size: 13)).padding(20)
    }
}
