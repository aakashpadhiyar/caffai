import SwiftUI
import AppKit

let accent = Color(red: 1, green: 0.353, blue: 0.212)      // #ff5a36

// MARK: the cup (same drawing as assets/icon.svg, driven by two numbers so it can animate)

struct Draw: Shape {
    let f: (CGFloat) -> Path
    func path(in r: CGRect) -> Path { f(min(r.width, r.height) / 20).applying(.init(translationX: r.minX, y: r.minY)) }
}

private func scaled(_ s: CGFloat, _ build: (inout Path) -> Void) -> Path {
    var p = Path(); build(&p)
    return p.applying(.init(scaleX: s, y: s))
}

private func cupBody(_ top: CGFloat) -> (CGFloat) -> Path {
    { s in scaled(s) { p in
        p.move(to: .init(x: 4, y: top)); p.addLine(to: .init(x: 14, y: top)); p.addLine(to: .init(x: 14, y: 13))
        p.addCurve(to: .init(x: 10, y: 17), control1: .init(x: 14, y: 15.2), control2: .init(x: 12.2, y: 17))
        p.addLine(to: .init(x: 8, y: 17))
        p.addCurve(to: .init(x: 4, y: 13), control1: .init(x: 5.8, y: 17), control2: .init(x: 4, y: 15.2))
        p.closeSubpath()
    } }
}

private let handle: (CGFloat) -> Path = { s in scaled(s) { p in
    p.move(to: .init(x: 14, y: 11)); p.addLine(to: .init(x: 15, y: 11))
    p.addCurve(to: .init(x: 16.7, y: 12.7), control1: .init(x: 15.94, y: 11), control2: .init(x: 16.7, y: 11.76))
    p.addCurve(to: .init(x: 15, y: 14.4), control1: .init(x: 16.7, y: 13.64), control2: .init(x: 15.94, y: 14.4))
    p.addLine(to: .init(x: 13.8, y: 14.4))
} }

private let steamPath: (CGFloat) -> Path = { s in scaled(s) { p in
    p.move(to: .init(x: 7.5, y: 7.6)); p.addLine(to: .init(x: 9.7, y: 5.7)); p.addLine(to: .init(x: 7.5, y: 3.8))
    p.move(to: .init(x: 11, y: 7.6)); p.addLine(to: .init(x: 13.5, y: 7.6))
} }

private let lidPath: (CGFloat) -> Path = { s in scaled(s) { p in
    p.move(to: .init(x: 2.5, y: 9.2)); p.addLine(to: .init(x: 15.5, y: 9.2))
} }

private let dotPath: (CGFloat) -> Path = { s in scaled(s) { p in p.addEllipse(in: CGRect(x: 14.8, y: 1.8, width: 4.4, height: 4.4)) } }

struct CupView: View {
    var fill: CGFloat          // 0 empty, 1 full
    var steam: CGFloat         // 0 hidden, 1 drawn
    var lid = false
    var dot = false

    var body: some View {
        GeometryReader { g in
            let s = min(g.size.width, g.size.height) / 20
            let line = StrokeStyle(lineWidth: 1.5 * s, lineCap: .round, lineJoin: .round)
            ZStack {
                Draw(f: cupBody(10)).fill().opacity(0.9).scaleEffect(y: fill, anchor: UnitPoint(x: 0.5, y: 0.85))
                Draw(f: cupBody(9.5)).stroke(style: line)
                Draw(f: handle).stroke(style: line)
                Draw(f: steamPath).trim(from: 0, to: steam).stroke(style: StrokeStyle(lineWidth: 1.6 * s, lineCap: .round, lineJoin: .round))
                if lid { Draw(f: lidPath).stroke(style: line) }
                if dot { Draw(f: dotPath).fill() }
            }
            .frame(width: g.size.width, height: g.size.height)
        }
    }
}

// MARK: popover

struct PopoverView: View {
    @ObservedObject var m: Model
    @Environment(\.accessibilityReduceMotion) var reduce
    @Namespace private var ns
    var onSettings: () -> Void
    var onQuit: () -> Void

