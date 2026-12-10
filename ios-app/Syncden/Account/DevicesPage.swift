import SwiftUI
import SyncdenKit

/// Every device on the account, this one first, each with its system, the
/// folders it syncs and whether it is online. Devices are removed on the web
/// dashboard, behind Manage. The list is read again every
/// `devicesPollInterval` while the page shows.
struct DevicesPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var linkError: String?

    var body: some View {
        List {
            if let linkError {
                Text(linkError).font(.footnote).foregroundStyle(.red)
            }
            // Until the list holds this device the relay hasn't answered:
            // say so rather than show a partial list.
            if model.devices.known {
                ForEach(model.devices.devices, id: \.device_id) { DeviceRow(device: $0) }
            } else {
                Text(ContractCopy.devicesUnknown).foregroundStyle(.secondary)
            }
        }
        .navigationTitle(ContractCopy.accountDevices)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button(ContractCopy.accountDevicesManage, systemImage: IconName.external.systemName) {
                    linkError = nil
                    openURL.dashboard(model.dashboardPage(.devices)) { linkError = $0 }
                }
                .labelStyle(.titleAndIcon)
            }
        }
        .onAppear { model.devices.watch() }
        .onDisappear { model.devices.unwatch() }
    }
}

/// A device: its glyph, name, system, the folders it syncs (left out where
/// the list is one folder's), and whether it is this device, online or
/// offline.
struct DeviceRow: View {
    @Environment(AppModel.self) private var model
    let device: AccountDevice
    var showsFolders = true

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: DeviceCopy.icon(device.os).systemName)
                .foregroundStyle(.secondary)
                .frame(width: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(model.devices.name(device)).lineLimit(1).truncationMode(.middle)
                Text(DeviceCopy.detail(device, now: model.tick.now))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                if showsFolders {
                    Text(DeviceCopy.folders(device, nameOf: model.config.name(of:)))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
            }
            Spacer(minLength: 8)
            Text(DeviceCopy.presence(device))
                .font(.footnote)
                .foregroundStyle(device.online && !device.this_device ? .green : .secondary)
        }
    }
}
