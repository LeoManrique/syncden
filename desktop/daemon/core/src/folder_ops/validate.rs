//! What `POST /api/folders` and `PUT /api/config/ignore` accept, decided
//! before anything is persisted; the daemon is the enforcement boundary. A
//! rejection carries the contract status and a one-sentence message, and
//! changes nothing.

use std::path::{Path, PathBuf};

use syncden_ipc_contract::client_copy;
use syncden_ipc_contract::folders::{FolderMode, folder_id};

use crate::config::folders::{FolderEntry, Folders};
use crate::scan::ignore::FolderRules;

/// Why a folder request was refused: `400` (malformed) or `409` (it collides
/// with a configured folder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    BadRequest(String),
    Conflict(String),
}

/// A validated `POST /api/folders` request: the trimmed id, the trimmed
/// absolute path exactly as the user typed it (the config keeps the user's
/// spelling, as the seeded config does) and the canonical form the overlap
/// comparison uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidFolder {
    pub id: String,
    pub path: String,
    canonical: PathBuf,
}

impl ValidFolder {
    /// The runtime root for the engine and the watcher.
    #[must_use]
    pub fn root(&self) -> PathBuf {
        PathBuf::from(&self.path)
    }
}

/// Validate a folder id, configured or not, and answer it trimmed. The id is
/// a relay URL segment and a database key: non-empty, letters/digits/`.`/`-`/`_`
/// only, and not dots alone.
pub fn validate_folder_id(id: &str) -> Result<&str, Rejection> {
    let id = id.trim();
    if id.is_empty() {
        return Err(Rejection::BadRequest("folder id is required".to_owned()));
    }
    if !id.chars().all(folder_id::is_id_char) {
        return Err(Rejection::BadRequest(
            "folder id may contain only letters, digits, '.', '-' and '_'".to_owned(),
        ));
    }
    if id.chars().all(|c| c == '.') {
        // `.`/`..` would collapse the relay URL path the id is interpolated into.
        return Err(Rejection::BadRequest(
            "folder id must contain a letter, digit, '-' or '_'".to_owned(),
        ));
    }
    Ok(id)
}

/// Validate a new folder against the configured set: the id passes
/// [`validate_folder_id`] and is not configured yet; the path is absolute, an
/// existing directory, and does not equal, contain or sit inside another root.
pub fn validate_new_folder(cfg: &Folders, id: &str, path: &str) -> Result<ValidFolder, Rejection> {
    let id = validate_folder_id(id)?;
    if cfg.folder(id).is_some() {
        return Err(Rejection::Conflict("folder already exists".to_owned()));
    }

    let path = path.trim();
    if path.is_empty() {
        return Err(Rejection::BadRequest("folder path is required".to_owned()));
    }
    let given = Path::new(path);
    if !given.is_absolute() {
        return Err(Rejection::BadRequest(
            "folder path must be absolute".to_owned(),
        ));
    }
    let meta = std::fs::metadata(given)
        .map_err(|_| Rejection::BadRequest("folder path does not exist".to_owned()))?;
    if !meta.is_dir() {
        return Err(Rejection::BadRequest(
            "folder path is not a directory".to_owned(),
        ));
    }
    let canonical = std::fs::canonicalize(given)
        .map_err(|_| Rejection::BadRequest("folder path could not be resolved".to_owned()))?;
    let valid = ValidFolder {
        id: id.to_owned(),
        path: path.to_owned(),
        canonical,
    };
    check_overlap(cfg.sync_folders().iter(), &valid)?;
    Ok(valid)
}

/// Validate a configured folder's root as its host resolved it for a run
/// ([`crate::RunArgs::folder_roots`]): absolute, and neither another folder's
/// root nor inside one. A missing root is not refused here.
pub fn validate_relocation(cfg: &Folders, id: &str, path: &str) -> Result<(), Rejection> {
    if !Path::new(path).is_absolute() {
        return Err(Rejection::BadRequest(
            "folder path must be absolute".to_owned(),
        ));
    }
    let canonical = canonical_or_given(path);
    for (other_id, entry) in cfg.sync_folders().iter().filter(|(other, _)| *other != id) {
        let other = canonical_or_given(&entry.path);
        if canonical == other {
            return Err(Rejection::Conflict(format!(
                "folder path is already configured as '{other_id}'"
            )));
        }
        if canonical.starts_with(&other) {
            return Err(Rejection::Conflict(format!(
                "folder path is inside the folder '{other_id}'"
            )));
        }
    }
    Ok(())
}