    static let durations: [(String, String)] = [("∞", "forever"), ("30m", "30m"), ("1h", "1h"), ("2h", "2h"), ("4h", "4h"), ("quiet", "quiet 10m")]

    var focusOn: Bool { m.draft.focus }
    var quietOK: Bool { focusOn && !m.draft.keep.isEmpty }
    /// "quiet" needs kept apps; without them the ∞ chip shows as the selection (matches Model.spec()).
    var shownDur: String { m.draft.dur == "quiet 10m" && !quietOK ? "forever" : m.draft.dur }
    func anim<V: Equatable>(_ a: Animation, _ v: V) -> Animation? { reduce ? nil : a }

    var subtitle: String {
        guard m.st.on, let sp = m.st.spec else { return m.st.lastEnd.map { "Ended: \($0)" } ?? "Sleeps normally" }
        var t = m.st.untilText ?? ""
        if !sp.keep.isEmpty { t += " · \(sp.keep.count) kept, \(m.st.slowed + m.st.paused) \(sp.others == "freeze" ? "paused" : "slowed")" }
        return t.prefix(1).uppercased() + t.dropFirst()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                CupView(fill: m.st.on ? 1 : 0, steam: m.st.on ? 1 : 0, lid: m.st.on && m.st.spec?.lid == true, dot: m.st.on && focusOn)
                    .frame(width: 44, height: 44)
                    .animation(anim(.easeOut(duration: 0.2), m.st.on), value: m.st.on)
                VStack(alignment: .leading, spacing: 2) {
                    Text(m.st.on ? "Awake" : "Off").font(.system(size: 17, weight: .semibold))
                    Text(subtitle).font(.system(size: 12)).foregroundColor(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                Toggle("Keep awake", isOn: Binding(get: { m.st.on }, set: { _ in m.toggle() }))
                    .toggleStyle(.switch).labelsHidden().tint(accent)
            }
            if let e = m.error { Text(e).font(.system(size: 12)).foregroundColor(.red).fixedSize(horizontal: false, vertical: true) }
            // the helper's own warning is the "Fix" row below
            if m.st.on, m.helperOK, let w = m.st.warning { Text(w).font(.system(size: 12)).foregroundColor(.red).fixedSize(horizontal: false, vertical: true) }

            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 6), spacing: 6) {
                ForEach(Self.durations, id: \.1) { label, value in
                    let selected = shownDur == value
                    let disabled = value == "quiet 10m" && !quietOK
                    Button { m.draft.dur = value; if !m.st.on { m.startNow() } } label: {
                        Text(label).font(.system(size: 12)).frame(maxWidth: .infinity, minHeight: 26)
                            .foregroundColor(selected ? Color(nsColor: .windowBackgroundColor) : .primary)
                            .background {
                                if selected { RoundedRectangle(cornerRadius: 6).fill(Color.primary).matchedGeometryEffect(id: "sel", in: ns) }
                                else { RoundedRectangle(cornerRadius: 6).stroke(Color.secondary.opacity(0.3)) }
                            }
                    }
                    .buttonStyle(.plain).disabled(disabled).opacity(disabled ? 0.4 : 1)
                    .accessibilityLabel(value).accessibilityAddTraits(selected ? .isSelected : [])
                }
            }
            .animation(anim(.easeInOut(duration: 0.12), shownDur), value: shownDur)

