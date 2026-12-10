package app.syncden.ui

import androidx.compose.runtime.saveable.listSaver
import app.syncden.contract.FolderInfo
import app.syncden.contract.FolderMode

/**
 * What a folder syncs, as the core keeps it: [mode], the [include] list
 * ("Include", kept in either mode) and the skip list [ignore]. The
 * global list is skip-only: except mode, nothing to include.
 */
data class FolderRules(
    val mode: FolderMode = FolderMode.Except,
    val include: List<String> = emptyList(),
    val ignore: List<String> = emptyList(),
) {
    companion object {
        /** Keeps rules across a configuration change or process death; a mode this build does not know restores as none. */
        val Saver = listSaver<FolderRules?, String>(
            save = { rules -> rules?.let { listOf(it.mode.name, joinedPatterns(it.include), joinedPatterns(it.ignore)) }.orEmpty() },
            restore = { saved ->
                saved.takeIf { it.size == 3 }?.let { (mode, include, ignore) ->
                    modeNamed(mode)?.let { FolderRules(it, patternsIn(include), patternsIn(ignore)) }
                }
            },
        )
    }
}

/** [FolderInfo]'s rules. */
val FolderInfo.rules: FolderRules get() = FolderRules(mode, include, ignore)

/**
 * The rules as the fields show them: the chosen [mode] and both areas'
 * text, one pattern per line. Switching the mode keeps both texts.
 */
data class RulesDraft(
    val mode: FolderMode = FolderMode.Except,
    val include: String = "",
    val ignore: String = "",
) {
    /** The rules this draft saves, compared with the saved ones the way the core keeps them. */
    val rules: FolderRules get() = FolderRules(mode, patternsIn(include), patternsIn(ignore))

    /** Whether the core can take it: "Sync only" needs an include line naming something. */
    val complete: Boolean get() = mode != FolderMode.Only || namesSomething(include)

    companion object {
        /** The draft that shows [rules] unedited. */
        fun of(rules: FolderRules) = RulesDraft(rules.mode, joinedPatterns(rules.include), joinedPatterns(rules.ignore))
    }
}

/**
 * The user's edits over saved rules, a part each, `null` until that control
 * is touched: a `null` part shows the saved value, which then follows every
 * change from another device.
 */
data class RulesEdits(
    val mode: FolderMode? = null,
    val include: String? = null,
    val ignore: String? = null,
) {
    /** What the fields show: each edited part over the [saved] one. */
    fun over(saved: FolderRules) = RulesDraft(
        mode ?: saved.mode,
        include ?: joinedPatterns(saved.include),
        ignore ?: joinedPatterns(saved.ignore),
    )

    /** These edits, with each part the fields changed from [shown] to [next] now edited. */
    fun editing(shown: RulesDraft, next: RulesDraft) = RulesEdits(
        mode = if (next.mode != shown.mode) next.mode else mode,
        include = if (next.include != shown.include) next.include else include,
        ignore = if (next.ignore != shown.ignore) next.ignore else ignore,
    )

    /**
     * Each part that moved from [old] to [new] drops onto [new] when its
     * edit has none of its own (it still holds [old]). A part that did not
     * move keeps its text as typed, blank lines included.
     */
    fun following(old: FolderRules, new: FolderRules) = RulesEdits(
        mode = mode.takeUnless { new.mode != old.mode && it == old.mode },
        include = include.takeUnless { follows(it, old.include, new.include) },
        ignore = ignore.takeUnless { follows(it, old.ignore, new.ignore) },
    )

    /**
     * The edits typed while the stored rules were unknown, once they load as
     * [saved]: each typed list joins the saved one, so the area shows what
     * an add would have joined, and a typed mode stays.
     */
    fun joiningTyped(saved: FolderRules) = RulesEdits(
        mode = mode,
        include = typedOnto(include, saved.include),
        ignore = typedOnto(ignore, saved.ignore),
    )

    companion object {
        /** Keeps the edits across a configuration change or process death. */
        val Saver = listSaver<RulesEdits, String?>(
            save = { listOf(it.mode?.name, it.include, it.ignore) },
            restore = { saved ->
                saved.takeIf { it.size == 3 }?.let { (mode, include, ignore) ->
                    RulesEdits(mode?.let(::modeNamed), include, ignore)
                }
            },
        )

        private fun follows(text: String?, before: List<String>, after: List<String>) =
            text != null && before != after && patternsIn(text) == before

        /** A typed list over [saved], or no edit when nothing was typed. */
        private fun typedOnto(typed: String?, saved: List<String>): String? = when {
            typed == null || patternsIn(typed).isEmpty() -> null
            saved.isEmpty() -> typed
            else -> joinedPatterns(saved) + "\n" + typed
        }
    }
}

/** The mode a saved state named, or `null` for a name this build does not know. */
private fun modeNamed(name: String): FolderMode? = FolderMode.entries.firstOrNull { it.name == name }