/// The second look under the config write lock: the folder set may have
/// changed between the snapshot [`validate_new_folder`] saw and the persist.
/// The id is compared against every configured folder; the root only against
/// the entries that appeared or moved since the snapshot, so the lock never
/// waits on the filesystem for roots already cleared outside it.
pub fn recheck_under_lock(
    snapshot: &Folders,
    cfg: &Folders,
    valid: &ValidFolder,
) -> Result<(), Rejection> {
    if cfg.folder(&valid.id).is_some() {
        return Err(Rejection::Conflict("folder already exists".to_owned()));
    }
    let changed = cfg
        .sync_folders()
        .iter()
        .filter(|(id, entry)| snapshot.folder(id).is_none_or(|old| old.path != entry.path));
    check_overlap(changed, valid)
}

/// Refuse a root that equals, sits inside or contains any of `entries`.
fn check_overlap<'a>(
    entries: impl Iterator<Item = (&'a String, &'a FolderEntry)>,
    valid: &ValidFolder,
) -> Result<(), Rejection> {
    for (other_id, entry) in entries {
        let other = canonical_or_given(&entry.path);
        if valid.canonical == other {
            return Err(Rejection::Conflict(format!(
                "folder path is already configured as '{other_id}'"
            )));
        }
        if valid.canonical.starts_with(&other) {
            return Err(Rejection::Conflict(format!(
                "folder path is inside the folder '{other_id}'"
            )));
        }
        if other.starts_with(&valid.canonical) {
            return Err(Rejection::Conflict(format!(
                "folder path contains the folder '{other_id}'"
            )));
        }
    }
    Ok(())
}

/// The most patterns one ignore list may hold: the global list, or one
/// folder's include and skip lists together. With [`MAX_PATTERN_BYTES`] it
/// keeps a settings document under the relay's 1 MiB request body limit.
pub const MAX_PATTERNS: usize = 500;

/// The longest ignore pattern, in bytes once trimmed.
pub const MAX_PATTERN_BYTES: usize = 1024;

/// One ignore pattern as the store records it, trimmed by
/// [`crate::scan::ignore::trim_pattern`]. Refuses an empty pattern, one over
/// [`MAX_PATTERN_BYTES`], a control character, a `#` line and a bare `!`.
pub fn validate_pattern(raw: &str) -> Result<String, Rejection> {
    let pattern = crate::scan::ignore::trim_pattern(raw);
    if pattern.is_empty() {
        return Err(Rejection::BadRequest("ignore pattern is empty".to_owned()));
    }
    if pattern.len() > MAX_PATTERN_BYTES {
        return Err(Rejection::BadRequest(format!(
            "ignore pattern is longer than {MAX_PATTERN_BYTES} bytes"
        )));
    }
    if pattern.chars().any(char::is_control) {
        return Err(Rejection::BadRequest(
            "ignore pattern contains a control character".to_owned(),
        ));
    }
    if pattern.starts_with('#') {
        return Err(Rejection::BadRequest(format!(
            "ignore pattern \"{pattern}\" starts with '#', which marks a comment"
        )));
    }
    if !crate::scan::ignore::compiles(pattern) {
        return Err(Rejection::BadRequest(format!(
            "ignore pattern \"{pattern}\" names nothing to match"
        )));
    }
    Ok(pattern.to_owned())
}

/// A pattern list, one pattern per line: blank lines are dropped and every
/// other line, repeats included, keeps its place. One refused line, named by
/// number, or more than [`MAX_PATTERNS`] patterns refuses the whole list.
pub fn validate_lines(raw: &[String]) -> Result<Vec<String>, Rejection> {
    let patterns = validate_list(raw, "line")?;
    check_list_size(patterns.len())?;
    Ok(patterns)
}

