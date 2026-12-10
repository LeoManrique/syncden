import SwiftUI
import SyncdenKit

/// Where a list of changes sits: the Activity page (every folder, or one
/// picked by its filter) or a folder page's own Changes tab.
enum ChangeListPlace {
    case activity(showsFolder: Bool)
    case folderPage
}

/// The groups of one day (or a Changes tab's latest) as a card of rows.
/// `selection` is the `event_id` of the change whose details show beside the
/// list.
struct ChangeList: View {
    @Environment(\.tokens) private var tokens
    let groups: [ChangeGroup]
    let place: ChangeListPlace
    @Binding var selection: String?

    var body: some View {
        DividedRows(items: groups, id: \.id) { ChangeGroupRow(group: $0, place: place, selection: $selection) }
            .card(tokens)
    }
}

/// One group, such as "Modified 2 files", with where, the other device that
/// made it, and when. A lone change picks itself, showing its details; a group
/// unfolds into its changes, each of which picks itself the same way.
struct ChangeGroupRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let group: ChangeGroup
    let place: ChangeListPlace
    @Binding var selection: String?
    @State private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if group.isSingle {
                let event = group.newest
                Button { selection = event.event_id } label: { summary }
                    .buttonStyle(.plain)
                    .rowHighlight(selected: selection == event.event_id)
                    .help(ChangeGroup.pathText(event))
            } else {
                Button {
                    withAnimation(.snappy(duration: 0.2)) { expanded.toggle() }
                } label: {
                    summary
                }
                .buttonStyle(.plain)
                .rowHighlight()
            }
            if expanded { details }
        }
    }

    private var summary: some View {
        let style = StatusStyles.activity(group.kind)
        let time = formatTimeAgo(group.newest.created_at, now: model.tick.now)
        return HStack(spacing: 12) {
            StatusLead(style: style)
            VStack(alignment: .leading, spacing: 2) {
                Text("\(Text(style.label).foregroundStyle(tokens.textSecondary)) \(Text(group.object).foregroundStyle(tokens.textPrimary))")
                    .font(.system(size: Metrics.fontBody, weight: .medium))
                    .lineLimit(1).truncationMode(.tail)
                if !location.isEmpty {
                    Text(location)
                        .font(.system(size: Metrics.fontCaption))
                        .foregroundStyle(tokens.textMuted)
                        .lineLimit(1).truncationMode(.tail)
                }
            }
            Spacer(minLength: 8)
            // Changes made here carry no mark: they are most of the list.
            if let origin = group.origin {
                let device = model.devices.deviceLabel(origin)
                TokenPill(text: device.short, color: \.accentPrimary, bg: \.accentSubtle)
                    .help(device.full)
            }
            Text(time.label)
                .font(.system(size: Metrics.fontCaption).monospacedDigit())
                .foregroundStyle(tokens.textMuted)
                .frame(minWidth: 48, alignment: .trailing)
                .help(time.tooltip)
            Icon(name: .chevronRight, size: 9)
                .rotationEffect(.degrees(expanded ? 90 : 0))
                .foregroundStyle(tokens.textFaint)
                .opacity(group.isSingle ? 0 : 1)
                .frame(width: 10)
        }
        .padding(.horizontal, 16).padding(.vertical, 9)
        .contentShape(Rectangle())
    }

    private var location: String {
        let showsFolder = if case .activity(showsFolder: true) = place { true } else { false }
        return group.location(showsFolder: showsFolder, nameOf: model.config.name(of:))
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(group.events, id: \.event_id) { event in
                Button { selection = event.event_id } label: { detailLine(event) }
                    .buttonStyle(.plain)
                    .rowHighlight(selected: selection == event.event_id)
            }
        }
        .padding(.bottom, 8)
    }

    /// One change of an unfolded group, with its own time: a file rewritten
    /// several times has a line per write.
    private func detailLine(_ event: FileEventInfo) -> some View {
        let style = StatusStyles.activity(event.event_type)
        let text = ChangeGroup.pathText(event)
        let time = formatTimeAgo(event.created_at, now: model.tick.now)
        return HStack(spacing: 8) {
            Icon(name: event.is_directory ? .folder : style.icon, size: 10)
                .foregroundStyle(tokens[keyPath: style.color])
                .frame(width: 12)
            Text(text)
                .font(.system(size: Metrics.fontLabel))
                .foregroundStyle(tokens.textSecondary)
                .lineLimit(1).truncationMode(.middle)
                .help(text)
            Spacer(minLength: 8)
            Text(time.label)
                .font(.system(size: Metrics.fontCaption).monospacedDigit())
                .foregroundStyle(tokens.textMuted)
                .help(time.tooltip)
        }
        .padding(.leading, 54).padding(.trailing, 38).padding(.vertical, 4)
        .contentShape(Rectangle())
    }
}

/// A feed with nothing to list yet: placeholder rows while its first read
/// is out, or the failure with a Retry.
struct FeedPlaceholder: View {
    @Environment(\.tokens) private var tokens
    let feed: EventFeed

    var body: some View {
        Group {
            if feed.failed {
                EmptyState(icon: .failed, title: ContractCopy.activityLoadFailed) {
                    Button(ContractCopy.filesRetry) { Task { await feed.retry() } }
                        .buttonStyle(SecondaryButtonStyle())
                        .disabled(feed.loading)
                }
            } else {
                VStack(spacing: 14) {
                    ForEach(0..<4, id: \.self) { _ in Skeleton(height: 26) }
                }
                .padding(16)
            }
        }
        .card(tokens)
    }
}
