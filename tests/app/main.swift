// The menu bar app's logic against a real, throw-away engine: the Model and the popover, without the menu bar.
// Built and run by tests/app.sh, from a fake bundle so the "bundled caffai" lookup works.
import AppKit
import SwiftUI

var passed = 0, failed = 0
func check(_ ok: Bool, _ what: String, _ detail: @autoclosure () -> String = "") {
    if ok { passed += 1 } else { failed += 1; print("FAIL: \(what) \(detail())") }
}
func spin(_ secs: Double) { RunLoop.current.run(until: Date().addingTimeInterval(secs)) }
func until(_ secs: Double, _ cond: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(secs)
    while Date() < end { if cond() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.05)) }
    return cond()
}

let env = ProcessInfo.processInfo.environment
guard let support = env["CAFFAI_SUPPORT"], !support.isEmpty else { print("run through tests/app.sh"); exit(2) }
_ = NSApplication.shared

@discardableResult func cli(_ args: [String]) -> (Int32, String) {
    let p = Process(); p.executableURL = URL(fileURLWithPath: Paths.cli); p.arguments = args
    let out = Pipe(); p.standardOutput = out; p.standardError = out
    try? p.run(); p.waitUntilExit()
    return (p.terminationStatus, String(data: out.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? "")
}
func engineStatus() -> Status? { sendReq(Req(cmd: "status"))?.status }
/// Stops the test engine only: matched by the full path of this harness's own copy of caffai.
func stopTestEngine() {
    let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/pkill"); p.arguments = ["-f", "\(Paths.cli) serve"]
    try? p.run(); p.waitUntilExit()
}

// MARK: status decoding
do {
    // the real status an engine sends, with and without the fields this version added
    let (_, live) = cli(["status", "--json"])
    guard var d = (try JSONSerialization.jsonObject(with: Data(live.utf8))) as? [String: Any] else { throw NSError(domain: "t", code: 1) }
    let newer = d
    check(newer["helperState"] != nil && newer["safety"] != nil, "the engine sends the new status fields", live)
    var filled = newer
    filled["helperState"] = "untrusted"; filled["warning"] = "w"; filled["safety"] = ["a", "b"]; filled["by"] = "terminal"
    let n = try JSONDecoder().decode(Status.self, from: JSONSerialization.data(withJSONObject: filled))
    check(n.helperState == "untrusted" && n.warning == "w" && n.safety == ["a", "b"] && n.by == "terminal", "new status fields decode")
    for k in ["helperState", "warning", "safety", "by"] { d.removeValue(forKey: k) }
    let o = try JSONDecoder().decode(Status.self, from: JSONSerialization.data(withJSONObject: d))
    check(!o.on && (o.safety ?? []).isEmpty && (o.helperState ?? "").isEmpty, "a status from an older engine still decodes")
} catch { check(false, "status decoding", "\(error)") }

// MARK: where the app is running from
do {
    let h = "/Users/a"
    for p in ["/Volumes/caffai/caffai.app", "/Users/a/Downloads/caffai.app", "/private/var/folders/x/AppTranslocation/A/d/caffai.app"] {
        check(RunLocation.isTemporary(path: p, onReadOnlyVolume: true, home: h), "temporary: \(p)")
    }
    for p in ["/Applications/caffai.app", "/Users/a/Applications/caffai.app", "/opt/homebrew/Caskroom/caffai/0.1.1/caffai.app"] {
        check(!RunLocation.isTemporary(path: p, onReadOnlyVolume: false, home: h), "not temporary: \(p)")
    }
    check(!RunLocation.isTemporary(path: "/Volumes/Work/caffai.app", onReadOnlyVolume: false, home: h), "a writable external disk is fine")
}

// MARK: toggles edit a running session; a new duration replaces it
let m = Model()
spin(0.3)
check(!m.st.on, "starts off")
m.draft.dur = "30m"; m.draft.displayAwake = false; m.draft.lid = false
m.startNow()
check(m.st.on, "startNow starts a session", m.error ?? "")
let until30 = m.st.untilText ?? ""
check(until30.contains("30m") || until30.contains("29m"), "30 minutes", until30)

m.draft.displayAwake = true                       // a toggle
check(engineStatus()?.spec?.displayAwake == true, "the display toggle reached the engine")
check(m.st.on && (m.st.untilText ?? "").split(separator: "(").first == until30.split(separator: "(").first, "a toggle keeps the end time", "\(until30) → \(m.st.untilText ?? "")")
m.draft.displayAwake = false
check(m.st.on && engineStatus()?.spec?.displayAwake == false, "and back")

m.draft.dur = "1h"                                 // a new duration
check((m.st.untilText ?? "").contains("59m") || (m.st.untilText ?? "").contains("1h"), "choosing 1h replaces the session", m.st.untilText ?? "")
check(!m.startedElsewhere, "a menu bar session isn't 'started elsewhere'", m.st.by ?? "nil")
_ = sendReq(Req(cmd: "stop")); m.refresh(sync: true)
check(!m.st.on, "stop")

// a hook's session keeps its own end and its name when the menu toggles something
cli(["signal", "agent", "--ttl", "120s", "-q"])
m.refresh(sync: true)
check(m.st.on && m.startedElsewhere, "a hook session is 'started elsewhere'", m.st.by ?? "nil")
let before = engineStatus()?.spec?.until.kind
m.draft.displayAwake = true
let after = engineStatus()
check(after?.on == true && after?.spec?.until.kind == before && before == "signal", "a toggle doesn't turn a signal session into 'forever'", "\(before ?? "nil") → \(after?.spec?.until.kind ?? "nil")")
check(m.startedElsewhere, "and it is still the hook's session", m.st.by ?? "nil")
cli(["signal", "agent", "off", "-q"])
check(until(4) { m.refresh(sync: true); return !m.st.on }, "signal off")
m.draft.displayAwake = false

// a toggle that arrives just after the session ended isn't an error
m.st.on = true                                     // the menu still believes it's on
m.draft.displayAwake = true
check(m.error == nil && !m.st.on, "a toggle on a session that just ended shows no error and refreshes", m.error ?? "")
m.draft.displayAwake = false

// MARK: the popover keeps a sane size for every state
func size(_ s: Status, draft: ((inout Draft) -> Void)? = nil) -> CGSize {
    var d = m.draft; draft?(&d); m.draft = d      // (a draft change on a running session calls the engine and refreshes, so set the status after)
    m.st = s
    let host = NSHostingView(rootView: PopoverView(m: m, onSettings: {}, onQuit: {}))
    return host.fittingSize
}
var off = Status(); off.on = false
var on = Status(); on.on = true; on.spec = SessionSpec(); on.untilText = "until 14:30 (1h 5m left)"; on.by = "menu bar"
var loud = on
loud.warning = "The lid helper is installed, but it doesn't trust this copy of caffai. A closed lid may still sleep."
loud.safety = ["battery 31% on battery · ends below 20%", "thermal: nominal", "closed lid: ends above 45°C, or after 4h"]
loud.helperState = "untrusted"; loud.helper = true
/// With CAFFAI_SNAP_DIR set, also write each state as a PNG (rendered offscreen: nothing opens on screen).
func snap(_ name: String) {
    guard let dir = env["CAFFAI_SNAP_DIR"], !dir.isEmpty else { return }
    let host = NSHostingView(rootView: PopoverView(m: m, onSettings: {}, onQuit: {}).background(Color(nsColor: .windowBackgroundColor)))
    let size = host.fittingSize
    let win = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
    win.contentView = host; host.frame = NSRect(origin: .zero, size: size); host.layoutSubtreeIfNeeded()
    guard let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { return }
    host.cacheDisplay(in: host.bounds, to: rep)
    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: dir).appendingPathComponent("popover-\(name).png"))
}
let sOff = size(off); snap("off")
let sOn = size(on); snap("on")
let sLoud = size(loud) { $0.lid = true }; snap("warning")
for (n, s) in [("off", sOff), ("on", sOn), ("warning and safety lines", sLoud)] {
    check(s.width == 340, "\(n): popover is 340 wide", "\(s)")
    check(s.height > 150 && s.height < 640, "\(n): popover height is sensible", "\(s)")
}
check(sLoud.height > sOn.height, "warning and safety lines make room for themselves", "\(sOn.height) vs \(sLoud.height)")
check(m.helperText.contains("doesn't trust") && !m.helperOK, "settings words for an untrusted helper", m.helperText)
var ready = Status(); ready.helper = true; ready.helperState = "ready"; m.st = ready
check(m.helperText == "Ready" && m.helperOK, "settings words for a ready helper", m.helperText)
var legacy = Status(); legacy.helper = true; m.st = legacy
check(m.helperOK && m.helperText == "Installed", "an older engine's status still reads sensibly", m.helperText)

// MARK: polling never blocks the main thread
cli(["off"]); stopTestEngine(); spin(1.5)
let sock = Paths.sock
try? FileManager.default.removeItem(atPath: sock)
let silent = Process()                            // a "core" that accepts the connection and never answers
silent.executableURL = URL(fileURLWithPath: "/usr/bin/python3")
silent.arguments = ["-c", "import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(5); time.sleep(8)", sock]
try? silent.run()
_ = until(3) { FileManager.default.fileExists(atPath: sock) }
let t0 = Date()
m.refresh()                                       // would stall for the 5 s socket timeout if it ran on the main thread
let took = Date().timeIntervalSince(t0)
check(took < 0.3, "refresh() returns at once even when the core never answers", "took \(took)s")
var ticks = 0
let timer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { _ in ticks += 1 }
spin(1.0)
timer.invalidate()
check(ticks >= 7, "the main run loop keeps running meanwhile", "ticks \(ticks)")
silent.terminate(); silent.waitUntilExit()
try? FileManager.default.removeItem(atPath: sock)
spin(5.5)                                         // let the in-flight request time out before the process ends

print(failed == 0 ? "app: all \(passed) checks passed" : "app: \(failed) failed, \(passed) passed")
exit(failed == 0 ? 0 : 1)
