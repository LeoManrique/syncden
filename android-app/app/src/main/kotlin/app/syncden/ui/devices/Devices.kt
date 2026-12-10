package app.syncden.ui.devices

import app.syncden.contract.AccountDevice
import app.syncden.contract.ContractCopy
import app.syncden.ui.components.AppIcon
import app.syncden.ui.fillCopy
import app.syncden.ui.formatTimeAgo
import app.syncden.ui.joinNames
import java.time.Instant

/**
 * The account's devices as the relay last listed them: this device first,
 * then the others from the most recently seen. [thisDeviceId] is `null` until
 * the first read lands, and [devices] stays as last read when a read fails.
 */
data class Devices(val thisDeviceId: String? = null, val devices: List<AccountDevice> = emptyList()) {
    /** This device's row; `null` until the relay answered. */
    val thisDevice: AccountDevice? get() = devices.firstOrNull { it.this_device }

    /** Whether the list was read: it always holds this device then. */
    val known: Boolean get() = thisDevice != null

    /**
     * Who made a change: this device's own words, the device's name when
     * listed, else the start of its id (the list is empty offline).
     */
    fun label(deviceId: String): String =
        when {
            deviceId == thisDeviceId -> ContractCopy.devicesThisDevice
            else -> devices.firstOrNull { it.device_id == deviceId }?.hostname?.takeIf { it.isNotEmpty() }
                ?: deviceId.take(SHORT_DEVICE_ID)
        }

    /**
     * How many devices sync [folderId], this one included; `null` while the
     * list is not read or does not hold the folder.
     */
    fun deviceCount(folderId: String): Int? = devices.count { folderId in it.folder_ids }.takeIf { it > 0 }

    /** The other devices that sync [folderId], online ones first, then by name. */
    fun others(folderId: String): List<AccountDevice> =
        devices
            .filter { !it.this_device && folderId in it.folder_ids }
            .sortedWith(compareBy<AccountDevice> { !it.online }.thenBy(NaturalOrder) { deviceName(it) })

    /**
     * The folders other devices sync that [local] (this device's
     * configured ids) does not hold, by id: the ones to join from here.
     */
    fun remoteOnlyFolders(local: Set<String>): List<RemoteFolder> {
        val others = devices.filter { !it.this_device }
        val ids = others.flatMap { it.folder_ids }.distinct().filter { it !in local }.sorted()
        return ids.map { id -> RemoteFolder(id, others.filter { id in it.folder_ids }) }
    }

    private companion object {
        /** How much of an id names a device the list does not hold. */
        const val SHORT_DEVICE_ID = 7
    }
}

/** A folder only other devices sync, and those devices in the list's order. */
data class RemoteFolder(val id: String, val devices: List<AccountDevice>)

/** A device's name: its hostname, else its id's first characters. */
fun deviceName(device: AccountDevice): String = device.hostname?.takeIf { it.isNotEmpty() } ?: device.device_id.take(7)

/** The system a device runs, in words: "macOS", "Android", or the token itself for one this build doesn't know. */
fun osName(os: String?): String =
    when (os) {
        "darwin" -> ContractCopy.foldersOsMacos
        "windows" -> ContractCopy.foldersOsWindows
        "linux" -> ContractCopy.foldersOsLinux
        "android" -> ContractCopy.foldersOsAndroid
        "ios" -> ContractCopy.foldersOsIos
        null -> ContractCopy.foldersOsUnknown
        else -> os
    }

/** A device's icon: a phone for Android and iOS, a computer for the rest. */
fun deviceIcon(os: String?): AppIcon = if (os == "android" || os == "ios") AppIcon.Phone else AppIcon.Device

/** "macOS", or "Windows · Last seen 3h ago" for another device that is offline. */
fun deviceDetail(device: AccountDevice, now: Instant): String {
    val seen = formatTimeAgo(device.last_seen, now)
    if (device.online || device.this_device || seen.isEmpty()) return osName(device.os)
    return "${osName(device.os)} · ${fillCopy(ContractCopy.devicesLastSeen, "time" to seen)}"
}

/** The folders a device syncs, by name in natural order, or "No folders". */
fun deviceFolders(device: AccountDevice, nameOf: (String) -> String): String {
    val names = device.folder_ids.map(nameOf).sortedWith(NaturalOrder)
    return if (names.isEmpty()) ContractCopy.devicesNoFolders else joinNames(names)
}

/**
 * Names as a person sorts them: case aside, and runs of digits by their
 * value, so "mac2" comes before "mac10".
 */
object NaturalOrder : Comparator<String> {
    override fun compare(a: String, b: String): Int {
        var i = 0
        var j = 0
        while (i < a.length && j < b.length) {
            if (a[i].isDigit() && b[j].isDigit()) {
                val endA = digitsEnd(a, i)
                val endB = digitsEnd(b, j)
                val byValue = compareNumbers(a.substring(i, endA), b.substring(j, endB))
                if (byValue != 0) return byValue
                i = endA
                j = endB
            } else {
                val byChar = a[i].lowercaseChar().compareTo(b[j].lowercaseChar())
                if (byChar != 0) return byChar
                i++
                j++
            }
        }
        return (a.length - i).compareTo(b.length - j)
    }

    private fun digitsEnd(text: String, from: Int): Int {
        var end = from
        while (end < text.length && text[end].isDigit()) end++
        return end
    }

    /** Two runs of digits by value, however long: fewer significant digits is smaller. */
    private fun compareNumbers(a: String, b: String): Int {
        val trimmedA = a.trimStart('0')
        val trimmedB = b.trimStart('0')
        return if (trimmedA.length != trimmedB.length) trimmedA.length.compareTo(trimmedB.length) else trimmedA.compareTo(trimmedB)
    }
}
