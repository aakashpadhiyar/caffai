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
                    .animation(anim(.easeOut(duration: 0.45), m.st.on), value: m.st.on)
                VStack(alignment: .leading, spacing: 2) {
                    Text(m.st.on ? "Awake" : "Off").font(.system(size: 17, weight: .semibold))
                    Text(subtitle).font(.system(size: 12)).foregroundColor(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                Toggle("Keep awake", isOn: Binding(get: { m.st.on }, set: { _ in m.toggle() }))
                    .toggleStyle(.switch).labelsHidden().tint(accent)
            }
            if let e = m.error { Text(e).font(.system(size: 12)).foregroundColor(.red).fixedSize(horizontal: false, vertical: true) }
            if m.st.on, let w = m.st.warning { Text(w).font(.system(size: 12)).foregroundColor(.red).fixedSize(horizontal: false, vertical: true) }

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
            .animation(anim(.easeInOut(duration: 0.25), shownDur), value: shownDur)

            Divider()
            row("Display stays awake", Binding(get: { m.draft.displayAwake }, set: { m.draft.displayAwake = $0 }))
            Divider()
            row("Keep running with lid closed", Binding(get: { m.draft.lid }, set: { m.draft.lid = $0 }))
            if m.draft.lid && !m.helperOK {
                Text(m.st.helper ? "The lid helper doesn't trust this copy of caffai. Reinstall it in Settings → Lid & Power." : "Needs the lid helper. Install it in Settings → Lid & Power.")
                    .font(.system(size: 11)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Divider()
            focusSection
            if m.st.on, let lines = m.st.safety, !lines.isEmpty {
                Divider()
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(lines, id: \.self) { Text($0).font(.system(size: 11)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true) }
                }
                .accessibilityElement(children: .combine).accessibilityLabel("Safety limits")
            }
            Divider()
            HStack(spacing: 10) {
                Button("Settings…", action: onSettings)
                Spacer()
                Button { NSWorkspace.shared.open(Dev.website) } label: { Text("Aakash Padhiyar") }.help("caffai \(Dev.version) · \(Dev.website.absoluteString)")
                Button("Quit", action: onQuit)
            }
            .buttonStyle(.plain).font(.system(size: 12)).foregroundColor(.secondary)
        }
        .padding(14).frame(width: 340)
    }

    func row(_ title: String, _ b: Binding<Bool>) -> some View {
        HStack(spacing: 6) {
            Text(title).font(.system(size: 13))
            Spacer()
            Toggle(title, isOn: b).toggleStyle(.switch).labelsHidden().tint(accent).controlSize(.small)
        }
    }

    var focusSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            row("Focus Run", Binding(get: { m.draft.focus }, set: { m.setFocus($0) }))
            if m.draft.focus {
                Picker("Other apps", selection: $m.draft.others) {
                    Text("Leave").tag("leave"); Text("Slow").tag("slow"); Text("Freeze").tag("freeze")
                }.pickerStyle(.segmented).labelsHidden()
                if m.draft.others == "freeze" {
                    Text("Frozen apps stop completely and resume when you open them. Apps playing audio are only slowed.")
                        .font(.system(size: 11)).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                if m.draft.keep.isEmpty {
                    Text("Choose the apps to keep working. Nothing is slowed until you do.").font(.system(size: 11)).foregroundColor(.secondary)
                }
                ScrollView {
                    VStack(spacing: 2) {
                        ForEach(Array(m.apps.enumerated()), id: \.element.id) { i, a in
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
                            .animation(anim(.easeOut(duration: 0.3), a.state), value: a.state)
                            .transition(.opacity.combined(with: .move(edge: .top)))
                            .animation(reduce ? nil : .easeInOut(duration: 0.28).delay(Double(i) * 0.03), value: m.draft.focus)
                        }
                    }
                }
                .frame(height: min(CGFloat(m.apps.count) * 36 + 4, 200))
            }
        }
        .animation(anim(.easeInOut(duration: 0.28), m.draft.focus), value: m.draft.focus)
    }
}