            card {
                row("Keep display on", "sun.max", Binding(get: { m.draft.displayAwake }, set: { m.draft.displayAwake = $0 }))
                row("Run with lid closed", "laptopcomputer", Binding(get: { m.draft.lid }, set: { m.draft.lid = $0 }))
                if (m.draft.lid || (m.st.on && m.st.spec?.lid == true)) && !m.helperOK {
                    HStack(spacing: 6) {
                        Image(systemName: "exclamationmark.triangle.fill").frame(width: 18)
                        Text("Lid mode needs setup")
                        Spacer()
                        Button("Fix") {
                            do { try m.installLid(); m.error = nil } catch { m.error = "\(error)" }
                            m.refresh()
                        }
                        .controlSize(.small).help("Installs the lid helper. Asks for your password.")
                    }
                    .font(.system(size: 11)).foregroundColor(.red)
                }
                focusSection
            }
            if let agents = m.usage?.agents, !agents.isEmpty {
                card { agentsSection(agents) }
            }
            HStack(spacing: 10) {
                Button(action: onSettings) { Label("Settings", systemImage: "gearshape") }.keyboardShortcut(",", modifiers: .command)
                Spacer()
                Button { NSWorkspace.shared.open(Dev.website) } label: { Text("Aakash Padhiyar") }.help("caffai \(Dev.version) · \(Dev.website.absoluteString)")
                Button("Quit", action: onQuit).keyboardShortcut("q", modifiers: .command)
            }
            .buttonStyle(.plain).font(.system(size: 12)).foregroundColor(.secondary)
        }
        .padding(14).frame(width: 340)
    }

    func card<V: View>(@ViewBuilder _ content: () -> V) -> some View {
        VStack(alignment: .leading, spacing: 10, content: content)
            .padding(10).frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.05)))
    }

    func row(_ title: String, _ icon: String, _ b: Binding<Bool>) -> some View {
        HStack(spacing: 6) {
            Image(systemName: icon).font(.system(size: 12)).foregroundColor(.secondary).frame(width: 18).accessibilityHidden(true)
            Text(title).font(.system(size: 13))
            Spacer()
            Toggle(title, isOn: b).toggleStyle(.switch).labelsHidden().tint(accent).controlSize(.small)
        }
    }

    /// "93% · 4:10 PM" or "56% · Fri". A dash once the reset has passed: the number is from before it.
    static func usageText(_ w: UsageWindow?, now: Date = Date()) -> String {
        guard let w else { return "–" }
        let pct = "\(Int(w.left.rounded()))%"
        guard let r = w.resetsAt else { return pct }
        let reset = Date(timeIntervalSince1970: TimeInterval(r))
        if reset <= now { return "–" }
        let f = DateFormatter()
        if reset.timeIntervalSince(now) < 86400 { f.timeStyle = .short } else { f.setLocalizedDateFormatFromTemplate("EEE") }
        return "\(pct) · \(f.string(from: reset))"
    }

    /// Where a limit starts to matter: the meter turns orange and the reset time shows.
    static let lowLeft = 20.0

    static func cellText(_ w: UsageWindow?, now: Date = Date()) -> String {
        let full = usageText(w, now: now)
        guard let w, w.left > lowLeft else { return full }
        return full.components(separatedBy: " · ")[0]
    }

    /// Percent left over a small meter. The number carries the meaning; the colour only draws the eye.
    func usageCell(_ w: UsageWindow?, _ name: String) -> some View {
        let text = Self.cellText(w)
        let left = text == "–" ? nil : w?.left
        let low = (left ?? 100) <= Self.lowLeft
        let out = (left ?? 100) <= 0
        return VStack(alignment: .trailing, spacing: 3) {
            Text(text).font(.system(size: 11, weight: low ? .semibold : .regular).monospacedDigit()).foregroundColor(out ? .red : low ? .primary : .secondary)
            Capsule().fill(Color.primary.opacity(0.1)).frame(width: 48, height: 3)
                .overlay(alignment: .leading) {
                    Capsule().fill(low ? Color.orange : Color.primary.opacity(0.45)).frame(width: 48 * min(max(left ?? 0, 0), 100) / 100, height: 3)
                }
        }
        .frame(width: 82, alignment: .trailing)
        .help("\(name): \(Self.usageText(w))")
        .accessibilityElement(children: .ignore).accessibilityLabel("\(name): \(Self.usageText(w)) left")
    }

    static func ageText(_ seconds: Int) -> String {
        seconds < 60 ? "just now" : seconds < 3600 ? "\(seconds / 60)m ago" : "\(seconds / 3600)h ago"
    }

    /// Ticked agents first, including any that can no longer be read: there must be a row to untick.
    static func agentRows(_ agents: [AgentUsage], picked: [String]) -> [AgentUsage] {
        let gone = picked.filter { id in !agents.contains { $0.id == id } }.map { AgentUsage(id: $0, name: $0, error: "not logged in") }
        return gone + agents.filter { picked.contains($0.id) } + agents.filter { !picked.contains($0.id) }
    }

    func agentsSection(_ agents: [AgentUsage]) -> some View {
        let shown = Self.agentRows(agents, picked: m.picked)
        return VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Text("Agents").font(.system(size: 13)).help("Updated \(m.usageAge)")
                if m.checking { ProgressView().controlSize(.small).scaleEffect(0.6).frame(height: 10) }
                Spacer()
                ForEach(["5h left", "week left"], id: \.self) { Text($0).font(.system(size: 11)).foregroundColor(.secondary).frame(width: 82, alignment: .trailing) }
            }
            ForEach(shown) { a in agentRow(a) }
        }
    }

    func agentRow(_ a: AgentUsage) -> some View {
        let of = { (label: String) in a.windows.first { $0.label == label } }
        // the monthly pool only matters here when it is all there is, or when it is what ran out
        let month = of("month").flatMap { $0.left <= 0 || a.windows.count == 1 ? $0 : nil }
        let picked = m.picked.contains(a.id)
        return VStack(alignment: .leading, spacing: 1) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Button { m.togglePick(a.id) } label: {
                    HStack(spacing: 5) {
                        Image(systemName: picked ? "checkmark.circle.fill" : "circle").foregroundColor(picked ? accent : .secondary)
                        Text(a.name).lineLimit(1)
                    }
                    .font(.system(size: 12)).frame(minHeight: 22).contentShape(Rectangle())
                }
                .buttonStyle(.plain).help("Tick if you're working on it").accessibilityLabel("Working on \(a.name)").accessibilityAddTraits(picked ? .isSelected : [])
                Spacer(minLength: 4)
                if a.error == nil {
                    usageCell(of("5h"), "\(a.name), 5 hour")
                    usageCell(of("week"), "\(a.name), week")
                }
            }
            if let e = a.error { Text(e).font(.system(size: 11)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true).padding(.leading, 20) }
            if let month { Text("month left: \(Self.usageText(month))").font(.system(size: 11)).foregroundColor(month.left <= 0 ? .red : .secondary).padding(.leading, 20) }
        }
    }

    var focusSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            row("Focus Run", "scope", Binding(get: { m.draft.focus }, set: { m.setFocus($0) }))
            if m.draft.focus {
                Picker("Other apps", selection: $m.draft.others) {
                    Text("Leave").tag("leave"); Text("Slow").tag("slow"); Text("Freeze").tag("freeze")
                }.pickerStyle(.segmented).labelsHidden()
                if m.draft.others == "freeze" {
                    Text("Frozen apps resume when you open them.")
                        .font(.system(size: 11)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                if m.draft.keep.isEmpty {
                    Text("Click Keep on the apps you need.").font(.system(size: 11)).foregroundColor(.secondary)
                }
                ScrollView {
                    VStack(spacing: 2) {
                        ForEach(m.apps) { a in
                            HStack(spacing: 9) {
                                Image(nsImage: a.icon).resizable().frame(width: 22, height: 22)
                                VStack(alignment: .leading, spacing: 0) {
                                    Text(a.name).font(.system(size: 13)).lineLimit(1)
                                    Text(a.state == "keep" ? "kept awake" : a.state == "slow" ? "slowed" : a.state == "freeze" ? "paused" : "running")
                                        .font(.system(size: 11)).foregroundColor(.secondary)
                                }
                                Spacer()
                                Button(a.state == "keep" ? "Kept" : "Keep") { m.toggleKeep(a.name) }
                                    .buttonStyle(.bordered).controlSize(.small).tint(a.state == "keep" ? accent : nil)
                            }
                            .opacity(a.state == "slow" ? 0.55 : a.state == "freeze" ? 0.4 : 1)
                            .animation(anim(.easeOut(duration: 0.15), a.state), value: a.state)
                            .transition(.opacity.combined(with: .move(edge: .top)))
                        }
                    }
                }
                .frame(height: min(CGFloat(m.apps.count) * 36 + 4, 200))
            }
        }
        .animation(anim(.easeInOut(duration: 0.15), m.draft.focus), value: m.draft.focus)
    }
}
