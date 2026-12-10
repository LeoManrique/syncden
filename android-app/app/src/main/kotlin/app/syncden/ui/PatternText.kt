package app.syncden.ui

// An ignore list's text form: one pattern per line.

/** The area's text for a saved list. */
fun joinedPatterns(patterns: List<String>): String = patterns.joinToString("\n")

/**
 * Every line of the area, blank ones included: what a save sends, so the
 * core's "line N" names the line on screen. Any line break counts, `\r\n`
 * included.
 */
fun patternLines(text: String): List<String> = text.lines()

/**
 * The lines that carry a pattern, as the core keeps them once it drops the
 * blank ones: what the area is compared and counted by.
 */
fun patternsIn(text: String): List<String> = patternLines(text).filter { it.isNotBlank() }

/**
 * Whether an include area names something to sync: some line that is not a
 * `!` exception. "Sync only" with nothing to bring in would sync nothing, so
 * the core refuses it and the editor holds its Save until this holds.
 */
fun namesSomething(text: String): Boolean = patternsIn(text).any { !it.trim().startsWith("!") }
