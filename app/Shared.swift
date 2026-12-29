import Foundation
import Darwin

// The app is a client of the Rust core (`caffai serve`, bundled in Resources/bin). These types mirror core/src/proto.rs.

enum Dev {
    static let name = "Aakash Padhiyar"
    static let website = URL(string: "https://aakashpadhiyar.github.io/")!
    static let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.2.1"
}

struct CaffaiError: Error, CustomStringConvertible {
    var description: String
    init(_ d: String) { description = d }
}

enum Paths {
    /// CAFFAI_SUPPORT points tests at their own socket and config, so they never reach a running session.
    static let support: URL = {
        let u = ProcessInfo.processInfo.environment["CAFFAI_SUPPORT"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/caffai")
        try? FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
        return u
    }()
    static var sock: String { support.appendingPathComponent("ctl.sock").path }
    static var config: URL { support.appendingPathComponent("config.json") }
    static var usage: URL { support.appendingPathComponent("usage.json") }   // the core's last reading
    /// The core binary inside the app bundle.
    static var cli: String { Bundle.main.resourceURL!.appendingPathComponent("bin/caffai").path }
}

struct Draft: Codable, Equatable {
    var dur = "forever"
    var displayAwake = false
    var lid = false
    var focus = false
    var keep: [String] = []
    var pause: [String] = []
    var others = "slow"
}

/// The app's settings. The core reads `floor` and `hot` from the same file.
struct Config: Codable {
    var floor = 20
    var hot = "end"
    var maxTemp: Double?           // temperature limits; nil: not set here, the core's default applies
    var openTemp: Double?
    var lidHeat: String?
    var openHeat: String?
    var sleepOnLimit = true
    var agents: [String] = []      // the agents the user says they are working on; empty: automatic
    var draft = Draft()

    static func load() -> Config {
        guard let d = try? Data(contentsOf: Paths.config), let c = try? JSONDecoder().decode(Config.self, from: d) else { return Config() }
        return c
    }
    func save() {
        let e = JSONEncoder(); e.outputFormatting = [.prettyPrinted, .sortedKeys]
        try? e.encode(self).write(to: Paths.config, options: .atomic)
    }
}

// Missing keys fall back to defaults, so adding a setting never wipes the ones already saved.
extension Draft {
    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        var x = Draft()
        x.dur = try c.decodeIfPresent(String.self, forKey: .dur) ?? x.dur
        x.displayAwake = try c.decodeIfPresent(Bool.self, forKey: .displayAwake) ?? x.displayAwake
        x.lid = try c.decodeIfPresent(Bool.self, forKey: .lid) ?? x.lid
        x.focus = try c.decodeIfPresent(Bool.self, forKey: .focus) ?? x.focus
        x.keep = try c.decodeIfPresent([String].self, forKey: .keep) ?? x.keep
        x.pause = try c.decodeIfPresent([String].self, forKey: .pause) ?? x.pause
        x.others = try c.decodeIfPresent(String.self, forKey: .others) ?? x.others
        self = x
    }
}

extension Config {
    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        var x = Config()
        x.floor = try c.decodeIfPresent(Int.self, forKey: .floor) ?? x.floor
        x.hot = try c.decodeIfPresent(String.self, forKey: .hot) ?? x.hot
        x.maxTemp = try c.decodeIfPresent(Double.self, forKey: .maxTemp)
        x.openTemp = try c.decodeIfPresent(Double.self, forKey: .openTemp)
        x.lidHeat = try c.decodeIfPresent(String.self, forKey: .lidHeat)
        x.openHeat = try c.decodeIfPresent(String.self, forKey: .openHeat)
        x.sleepOnLimit = try c.decodeIfPresent(Bool.self, forKey: .sleepOnLimit) ?? x.sleepOnLimit
        x.agents = try c.decodeIfPresent([String].self, forKey: .agents) ?? x.agents
        x.draft = try c.decodeIfPresent(Draft.self, forKey: .draft) ?? x.draft
        self = x
    }
}

// MARK: protocol

struct UntilSpec: Codable, Equatable {
    var kind = "forever"
    var date: Date?
    var minutes: Int?
    var name: String?
    var pid: Int32?
}

struct SessionSpec: Codable, Equatable {
    var until = UntilSpec()
    var displayAwake = false
    var lid = false
    var keep: [String] = []
    var others = "slow"
    var pause: [String] = []
    var floor: Int?
    var hot = "end"
    var profile: String?
}

struct Status: Codable, Equatable {
    var on = false
    var spec: SessionSpec?
    var since: Date?
    var lidHeld = false
    var helper = false
    var slowed = 0
    var paused = 0
    var signals: [String] = []
    var lastEnd: String?
    var states: [String: String]? = [:]     // app → slow | freeze
    var untilText: String? = ""
    var helperState: String? = ""           // ready | missing | untrusted | stopped (lid helper vs this copy of caffai)
    var warning: String?
    var safety: [String]? = []              // battery floor, thermal level, lease, lid cap, in words
    var by: String? = ""                    // "menu bar", "terminal", "signal agent"
}

struct Req: Codable {
    var cmd: String      // status | start | update | stop
    var spec: SessionSpec?
    var dur: String?
}

struct Resp: Codable {
    var ok: Bool
    var msg: String?
    var status: Status?
}

