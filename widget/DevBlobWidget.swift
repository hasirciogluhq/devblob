// devblob — WidgetKit extension (Notification Center / desktop widget).
//
// The widget is sandboxed and cannot talk to the daemon, so the daemon writes a small summary to
// ~/Library/Application Support/devblob/widget.json and the widget reads it (read-only sandbox
// exception, see DevBlobWidget.entitlements).

import SwiftUI
import WidgetKit

struct Item: Decodable, Hashable {
    let name: String
    let detail: String
    let size: Int64
    let size_text: String
    let category: String
    let emoji: String
}

struct Summary: Decodable {
    let reclaimable: Int64
    let reclaimable_text: String
    let disk_total: Int64
    let disk_free: Int64
    let disk_free_text: String
    let entries: Int
    let projects: Int
    let scanning: Bool
    let updated_at: Int64
    let categories: [Item]
    let top: [Item]

    static let placeholder = Summary(
        reclaimable: 42_000_000_000, reclaimable_text: "42.0 GB", disk_total: 500_000_000_000,
        disk_free: 60_000_000_000, disk_free_text: "60.0 GB", entries: 120, projects: 34, scanning: false,
        updated_at: Int64(Date().timeIntervalSince1970),
        categories: [
            Item(name: "Rust", detail: "12 caches", size: 18_000_000_000, size_text: "18.0 GB", category: "rust", emoji: "🦀"),
            Item(name: "Node / JS", detail: "40 caches", size: 14_000_000_000, size_text: "14.0 GB", category: "node", emoji: "📦"),
            Item(name: "xmake", detail: "3 caches", size: 10_000_000_000, size_text: "10.0 GB", category: "xmake", emoji: "🔨"),
        ],
        top: [
            Item(name: "app/target", detail: "~/projects/app/target", size: 9_000_000_000, size_text: "9.0 GB", category: "rust", emoji: "🦀"),
            Item(name: "web/node_modules", detail: "~/projects/web/node_modules", size: 4_000_000_000, size_text: "4.0 GB", category: "node", emoji: "📦"),
            Item(name: "Homebrew download cache", detail: "~/Library/Caches/Homebrew", size: 3_000_000_000, size_text: "3.0 GB", category: "homebrew", emoji: "🍺"),
        ])

    var usedFraction: Double { disk_total > 0 ? 1 - Double(disk_free) / Double(disk_total) : 0 }
    var reclaimFraction: Double { disk_total > 0 ? min(Double(reclaimable) / Double(disk_total), usedFraction) : 0 }
}

func realHome() -> String {
    // Inside the sandbox NSHomeDirectory() is the container; the passwd entry is the real home.
    if let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir { return String(cString: dir) }
    return NSHomeDirectory()
}

func loadSummary() -> Summary? {
    let url = URL(fileURLWithPath: realHome()).appendingPathComponent("Library/Application Support/devblob/widget.json")
    guard let data = try? Data(contentsOf: url) else { return nil }
    return try? JSONDecoder().decode(Summary.self, from: data)
}

struct Entry: TimelineEntry {
    let date: Date
    let summary: Summary?
}

struct Provider: TimelineProvider {
    func placeholder(in context: Context) -> Entry { Entry(date: Date(), summary: .placeholder) }
    func getSnapshot(in context: Context, completion: @escaping (Entry) -> Void) {
        completion(Entry(date: Date(), summary: loadSummary() ?? .placeholder))
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<Entry>) -> Void) {
        let entry = Entry(date: Date(), summary: loadSummary())
        completion(Timeline(entries: [entry], policy: .after(Date().addingTimeInterval(5 * 60))))
    }
}

let accent = Color(red: 0.37, green: 0.92, blue: 0.83)

struct Gauge: View {
    let s: Summary
    var body: some View {
        ZStack {
            Circle().stroke(Color.white.opacity(0.12), lineWidth: 9)
            Circle().trim(from: 0, to: s.usedFraction - s.reclaimFraction)
                .stroke(s.usedFraction > 0.95 ? Color.red : s.usedFraction > 0.85 ? Color.orange : Color.green,
                        style: StrokeStyle(lineWidth: 9, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Circle().trim(from: s.usedFraction - s.reclaimFraction, to: s.usedFraction)
                .stroke(accent, style: StrokeStyle(lineWidth: 9, lineCap: .round))
                .rotationEffect(.degrees(-90))
            VStack(spacing: 0) {
                Text(s.reclaimable_text).font(.system(size: 15, weight: .bold, design: .rounded)).minimumScaleFactor(0.6)
                Text("freeable").font(.system(size: 9)).foregroundStyle(.secondary)
            }
        }
    }
}

struct Row: View {
    let item: Item
    let max: Int64
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(item.emoji)
                Text(item.name).font(.system(size: 11, weight: .semibold)).lineLimit(1)
                Spacer()
                Text(item.size_text).font(.system(size: 11, weight: .bold, design: .rounded)).monospacedDigit()
            }
            GeometryReader { g in
                Capsule().fill(Color.white.opacity(0.08))
                    .overlay(alignment: .leading) {
                        Capsule().fill(LinearGradient(colors: [accent, .indigo], startPoint: .leading, endPoint: .trailing))
                            .frame(width: g.size.width * CGFloat(Double(item.size) / Double(Swift.max(max, 1))))
                    }
            }.frame(height: 3)
        }
    }
}

struct DevBlobView: View {
    @Environment(\.widgetFamily) var family
    let entry: Entry

    var body: some View {
        if let s = entry.summary {
            switch family {
            case .systemSmall:
                VStack(spacing: 6) {
                    Gauge(s: s).padding(4)
                    Text("\(s.disk_free_text) free").font(.system(size: 10)).foregroundStyle(.secondary)
                }
            case .systemMedium:
                HStack(spacing: 14) {
                    VStack { Gauge(s: s).frame(width: 92, height: 92); Text("\(s.disk_free_text) free").font(.system(size: 10)).foregroundStyle(.secondary) }
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(s.top.prefix(4), id: \.self) { Row(item: $0, max: s.top.first?.size ?? 1) }
                    }
                }
            default:
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 14) {
                        Gauge(s: s).frame(width: 92, height: 92)
                        VStack(alignment: .leading, spacing: 4) {
                            Text("devblob").font(.headline)
                            Text("\(s.entries) caches in \(s.projects) projects").font(.caption).foregroundStyle(.secondary)
                            Text("\(s.disk_free_text) free").font(.caption).foregroundStyle(.secondary)
                            if s.scanning { Text("scanning…").font(.caption).foregroundStyle(accent) }
                        }
                    }
                    Divider()
                    ForEach(s.categories.prefix(3), id: \.self) { Row(item: $0, max: s.categories.first?.size ?? 1) }
                    Divider()
                    ForEach(s.top.prefix(5), id: \.self) { Row(item: $0, max: s.top.first?.size ?? 1) }
                    Spacer(minLength: 0)
                }
            }
        } else {
            VStack(spacing: 6) {
                Text("devblob").font(.headline)
                Text("Start devblob to see your caches").font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
        }
    }
}

struct DevBlobWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "DevBlobWidget", provider: Provider()) { entry in
            DevBlobView(entry: entry)
                .containerBackground(for: .widget) { Color(red: 0.09, green: 0.10, blue: 0.13) }
                .environment(\.colorScheme, .dark)
        }
        .configurationDisplayName("devblob")
        .description("Developer caches you can free, and your disk space.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
    }
}

@main
struct DevBlobWidgets: WidgetBundle {
    var body: some Widget { DevBlobWidget() }
}