/// The lines of one list through [`validate_pattern`], blank lines dropped;
/// a refusal names the line as `{label} {number}`.
fn validate_list(raw: &[String], label: &str) -> Result<Vec<String>, Rejection> {
    let mut patterns: Vec<String> = Vec::with_capacity(raw.len());
    for (index, line) in raw.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let pattern = validate_pattern(line).map_err(|r| match r {
            Rejection::BadRequest(m) => {
                Rejection::BadRequest(format!("{label} {}: {m}", index + 1))
            }
            conflict @ Rejection::Conflict(_) => conflict,
        })?;
        patterns.push(pattern);
    }
    Ok(patterns)
}

/// A folder's rules: both lists line by line and within [`MAX_PATTERNS`]
/// together, and in `only` mode an include list that names something
/// ([`FolderRules::includes_something`]). The include list is kept in `except` mode.
pub fn validate_rules(
    mode: FolderMode,
    include: &[String],
    ignore: &[String],
) -> Result<FolderRules, Rejection> {
    let rules = FolderRules {
        mode,
        include: validate_list(include, "include line")?,
        ignore: validate_list(ignore, "line")?,
    };
    check_list_size(rules.include.len() + rules.ignore.len())?;
    if rules.mode == FolderMode::Only && !rules.includes_something() {
        return Err(Rejection::BadRequest(
            client_copy::folders::INCLUDE_EMPTY.to_owned(),
        ));
    }
    Ok(rules)
}

/// The global list's lines: it takes no `only` mode and no include line,
/// since an allow-list is always about one folder's content.
pub fn validate_global(
    mode: Option<FolderMode>,
    include: &[String],
    ignore: &[String],
) -> Result<Vec<String>, Rejection> {
    if mode == Some(FolderMode::Only) || include.iter().any(|line| !line.trim().is_empty()) {
        return Err(Rejection::BadRequest(
            "the list for all folders has no Only include list".to_owned(),
        ));
    }
    validate_lines(ignore)
}

/// Refuse joining `added` to a folder that holds `held` when its two lists
/// would then hold more than [`MAX_PATTERNS`] together. A line the list
/// already holds, or one added twice, takes one place, as the store's add
/// keeps it.
pub fn validate_added(held: &FolderRules, added: &FolderRules) -> Result<(), Rejection> {
    check_list_size(
        union_len(&held.include, &added.include) + union_len(&held.ignore, &added.ignore),
    )
}

/// How many lines `held` holds once `added` joins it.
fn union_len(held: &[String], added: &[String]) -> usize {
    let mut after: Vec<&String> = held.iter().collect();
    for pattern in added {
        if !after.contains(&pattern) {
            after.push(pattern);
        }
    }
    after.len()
}

fn check_list_size(patterns: usize) -> Result<(), Rejection> {
    if patterns > MAX_PATTERNS {
        return Err(Rejection::BadRequest(format!(
            "an ignore list holds at most {MAX_PATTERNS} patterns, and this one would hold {patterns}"
        )));
    }
    Ok(())
}

