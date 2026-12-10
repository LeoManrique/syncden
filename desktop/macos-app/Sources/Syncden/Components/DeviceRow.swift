import SwiftUI
import SyncdenKit

/// A device of the account: its glyph, name, system and presence. With
/// `showsFolders` a third line names the folders it syncs, or says it syncs
/// none.
struct DeviceRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.tokens) private var tokens
    let device: AccountDevice
    var showsFolders = false

    var body: some View {
        let name = model.devices.name(device)
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: Metrics.radiusControl, style: .continuous)
                    .fill(tokens.surfaceHover).frame(width: 28, height: 28)
                Icon(name: DeviceCopy.icon(device.os), size: 13).foregroundStyle(tokens.textSecondary)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(name)
                    .font(.system(size: Metrics.fontBody))
                    .foregroundStyle(tokens.textPrimary)
                    .lineLimit(1).truncationMode(.middle)
                    .help(name)
                caption(detail)
                if showsFolders {
                    caption(folders).help(folders)
                }
            }
            Spacer(minLength: 8)
            if device.this_device {
                Badge(text: ContractCopy.devicesThisDevice, kind: .neutral)
            } else if device.online {
                Badge(text: ContractCopy.devicesOnline, kind: .success)
            } else {
                Badge(text: ContractCopy.devicesOffline, kind: .neutral)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 9)
    }

    private func caption(_ text: String) -> some View {
        Text(text)
            .font(.system(size: Metrics.fontCaption))
            .foregroundStyle(tokens.textMuted)
            .lineLimit(1)
    }

    private var detail: String { DeviceCopy.detail(device, now: model.tick.now) }

    private var folders: String { DeviceCopy.folders(device, nameOf: model.config.name(of:)) }
}
