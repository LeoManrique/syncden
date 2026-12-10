package app.syncden.ui.addfolder

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import app.syncden.contract.ContractCopy
import app.syncden.ui.PhoneCopy
import app.syncden.ui.components.ActionButton
import app.syncden.ui.components.AppIcon
import app.syncden.ui.components.Hairline
import app.syncden.ui.components.LinkRow
import app.syncden.ui.components.Section
import app.syncden.ui.devices.Devices
import app.syncden.ui.devices.deviceName
import app.syncden.ui.fillCopy
import app.syncden.ui.joinNames
import app.syncden.ui.shell.Back
import app.syncden.ui.shell.PageScaffold
import app.syncden.ui.theme.LocalTokens
import app.syncden.ui.theme.Metrics

/**
 * The first step of adding a folder: join one the account's other devices
 * sync ([onJoin] with its id), or start a new one ([onNewFolder]). The folders
 * to join are the account's devices' folders less [localIds], this device's.
 */
@Composable
fun AddFolderScreen(
    back: Back,
    devices: Devices,
    localIds: Set<String>,
    onJoin: (folderId: String) -> Unit,
    onNewFolder: () -> Unit,
) {
    val tokens = LocalTokens.current
    val joinable = devices.remoteOnlyFolders(localIds)
    PageScaffold(title = ContractCopy.addFolderTitle, back = back) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(bottom = Metrics.pagePadding),
            verticalArrangement = Arrangement.spacedBy(Metrics.stackSpacing),
        ) {
            Text(ContractCopy.addFolderSubtitle, color = tokens.textMuted, fontSize = Metrics.fontLabel)
            when {
                !devices.known -> Text(ContractCopy.devicesUnknown, color = tokens.textFaint, fontSize = Metrics.fontLabel)
                joinable.isNotEmpty() -> Section(ContractCopy.addFolderOtherDevices) {
                    joinable.forEachIndexed { index, folder ->
                        if (index > 0) Hairline()
                        LinkRow(
                            icon = AppIcon.Folder,
                            title = folder.id,
                            detail = fillCopy(ContractCopy.addFolderOnDevices, "names" to joinNames(folder.devices.map(::deviceName))),
                            onClick = { onJoin(folder.id) },
                        )
                    }
                }
            }
            ActionButton(
                text = PhoneCopy.NEW_FOLDER,
                onClick = onNewFolder,
                icon = AppIcon.Plus,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}
