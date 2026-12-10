package app.syncden.storage

import app.syncden.contract.ContractPolicy
import java.text.Normalizer
import java.util.Locale

/** The character a run of anything else collapses to; one of the contract's extra id characters. */
private const val JOINER = '-'

/**
 * A default folder id for [path]: its last segment, NFC-normalised and
 * lowercased, keeping ASCII letters, digits and the contract's extra id
 * characters but [JOINER]. Every other run of characters, [JOINER] included,
 * becomes one [JOINER], trimmed at the ends. "My Photos (2024)" is
 * `my-photos-2024`; the core still validates it.
 */
fun slugifyFolderId(path: String): String {
    val folderName = path.split('/', '\\').lastOrNull { it.isNotEmpty() }.orEmpty()
    val normalized = Normalizer.normalize(folderName, Normalizer.Form.NFC).lowercase(Locale.ROOT)
    val slug = StringBuilder()
    normalized.codePoints().forEach { codePoint ->
        if (isKept(codePoint)) {
            slug.appendCodePoint(codePoint)
        } else if (!slug.endsWith(JOINER)) {
            slug.append(JOINER)
        }
    }
    return slug.toString().trim(JOINER)
}

private fun isKept(codePoint: Int): Boolean {
    if (codePoint in 'a'.code..'z'.code || codePoint in '0'.code..'9'.code) return true
    val char = codePoint.toChar()
    return codePoint < 0x80 && char != JOINER && char in ContractPolicy.folderIdExtraChars
}