// A new coder per call: sendReq runs on a background thread as well as the main one.
private func makeEncoder() -> JSONEncoder { let e = JSONEncoder(); e.dateEncodingStrategy = .iso8601; return e }
private func makeDecoder() -> JSONDecoder { let d = JSONDecoder(); d.dateDecodingStrategy = .iso8601; return d }

// MARK: temperature limits, as the core applies them

struct HeatLimits: Codable, Equatable {
    var maxTemp = 45.0       // lid closed, °C; 0 is off
    var openTemp = 50.0      // lid open
    var lidHeat = "fair"
    var openHeat = "serious"
    var temp: Double?        // the battery now
    var heat: String?
}

func fetchLimits() -> HeatLimits? {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: Paths.cli)
    p.arguments = ["limits"]
    let out = Pipe(); p.standardOutput = out; p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { return nil }
    let data = out.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    return try? JSONDecoder().decode(HeatLimits.self, from: data)
}

// MARK: agent usage, read by the core (core/src/usage)

struct UsageWindow: Codable, Equatable {
    var label = ""          // "5h" | "week" | "month"
    var left = 0.0          // percent
    var resetsAt: Int?
}

struct AgentUsage: Codable, Equatable, Identifiable {
    var id = ""
    var name = ""
    var windows: [UsageWindow] = []
    var note: String?
    var error: String?
    var checkedAt: Int?
}

struct UsageSnapshot: Codable, Equatable {
    var fetchedAt = 0
    var agents: [AgentUsage] = []
}

func cachedUsage() -> UsageSnapshot? {
    (try? Data(contentsOf: Paths.usage)).flatMap { try? JSONDecoder().decode(UsageSnapshot.self, from: $0) }
}

/// Asks the logged-in agents: all of them, or only those whose reading is due. Takes seconds: never call it on the main thread.
func fetchUsage(all: Bool) -> UsageSnapshot? {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: Paths.cli)
    p.arguments = ["usage", "--json"] + (all ? [] : ["--due"])
    let out = Pipe(); p.standardOutput = out; p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { return nil }
    let data = out.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    return try? JSONDecoder().decode(UsageSnapshot.self, from: data)
}

// MARK: unix socket, one JSON line each way

/// Returns nil when the core isn't running.
func sendReq(_ r: Req) -> Resp? {
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { return nil }
    defer { close(fd) }
    var a = sockaddr_un()
    a.sun_family = sa_family_t(AF_UNIX)
    _ = withUnsafeMutablePointer(to: &a.sun_path) {
        $0.withMemoryRebound(to: CChar.self, capacity: 104) { p in Paths.sock.withCString { strncpy(p, $0, 103) } }
    }
    let ok = withUnsafePointer(to: &a) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
    guard ok == 0 else { return nil }
    var tv = timeval(tv_sec: 5, tv_usec: 0)
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
    guard var line = try? makeEncoder().encode(r) else { return nil }
    line.append(10)
    _ = line.withUnsafeBytes { write(fd, $0.baseAddress, line.count) }
    var out = Data(), buf = [UInt8](repeating: 0, count: 4096)
    while !out.contains(10) {
        let n = read(fd, &buf, buf.count)
        if n <= 0 { break }
        out.append(contentsOf: buf.prefix(n))
    }
    return try? makeDecoder().decode(Resp.self, from: out)
}

/// Like sendReq, but starts the bundled core first if it isn't running.
func call(_ r: Req) -> Resp? {
    if let resp = sendReq(r) { return resp }
    let p = Process()
    p.executableURL = URL(fileURLWithPath: Paths.cli)
    p.arguments = ["serve"]
    p.standardInput = FileHandle.nullDevice; p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
    try? p.run()
    for _ in 0..<400 { usleep(10_000); if let resp = sendReq(r) { return resp } }
    return nil
}

/// Runs the bundled CLI (for lid install/uninstall, which ask for the administrator password).
func runCLI(_ args: [String]) throws {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: Paths.cli)
    p.arguments = args
    let err = Pipe(); p.standardError = err; p.standardOutput = FileHandle.nullDevice
    try p.run(); p.waitUntilExit()
    if p.terminationStatus != 0 {
        let msg = String(data: err.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        throw CaffaiError(msg.replacingOccurrences(of: "caffai: ", with: "").trimmingCharacters(in: .whitespacesAndNewlines))
    }
}

func norm(_ s: String) -> String { s.lowercased().filter { $0.isLetter || $0.isNumber } }

/// Only apps in these folders are listed (the core applies the same rule). CAFFAI_APP_ROOTS narrows it for tests.
let appRoots: [String] = ProcessInfo.processInfo.environment["CAFFAI_APP_ROOTS"].map { $0.split(separator: ":").map(String.init) }
    ?? ["/Applications/", "/System/Applications/", NSHomeDirectory() + "/Applications/"]
let protectedApps: Set<String> = ["finder", "dock", "systemuiserver", "loginwindow", "controlcenter", "notificationcenter", "caffai", "caffaiapp"]

enum RunLocation {
    static func isTemporary(path: String, onReadOnlyVolume: Bool, home: String = NSHomeDirectory()) -> Bool {
        path.contains("/AppTranslocation/") || path.hasPrefix(home + "/Downloads/") || (path.hasPrefix("/Volumes/") && onReadOnlyVolume)
    }
}
