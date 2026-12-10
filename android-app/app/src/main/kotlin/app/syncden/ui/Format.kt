package app.syncden.ui

import app.syncden.contract.ContractCopy
import java.time.Duration
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException
import java.time.format.FormatStyle
import java.util.Locale
import kotlin.math.floor
import kotlin.math.ln
import kotlin.math.pow

/** A byte count for display: powers of 1024, one decimal dropped when it is zero. */
fun formatSize(bytes: Long): String {
    if (bytes <= 0) return "0 B"
    val units = listOf("B", "KB", "MB", "GB", "TB")
    val exponent = minOf(floor(ln(bytes.toDouble()) / ln(1024.0)).toInt(), units.lastIndex)
    val scaled = bytes / 1024.0.pow(exponent)
    val rounded = String.format(Locale.ROOT, "%.1f", scaled).removeSuffix(".0")
    return "$rounded ${units[exponent]}"
}

/**
 * How long before [now] the RFC 3339 [timestamp] was: "just now" under 5 s,
 * then seconds, minutes, hours and days, and the date itself from 30 days on.
 * Empty for a timestamp that does not parse.
 */
fun formatTimeAgo(timestamp: String, now: Instant): String {
    val at = parseInstant(timestamp) ?: return ""
    val seconds = Duration.between(at, now).seconds
    val minutes = seconds / 60
    val hours = minutes / 60
    val days = hours / 24
    return when {
        seconds < 5 -> "just now"
        seconds < 60 -> "${seconds}s ago"
        minutes < 60 -> "${minutes}m ago"
        hours < 24 -> "${hours}h ago"
        days < 30 -> "${days}d ago"
        else -> DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withZone(ZoneId.systemDefault()).format(at)
    }
}

/** The local hour and minute of the RFC 3339 [timestamp], or `null` when it does not parse. */
fun formatTime(timestamp: String, zone: ZoneId = ZoneId.systemDefault()): String? {
    val at = parseInstant(timestamp) ?: return null
    return DateTimeFormatter.ofLocalizedTime(FormatStyle.SHORT).withZone(zone).format(at)
}

/**
 * The local date and time of the RFC 3339 [timestamp]: the medium date and
 * the short time, or `null` when it does not parse.
 */
fun formatDateTime(timestamp: String, zone: ZoneId = ZoneId.systemDefault()): String? {
    val at = parseInstant(timestamp) ?: return null
    return DateTimeFormatter.ofLocalizedDateTime(FormatStyle.MEDIUM, FormatStyle.SHORT).withZone(zone).format(at)
}

/**
 * A contract text with its `{name}` placeholders filled in:
 * `fillCopy("{count} folders paused", "count" to 2)` is "2 folders paused".
 */
fun fillCopy(template: String, vararg values: Pair<String, Any>): String =
    values.fold(template) { text, (key, value) -> text.replace("{$key}", value.toString()) }

/**
 * Folder names as a sentence reads them: "tesis", "tesis and notes",
 * "tesis, notes and music", "tesis, notes and 2 more".
 */
fun joinNames(names: List<String>): String =
    when (names.size) {
        0 -> ""
        1 -> names[0]
        2 -> fillCopy(ContractCopy.homeNamesTwo, "first" to names[0], "second" to names[1])
        3 -> fillCopy(ContractCopy.homeNamesThree, "first" to names[0], "second" to names[1], "third" to names[2])
        else -> fillCopy(ContractCopy.homeNamesMore, "first" to names[0], "second" to names[1], "count" to names.size - 2)
    }

/** "1 file", "245 files". */
fun fileCount(count: Long): String =
    if (count == 1L) ContractCopy.homeFileCountOne else fillCopy(ContractCopy.homeFileCount, "count" to count)

/** "1 folder", "4 folders". */
fun folderCount(count: Int): String =
    if (count == 1) ContractCopy.homeFolderCountOne else fillCopy(ContractCopy.homeFolderCount, "count" to count)

/** The RFC 3339 [timestamp] as an instant, or `null` when it does not parse. */
fun parseInstant(timestamp: String): Instant? =
    try {
        Instant.parse(timestamp)
    } catch (e: DateTimeParseException) {
        null
    }

/** The last component of a wire path, which is `/`-joined on every platform. */
fun basename(path: String): String = path.split('/').lastOrNull { it.isNotEmpty() } ?: path

/** Everything before a wire path's last component; empty for a top-level path. */
fun dirname(path: String): String = path.substringBeforeLast('/', missingDelimiterValue = "")

/**
 * A rename's two sides as a row shows them: the basenames when both sides
 * share a directory, else the whole paths, so a move reads as a move.
 */
fun renameSides(oldPath: String, newPath: String): Pair<String, String> =
    if (dirname(oldPath) == dirname(newPath)) {
        basename(oldPath) to basename(newPath)
    } else {
        oldPath to newPath
    }

/** "1 day", "3 days": [count] and its noun, with an `s` past one. */
fun pluralize(count: Int, singular: String): String = "$count ${if (count == 1) singular else "${singular}s"}"

/** A plan's display name, or its id with the first letter upper-cased when the relay sent none. */
fun planTitle(name: String, id: String): String = name.ifEmpty { id.replaceFirstChar { it.uppercase() } }
