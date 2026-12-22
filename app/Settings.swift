import SwiftUI
import AppKit

// @State is a macro in this SDK and its plugin isn't in the Command Line Tools, so form state lives in a class.
final class SettingsForm: ObservableObject {
    @Published var note = ""
    @Published var floor = Config.load().floor
    @Published var hot = Config.load().hot
    @Published var pause = Config.load().draft.pause.joined(separator: ", ")
    @Published var login = false
}

struct SettingsView: View {
    @ObservedObject var m: Model
    @StateObject private var f = SettingsForm()
    private var note: String { get { f.note } nonmutating set { f.note = newValue } }
    private var floor: Int { f.floor }
    private var login: Bool { get { f.login } nonmutating set { f.login = newValue } }

    var body: some View {
        TabView {
            general.tabItem { Label("General", systemImage: "gearshape") }
            power.tabItem { Label("Lid & Power", systemImage: "battery.75") }
            focus.tabItem { Label("Focus Run", systemImage: "scope") }
            cli.tabItem { Label("CLI", systemImage: "terminal") }
            about.tabItem { Label("About", systemImage: "info.circle") }
        }
        .frame(width: 480, height: 330)
        .onAppear { login = m.loginEnabled }
        .safeAreaInset(edge: .bottom) { credit }
    }

    var credit: some View {
        HStack(spacing: 4) {
            Text("caffai \(Dev.version) · Developed by")
            Link(Dev.name, destination: Dev.website)
        }.font(.system(size: 11)).foregroundColor(.secondary).padding(.bottom, 8)
    }

    func message(_ s: String) -> some View { Text(s).font(.system(size: 12)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true) }

    func run(_ f: () throws -> Void, ok: String) {
        do { try f(); note = ok } catch { note = "\(error)" }
        m.refresh()
    }

    var general: some View {
        Form {
            Toggle("Open at login", isOn: Binding(get: { login }, set: { v in
                let path = Bundle.main.bundlePath
                let ro = (try? URL(fileURLWithPath: path).resourceValues(forKeys: [.volumeIsReadOnlyKey]).volumeIsReadOnly) ?? false
                if v, RunLocation.isTemporary(path: path, onReadOnlyVolume: ro) { NSSound.beep(); note = "Move caffai to Applications first: from here the login item would point at a path that goes away."; return }
                do { try m.setLogin(v); login = v; note = "" } catch { note = "\(error)"; login = m.loginEnabled }
            }))
            message("caffai lives in the menu bar. Click the cup to start or stop a session; right-click for this window.")
            if !note.isEmpty { message(note) }
        }.padding(20)
    }

    var power: some View {
        Form {
            LabeledContent("Lid helper") {
                Text(m.helperText).foregroundColor(m.helperOK || !m.st.helper ? .secondary : .red)
            }
            HStack {
                Button(m.st.helper ? "Reinstall" : "Install helper") { run({ try m.installLid() }, ok: "Installed. Closed-lid mode is ready.") }
                if m.st.helper { Button("Remove") { run({ try m.removeLid() }, ok: "Removed. Sleep behaves normally again.") } }
            }
            message("Closed-lid mode on battery needs a small root helper. It runs pmset only while caffai holds a lid assertion, and turns sleep back on within a second if caffai quits or crashes. macOS asks for your password.")
            Stepper("End on battery below \(floor == 0 ? "off" : "\(floor)%")", value: $f.floor, in: 0...90, step: 5)
                .onChange(of: f.floor) { v in var c = Config.load(); c.floor = v; c.save() }
            Picker("When the Mac runs hot", selection: $f.hot) {
                Text("End the session").tag("end"); Text("Only log it").tag("warn")
            }.onChange(of: f.hot) { v in var c = Config.load(); c.hot = v; c.save() }
            if !note.isEmpty { message(note) }
        }.padding(20)
    }

    var focus: some View {
        Form {
            message("Kept apps run normally. Other apps drop to background priority (low CPU, throttled disk access), or are paused if you choose Freeze, which also stops their network traffic. Everything is restored when the session ends, and again at the next launch if caffai ever crashes.")
            TextField("Always pause (comma separated)", text: $f.pause)
                .onSubmit { m.draft.pause = f.pause.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }
            message("Press Return to save. Example: Dropbox, Google Drive. Browser tabs can't be reached from outside the browser, so the whole browser is slowed unless you keep it.")
        }.padding(20)
    }

    var cli: some View {
        Form {
            LabeledContent("caffai command") { Text(m.cliInstalled ? "Installed in ~/.local/bin" : "Not installed").foregroundColor(.secondary) }
            Button(m.cliInstalled ? "Reinstall" : "Install command") { run({ try m.installCLI() }, ok: "Installed. Make sure ~/.local/bin is on your PATH.") }
            message("Run `caffai help` in a terminal. `caffai hooks claude-code` prints a hook that keeps the Mac awake only while a coding agent is working. Profiles live in ~/.config/caffai/profiles.toml.")
            Button("Open profiles file") { run({ try runCLI(["profile", "edit"]) }, ok: "") }   // the core writes the template first
            if !note.isEmpty { message(note) }
        }.padding(20)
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
