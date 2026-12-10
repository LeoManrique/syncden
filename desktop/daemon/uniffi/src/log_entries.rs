//! A formatted log line cut into the entries the unified log keeps whole.
//!
//! The unified log truncates an entry past 1024 bytes, its own metadata
//! included, so a long line goes out as several entries, each cut on a
//! character boundary.

/// The most bytes one entry carries: the unified log's 1024 less room for its
/// metadata.
pub(crate) const ENTRY_MAX_BYTES: usize = 960;

/// `line` in order as entries of at most `max` bytes each, nothing for an
/// empty line. A character longer than `max` is an entry of its own.
pub(crate) fn entries(line: &str, max: usize) -> impl Iterator<Item = &str> {
    let mut rest = line;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut cut = rest.floor_char_boundary(max);
        if cut == 0 {
            cut = rest.ceil_char_boundary(1);
        }
        let (entry, tail) = rest.split_at(cut);
        rest = tail;
        Some(entry)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(line: &str, max: usize) -> Vec<&str> {
        entries(line, max).collect()
    }

    #[test]
    fn a_short_line_is_one_entry() {
        assert_eq!(cut("folder synced", ENTRY_MAX_BYTES), ["folder synced"]);
    }

    #[test]
    fn an_empty_line_is_no_entry() {
        assert!(cut("", ENTRY_MAX_BYTES).is_empty());
    }

    #[test]
    fn a_long_line_is_cut_into_entries_under_the_limit() {
        let line = "x".repeat(2 * ENTRY_MAX_BYTES + 100);
        let entries = cut(&line, ENTRY_MAX_BYTES);
        let lengths: Vec<usize> = entries.iter().map(|e| e.len()).collect();
        assert_eq!(lengths, [ENTRY_MAX_BYTES, ENTRY_MAX_BYTES, 100]);
        assert_eq!(entries.concat(), line, "nothing is lost or reordered");
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        // "é" is two bytes, so a limit of three fits one per entry.
        assert_eq!(cut("ééé", 3), ["é", "é", "é"]);
    }

    #[test]
    fn a_character_longer_than_the_limit_is_an_entry_of_its_own() {
        assert_eq!(cut("éa", 1), ["é", "a"]);
    }
}