/// A configured root in canonical form for overlap comparison; a root that
/// cannot be resolved right now (unmounted, deleted) compares as spelled.
fn canonical_or_given(path: &str) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "syncden-validate-{tag}-{}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn configured(id: &str, path: &Path) -> Folders {
        let mut cfg = Folders::default();
        cfg.add_folder(id, &path.to_string_lossy(), "");
        cfg
    }

    /// The 400 message, or a description of what came instead (so the
    /// assertion on the message fails with the actual outcome in its text).
    fn bad(result: Result<ValidFolder, Rejection>) -> String {
        match result {
            Err(Rejection::BadRequest(m)) => m,
            other => format!("expected a 400, got {other:?}"),
        }
    }

    /// The 409 message, or a description of what came instead.
    fn conflict(result: Result<ValidFolder, Rejection>) -> String {
        match result {
            Err(Rejection::Conflict(m)) => m,
            other => format!("expected a 409, got {other:?}"),
        }
    }

    #[test]
    fn a_fresh_id_and_directory_pass_trimmed() {
        let root = tempdir("ok");
        let cfg = Folders::default();
        let spelled = format!("  {}  ", root.display());
        let valid = validate_new_folder(&cfg, "  notes.v2_x-1 ", &spelled).unwrap();
        assert_eq!(valid.id, "notes.v2_x-1");
        assert_eq!(valid.path, root.to_string_lossy());
        assert_eq!(valid.root(), root);
    }

    #[test]
    fn id_rules() {
        let root = tempdir("id");
        let cfg = Folders::default();
        let dir = root.to_string_lossy();
        assert_eq!(
            bad(validate_new_folder(&cfg, "", &dir)),
            "folder id is required"
        );
        assert_eq!(
            bad(validate_new_folder(&cfg, "   ", &dir)),
            "folder id is required"
        );
        for id in [
            "with space",
            "with/slash",
            "with?query",
            "tab\tid",
            "ünïcode",
        ] {
            let message = bad(validate_new_folder(&cfg, id, &dir));
            assert!(message.contains("only letters"), "{id}: {message}");
            // The sentence spells the contract's extra characters by hand;
            // the add form shows it verbatim, so it must not drift from them.
            for extra in folder_id::EXTRA_CHARS.chars() {
                assert!(
                    message.contains(&format!("'{extra}'")),
                    "{message} lacks '{extra}'"
                );
            }
        }
        for id in [".", "..", "..."] {
            assert!(
                bad(validate_new_folder(&cfg, id, &dir)).contains("must contain"),
                "{id}"
            );
        }
        assert!(validate_new_folder(&cfg, "..a", &dir).is_ok());
    }

    #[test]
    fn a_folder_id_is_answered_trimmed() {
        assert_eq!(validate_folder_id("  nds "), Ok("nds"));
    }

    #[test]
    fn a_folder_id_that_would_walk_the_relay_path_is_refused() {
        assert!(matches!(
            validate_folder_id("a/../../x"),
            Err(Rejection::BadRequest(message)) if message.contains("only letters")
        ));
    }

    #[test]
    fn duplicate_id_is_a_conflict_even_with_a_new_path() {
        let old = tempdir("old");
        let new = tempdir("new");
        let cfg = configured("vault", &old);
        assert_eq!(
            conflict(validate_new_folder(&cfg, "vault", &new.to_string_lossy())),
            "folder already exists"
        );
    }

    #[test]
    fn path_rules() {
        let cfg = Folders::default();
        assert_eq!(
            bad(validate_new_folder(&cfg, "a", "")),
            "folder path is required"
        );
        assert_eq!(
            bad(validate_new_folder(&cfg, "a", "relative/dir")),
            "folder path must be absolute"
        );
        assert_eq!(
            bad(validate_new_folder(&cfg, "a", "~/vault")),
            "folder path must be absolute"
        );
        let missing = tempdir("missing").join("nope");
        assert_eq!(
            bad(validate_new_folder(&cfg, "a", &missing.to_string_lossy())),
            "folder path does not exist"
        );
        let file = tempdir("file").join("f.txt");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            bad(validate_new_folder(&cfg, "a", &file.to_string_lossy())),
            "folder path is not a directory"
        );
    }

    #[test]
    fn overlapping_roots_conflict_in_both_directions_and_on_equality() {
        let root = tempdir("root");
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let cfg = configured("vault", &root);
        let same = format!("{}/", root.display());
        assert!(
            conflict(validate_new_folder(&cfg, "b", &same))
                .contains("already configured as 'vault'")
        );
        assert!(
            conflict(validate_new_folder(&cfg, "b", &nested.to_string_lossy()))
                .contains("inside the folder 'vault'")
        );
        let parent = root.parent().unwrap().to_string_lossy().into_owned();
        assert!(
            conflict(validate_new_folder(&cfg, "b", &parent))
                .contains("contains the folder 'vault'")
        );
    }

    #[test]
    fn the_lock_recheck_catches_what_appeared_since_the_snapshot() {
        let root = tempdir("late");
        let snapshot = Folders::default();
        let valid = validate_new_folder(&snapshot, "a", &root.to_string_lossy()).unwrap();
        assert_eq!(recheck_under_lock(&snapshot, &snapshot, &valid), Ok(()));
        let raced_root = configured("b", &root);
        assert!(matches!(
            recheck_under_lock(&snapshot, &raced_root, &valid),
            Err(Rejection::Conflict(m)) if m.contains("already configured as 'b'")
        ));
        let raced_id = configured("a", &tempdir("elsewhere"));
        assert_eq!(
            recheck_under_lock(&snapshot, &raced_id, &valid),
            Err(Rejection::Conflict("folder already exists".to_owned()))
        );
    }

    #[test]
    fn a_pattern_is_recorded_trimmed() {
        assert_eq!(validate_pattern("  *.nds\t"), Ok("*.nds".to_owned()));
    }

    #[test]
    fn a_blank_pattern_is_refused() {
        assert_eq!(
            validate_pattern("   "),
            Err(Rejection::BadRequest("ignore pattern is empty".to_owned()))
        );
    }

    #[test]
    fn a_comment_line_is_refused() {
        assert!(matches!(
            validate_pattern(" # roms"),
            Err(Rejection::BadRequest(m)) if m.contains("'#'")
        ));
    }

    #[test]
    fn a_bare_negation_is_refused() {
        assert!(matches!(
            validate_pattern("!"),
            Err(Rejection::BadRequest(m)) if m.contains("names nothing")
        ));
    }

    #[test]
    fn a_negation_is_recorded() {
        assert_eq!(validate_pattern(" !*.sav "), Ok("!*.sav".to_owned()));
    }

    #[test]
    fn an_escaped_comment_or_negation_is_a_name() {
        assert_eq!(validate_pattern("\\#notes"), Ok("\\#notes".to_owned()));
        assert_eq!(validate_pattern("\\!"), Ok("\\!".to_owned()));
    }

    #[test]
    fn an_escaped_trailing_space_is_kept() {
        assert_eq!(validate_pattern(" foo\\  "), Ok("foo\\ ".to_owned()));
    }

    #[test]
    fn a_space_after_an_escaped_backslash_is_trimmed() {
        assert_eq!(validate_pattern("foo\\\\ "), Ok("foo\\\\".to_owned()));
    }

    #[test]
    fn a_lone_slash_is_refused() {
        assert_rejected_as_naming_nothing("/");
    }

    #[test]
    fn a_negated_lone_slash_is_refused() {
        assert_rejected_as_naming_nothing("!/");
    }

    #[test]
    fn a_dangling_backslash_is_refused() {
        assert_rejected_as_naming_nothing("foo\\");
    }

    fn assert_rejected_as_naming_nothing(line: &str) {
        assert!(
            matches!(validate_pattern(line), Err(Rejection::BadRequest(m)) if m.contains("names nothing")),
            "{line:?} must be refused"
        );
    }

    #[test]
    fn a_list_keeps_its_order_and_its_repeats() {
        let raw = ["*.log", " !keep.log", "*.log"].map(str::to_owned);
        assert_eq!(
            validate_lines(&raw),
            Ok(["*.log", "!keep.log", "*.log"].map(str::to_owned).to_vec())
        );
    }

    #[test]
    fn a_list_drops_its_blank_lines() {
        let raw = ["", "*", "   ", "!*.sav", "\t"].map(str::to_owned);
        assert_eq!(
            validate_lines(&raw),
            Ok(["*", "!*.sav"].map(str::to_owned).to_vec())
        );
    }

    #[test]
    fn one_refused_line_refuses_the_list_with_its_number() {
        let raw = ["*.nds", "", "#roms"].map(str::to_owned);
        assert!(matches!(
            validate_lines(&raw),
            Err(Rejection::BadRequest(m)) if m.starts_with("line 3: ")
        ));
    }

    #[test]
    fn a_pattern_of_the_longest_length_is_recorded() {
        let longest = "a".repeat(MAX_PATTERN_BYTES);
        assert_eq!(validate_pattern(&longest), Ok(longest));
    }

    #[test]
    fn a_pattern_past_the_longest_length_is_refused() {
        let long = "a".repeat(MAX_PATTERN_BYTES + 1);
        assert!(matches!(
            validate_pattern(&long),
            Err(Rejection::BadRequest(m)) if m.contains("longer than 1024 bytes")
        ));
    }

    #[test]
    fn the_length_is_counted_in_bytes() {
        let long = "é".repeat(MAX_PATTERN_BYTES / 2 + 1);
        assert!(validate_pattern(&long).is_err());
    }

    #[test]
    fn a_pattern_with_a_line_break_is_refused() {
        assert!(matches!(
            validate_pattern("*.log\n*.tmp"),
            Err(Rejection::BadRequest(m)) if m.contains("control character")
        ));
    }

    #[test]
    fn a_list_of_the_most_patterns_is_recorded() {
        let raw: Vec<String> = (0..MAX_PATTERNS).map(|i| format!("f{i}")).collect();
        assert_eq!(validate_lines(&raw).map(|l| l.len()), Ok(MAX_PATTERNS));
    }

    #[test]
    fn a_list_past_the_most_patterns_is_refused() {
        let raw: Vec<String> = (0..=MAX_PATTERNS).map(|i| format!("f{i}")).collect();
        assert!(matches!(
            validate_lines(&raw),
            Err(Rejection::BadRequest(m)) if m.contains("at most 500 patterns")
        ));
    }

    #[test]
    fn blank_lines_do_not_count_toward_the_most_patterns() {
        let mut raw: Vec<String> = (0..MAX_PATTERNS).map(|i| format!("f{i}")).collect();
        raw.extend(std::iter::repeat_n(String::new(), 10));
        assert!(validate_lines(&raw).is_ok());
    }

    #[test]
    fn an_add_that_would_pass_the_most_patterns_is_refused() {
        let held = FolderRules::skipping((0..MAX_PATTERNS).map(|i| format!("f{i}")).collect());
        assert!(validate_added(&held, &FolderRules::skipping(vec!["new".to_owned()])).is_err());
        let include = FolderRules {
            mode: FolderMode::Only,
            include: vec!["*.sav".to_owned()],
            ignore: Vec::new(),
        };
        assert!(
            validate_added(&held, &include).is_err(),
            "an include line takes a place too"
        );
    }

    #[test]
    fn an_add_of_held_patterns_takes_no_new_place() {
        let held = FolderRules::skipping((0..MAX_PATTERNS).map(|i| format!("f{i}")).collect());
        let added = FolderRules::skipping(vec!["f0".to_owned(), "f1".to_owned(), "f1".to_owned()]);
        assert_eq!(validate_added(&held, &added), Ok(()));
    }

    fn own(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    #[test]
    fn only_mode_with_no_includes_is_refused() {
        for include in [&[][..], &["  "], &["!old.sav"]] {
            assert_eq!(
                validate_rules(FolderMode::Only, &own(include), &own(&["*.tmp"])),
                Err(Rejection::BadRequest(
                    client_copy::folders::INCLUDE_EMPTY.to_owned()
                )),
                "{include:?}"
            );
        }
        assert!(validate_rules(FolderMode::Only, &own(&["*.sav", "!old.sav"]), &[]).is_ok());
    }

    #[test]
    fn an_except_folder_keeps_its_include_list_for_a_switch_back() {
        let rules =
            validate_rules(FolderMode::Except, &own(&[" *.sav "]), &own(&["*.nds"])).unwrap();
        assert_eq!(rules.include, ["*.sav"]);
        assert_eq!(rules.ignore, ["*.nds"]);
    }

    #[test]
    fn a_refused_include_line_is_named_as_one() {
        assert!(matches!(
            validate_rules(FolderMode::Only, &own(&["*.sav", "#x"]), &[]),
            Err(Rejection::BadRequest(m)) if m.starts_with("include line 2:")
        ));
    }

    #[test]
    fn a_folders_two_lists_share_the_most_patterns() {
        let half: Vec<String> = (0..MAX_PATTERNS / 2).map(|i| format!("f{i}")).collect();
        let mut more = half.clone();
        more.push("one more".to_owned());
        assert!(validate_rules(FolderMode::Only, &half, &half).is_ok());
        assert!(validate_rules(FolderMode::Only, &half, &more).is_err());
    }

    #[test]
    fn the_global_list_takes_no_sync_only_mode() {
        assert!(validate_global(Some(FolderMode::Only), &[], &own(&["*.tmp"])).is_err());
        assert!(validate_global(None, &own(&["*.sav"]), &[]).is_err());
        assert_eq!(
            validate_global(Some(FolderMode::Except), &own(&[""]), &own(&["*.tmp"])),
            Ok(own(&["*.tmp"]))
        );
        assert_eq!(
            validate_global(None, &[], &own(&["*.tmp"])),
            Ok(own(&["*.tmp"]))
        );
    }

    #[test]
    fn a_sibling_directory_does_not_overlap() {
        let a = tempdir("sib-a");
        let b = tempdir("sib-b");
        let cfg = configured("a", &a);
        assert!(validate_new_folder(&cfg, "b", &b.to_string_lossy()).is_ok());
    }
}
