package app.syncden.ui

import app.syncden.contract.ConfigDamage
import app.syncden.contract.ConfigDamageReason
import app.syncden.contract.ContractCopy

/**
 * A folder's watch state in a word. `null` for no
 * status yet, or one this build does not know.
 */
fun watchStatusLabel(status: String?): String? =
    when (status) {
        "watching" -> ContractCopy.watchBadgeWatching
        "paused" -> ContractCopy.watchBadgePaused
        "degraded" -> ContractCopy.watchBadgeDegraded
        "unarmed" -> ContractCopy.watchBadgeUnarmed
        "on_demand" -> ContractCopy.watchBadgeOnDemand
        "error" -> ContractCopy.watchBadgeError
        else -> null
    }

/**
 * The line under a `degraded`, `unarmed` or `error` row, nothing for the
 * others. A reason outside the contract's set is
 * shown as the core sent it, so an additive reason never hides.
 */
fun watchExplanation(status: String?, reason: String?): String? =
    when (status) {
        "degraded" -> ContractCopy.watchExplainDegraded
        "unarmed" -> ContractCopy.watchExplainUnarmed
        "error" ->
            when (reason) {
                "root missing" -> ContractCopy.watchExplainRootMissing
                "root is not a directory" -> ContractCopy.watchExplainRootNotADirectory
                "root unreadable" -> ContractCopy.watchExplainRootUnreadable
                "folder marker missing" -> ContractCopy.watchExplainMarkerMissing
                null -> ContractCopy.watchExplainError
                else -> reason
            }
        else -> null
    }

/** The damaged configuration's line for [damage]'s reason. */
fun configDamageBody(damage: ConfigDamage): String =
    when (damage.reason) {
        ConfigDamageReason.Unreadable -> ContractCopy.configDamageBodyUnreadable
        ConfigDamageReason.Unparseable -> ContractCopy.configDamageBodyUnparseable
        ConfigDamageReason.Empty -> ContractCopy.configDamageBodyEmpty
    }
