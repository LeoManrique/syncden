//! The disk walk, with no DB access: recurse a folder through [`std::fs`],
//! skip symlinks, apply the [`Ignorer`], hash regular files and emit a
//! [`ScanRow`] per entry. A file the ledger vouches for
//! ([`RecordedFile::vouches_for`]) is not read again.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{MAIN_SEPARATOR, Path};

use super::file_id::{FileId, Stat, Volume, lstat};
use super::hash::hash_file;
use super::ignore::{Ignorer, Inherited, Verdict};
use super::marker::{self, FOLDER_MARKER};
use crate::db::time::system_time_to_nanos;

/// One scanned entry ready for the DB upsert. Paths are forward-slash
/// separated and times are unix-nanos (0 when unavailable). A directory has an
/// empty `file_hash` and size 0. `file_id` is `None` where the filesystem
/// records none ([`super::file_id`]); `reused` means the hash came from the ledger.
#[derive(Debug, Clone)]
pub struct ScanRow {
    pub relative_path: String,
    pub file_hash: String,
    pub file_size: i64,
    pub mtime_nanos: i64,
    pub ctime_nanos: i64,
    pub is_directory: bool,
    pub file_id: Option<FileId>,
    pub reused: bool,
}

/// What the ledger recorded of one file when a walk last read it: the hash,
/// and the stat taken before that read, at `hashed_at` (unix-nanos).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedFile {
    pub file_hash: String,
    pub file_size: i64,
    pub mtime_nanos: i64,
    pub ctime_nanos: i64,
    pub hashed_at: i64,
    pub file_id: Option<FileId>,
}

/// The files of one folder the ledger can vouch for, by relative path.
pub type RecordedFiles = HashMap<String, RecordedFile>;

/// How far a recorded file time must be older than the reading that recorded
/// it before the reading is trusted: past the coarsest tick of a
/// filesystem clock that reports sub-second times (Linux's coarse clock,
/// exFAT's 10 ms).
const FINE_CLOCK_MARGIN_NANOS: i64 = 100_000_000;

/// The same margin for a modification time that is a whole second, which is
/// what a filesystem with whole-second or two-second times records (HFS+,
/// FAT, many network shares).
const COARSE_CLOCK_MARGIN_NANOS: i64 = 2_000_000_000;

impl RecordedFile {
    /// Whether this record proves the file holds `file_hash` without reading
    /// it: the size, the modification time, the change time and the file ID
    /// are the ones recorded, and each recorded time is clearly older than
    /// the reading (git's racy-file rule).
    #[must_use]
    pub fn vouches_for(&self, size: i64, mtime: i64, ctime: i64, file_id: Option<&FileId>) -> bool {
        !self.file_hash.is_empty()
            && self.mtime_nanos != 0
            && self.file_size == size
            && self.mtime_nanos == mtime
            && self.ctime_nanos == ctime
            && self
                .file_id
                .as_ref()
                .is_none_or(|recorded| Some(recorded) == file_id)
            && clearly_before(self.mtime_nanos, self.hashed_at)
            && (self.ctime_nanos == 0 || clearly_before(self.ctime_nanos, self.hashed_at))
    }
}

/// Whether the file time `stamp` is older than `reading` by more than the
/// coarsest tick of the clock that could have written it: a whole-second
/// time may come from a two-second filesystem.
fn clearly_before(stamp: i64, reading: i64) -> bool {
    let margin = if stamp % 1_000_000_000 == 0 {
        COARSE_CLOCK_MARGIN_NANOS
    } else {
        FINE_CLOCK_MARGIN_NANOS
    };
    stamp < reading.saturating_sub(margin)
}

/// The change time of `meta` as unix-nanos: when the node's content or
/// attributes last changed, set by the system on every write and by no
/// program. `0` where the platform gives none.
#[must_use]
pub fn change_time_nanos(meta: &Metadata) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ctime()
            .saturating_mul(1_000_000_000)
            .saturating_add(meta.ctime_nsec())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

/// The per-walk tally surfaced in [`super::ScanReport`], plus the paths the
/// walk could not see ([`BlindSpots`]).
#[derive(Debug, Default, Clone)]
pub struct WalkStats {
    /// Regular files emitted.
    pub files: u64,
    /// Of [`Self::files`], the ones the walk read to hash.
    pub hashed: u64,
    /// Of [`Self::files`], the ones the ledger vouched for, emitted unread.
    pub reused: u64,
    /// Directories emitted (first-class tracked entities).
    pub dirs: u64,
    /// Entries skipped because of a per-entry error (logged, non-fatal).
    pub errors: u64,
    /// What this walk could not see through: the visibility half of the tally,
    /// consumed by [`super::vanished_paths`].
    pub blind: BlindSpots,
    /// The recase temp names the walk skipped: nodes a stop left there
    /// between the two renames of a recase ([`crate::sync::recase`]).
    pub recase_temps: Vec<String>,
    /// The root's listing left out the folder marker the root holds, so the
    /// walk saw none of the folder ([`note_root_listing`]).
    pub short_root_listing: bool,
}

/// The paths one walk could not see: directories it could not list and
/// entries it could not `lstat`. The deletion diff never treats them as
/// deleted. A hash failure is not a blind spot, since the file was seen.
#[derive(Debug, Default, Clone)]
pub struct BlindSpots {
    /// Relative, slash-form prefixes whose listing failed; `""` is the root. A
    /// set, so a directory whose listing errors on several entries is one gap
    /// and `dirs()` counts distinct directories.
    dirs: HashSet<String>,
    /// Relative, slash-form paths the walk saw listed but could not classify.
    entries: HashSet<String>,
}

impl BlindSpots {
    /// Record a directory the walk could not list: nothing at or under `rel`
    /// was seen by this walk.
    pub fn add_dir(&mut self, rel: String) {
        self.dirs.insert(rel);
    }

    /// Record one listed entry the walk could not classify.
    pub fn add_entry(&mut self, rel: String) {
        self.entries.insert(rel);
    }

    /// How many directories the walk could not list.
    #[must_use]
    pub fn dirs(&self) -> usize {
        self.dirs.len()
    }

    /// How many individual entries the walk could not classify.
    #[must_use]
    pub fn entries(&self) -> usize {
        self.entries.len()
    }

    /// Whether the walk saw nothing of the folder: its root could not be
    /// listed, or its listing could not be trusted.
    #[must_use]
    pub fn covers_root(&self) -> bool {
        self.dirs.contains("")
    }

    /// Whether `rel` (relative, slash form) falls in a gap: it is an
    /// unclassifiable entry, or it is at or under a directory the walk could
    /// not list. The root's empty prefix covers everything.
    #[must_use]
    pub fn covers(&self, rel: &str) -> bool {
        if self.entries.contains(rel) {
            return true;
        }
        // The root's empty prefix covers the whole folder.
        if self.dirs.contains("") {
            return true;
        }
        self.dirs.iter().any(|dir| {
            rel == dir
                || (rel.len() > dir.len()
                    && rel.starts_with(dir.as_str())
                    && rel.as_bytes()[dir.len()] == b'/')
        })
    }
}

/// Recursively walk `folder_path`, returning every non-ignored, non-symlink
/// regular file as a [`ScanRow`], plus a [`WalkStats`] tally.
///
/// Per-entry errors are logged, counted and skipped; any that hid part of the
/// tree are recorded in [`WalkStats::blind`]. A file `recorded` vouches for is
/// emitted with the recorded hash, unread. A root listing that left out the
/// folder marker is retried once, then the whole folder is a blind spot.
#[must_use]
pub fn walk(
    folder_path: &Path,
    ignorer: &Ignorer,
    recorded: &RecordedFiles,
) -> (Vec<ScanRow>, WalkStats) {
    let walked = walk_from(
        folder_path,
        folder_path,
        ignorer,
        Contents::Hashed(recorded),
    );
    if !walked.1.short_root_listing {
        return walked;
    }
    tracing::info!(root = %folder_path.display(), "scan: walking again after a root listing that left out the folder marker");
    walk_from(
        folder_path,
        folder_path,
        ignorer,
        Contents::Hashed(recorded),
    )
}

/// [`walk`] limited to what is under the directory `dir_rel` of the folder at
/// `folder_path` (the directory's own row is not emitted), with paths still
/// relative to the folder root, and without reading a file: every row's
/// `file_hash` is empty.
#[must_use]
pub fn list_under(
    folder_path: &Path,
    dir_rel: &str,
    ignorer: &Ignorer,
) -> (Vec<ScanRow>, WalkStats) {
    let dir = folder_path.join(crate::sync::rel_to_native(dir_rel));
    walk_from(folder_path, &dir, ignorer, Contents::Skipped)
}

/// Whether a walk reads each regular file for its hash: every file but the
/// ones the ledger vouches for, or none.
#[derive(Debug, Clone, Copy)]
enum Contents<'a> {
    Hashed(&'a RecordedFiles),
    Skipped,
}

/// Walk the folder at `root` from its directory `dir`.
fn walk_from(
    root: &Path,
    dir: &Path,
    ignorer: &Ignorer,
    contents: Contents<'_>,
) -> (Vec<ScanRow>, WalkStats) {
    let mut rows = Vec::new();
    let mut stats = WalkStats::default();
    // A walk that starts below the root carries what the directories above
    // its start skip; one that starts in a pruned directory has nothing to
    // emit.
    let Some(inherited) = ignorer.state_of_dir(&relative_slash(root, dir).unwrap_or_default())
    else {
        return (rows, stats);
    };
    let rules = WalkRules {
        ignorer,
        volume: Volume::of(root),
        contents,
    };
    walk_dir(root, dir, inherited, &rules, &mut rows, &mut stats);
    (rows, stats)
}

/// What one walk applies at every entry.
struct WalkRules<'a> {
    ignorer: &'a Ignorer,
    /// The folder's volume, when its filesystem records file IDs.
    volume: Option<Volume>,
    contents: Contents<'a>,
}

/// Recurse one directory, appending rows and updating the tally. `inherited`
/// is what the directory's own verdict hands down to its entries.
fn walk_dir(
    root: &Path,
    dir: &Path,
    inherited: Inherited,
    rules: &WalkRules<'_>,
    rows: &mut Vec<ScanRow>,
    stats: &mut WalkStats,
) {
    let ignorer = rules.ignorer;
    // A directory whose relative path cannot be derived (unreachable in
    // practice) makes the whole folder a blind spot.
    let dir_rel = relative_slash(root, dir).unwrap_or_default();
    // Looked at before the listing as well as after it, so a marker created
    // while the walk ran is not taken for one the listing left out.
    let marked_before = dir_rel.is_empty() && marker::is_present(root);

    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            // A directory under the root that vanished mid-walk is ordinary;
            // its own events settle it.
            if e.kind() == std::io::ErrorKind::NotFound && !dir_rel.is_empty() {
                tracing::debug!(dir = %dir.display(), "scan: directory vanished during the walk");
            } else {
                tracing::warn!(dir = %dir.display(), error = %e, "scan: read_dir failed");
            }
            stats.errors += 1;
            // Nothing at or under this directory was seen; for the root this
            // is the empty prefix, covering the whole folder.
            stats.blind.add_dir(dir_rel);
            return;
        }
    };

    let mut listed_marker = false;
    let short = short_listing::serves(root, &dir_rel);
    for entry in entries.take_while(|_| !short) {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(dir = %dir.display(), error = %e, "scan: dir entry failed");
                stats.errors += 1;
                // An unnamed entry failed: the directory is the narrowest gap.
                stats.blind.add_dir(dir_rel.clone());
                continue;
            }
        };
        if dir_rel.is_empty() && is_marker_name(&entry.file_name()) {
            listed_marker = true;
        }
        let path = entry.path();

        let Some(rel) = relative_slash(root, &path) else {
            // Path not under root (should not happen during a recursive walk).
            stats.errors += 1;
            stats.blind.add_dir(dir_rel.clone());
            continue;
        };

        // Lstat first, so a symlink is skipped before anything reads its target.
        let link = match lstat(rules.volume, &path) {
            Ok(link) => link,
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "scan: lstat failed");
                stats.errors += 1;
                // Listed but of unknown kind: a blind spot, not a deletion.
                stats.blind.add_entry(rel);
                continue;
            }
        };
        let link_meta = &link.meta;
        if link_meta.file_type().is_symlink() {
            continue;
        }

        if link_meta.is_dir() {
            let (verdict, handed_down) = ignorer.judge(inherited, &rel, true);
            match verdict {
                Verdict::Pruned => {
                    note_recase_temp(rel, stats);
                    continue; // Prune the subtree and emit no row for it.
                }
                // Skipped, but a later `!` line may bring back something
                // inside: walk it without a row of its own.
                Verdict::Descended => {
                    walk_dir(root, &path, handed_down, rules, rows, stats);
                    continue;
                }
                Verdict::Included => {}
            }
            // Emit the directory before recursing: callers rely on a parent
            // preceding its children in `rows`.
            let mtime_nanos = link_meta.modified().map_or(0, system_time_to_nanos);
            rows.push(ScanRow {
                relative_path: rel.clone(),
                file_hash: String::new(),
                file_size: 0,
                mtime_nanos,
                ctime_nanos: change_time_nanos(link_meta),
                is_directory: true,
                file_id: link.file_id,
                reused: false,
            });
            stats.dirs += 1;
            walk_dir(root, &path, handed_down, rules, rows, stats);
            continue;
        }

        // Regular file (not a dir, not a symlink).
        if !link_meta.is_file() {
            // Sockets, FIFOs and devices are not syncable; skip silently.
            continue;
        }
        if ignorer.judge(inherited, &rel, false).0.is_ignored() {
            note_recase_temp(rel, stats);
            continue;
        }

        if let Some(row) = file_row(&path, rel, link, rules, stats) {
            rows.push(row);
            stats.files += 1;
        }
    }
    if marked_before {
        note_root_listing(root, listed_marker, stats);
    }
}

/// Whether a listed name is the folder marker's. Compared without case: on a
/// case-insensitive volume a marker recreated by hand as `.Syncden-folder`
/// answers the marker's `stat`, so the listing must count it too.
fn is_marker_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(FOLDER_MARKER))
}

/// Distrust a root listing that left out the folder marker the root holds:
/// the whole folder becomes a blind spot for this walk, so a short listing
/// never reads as deleted files.
fn note_root_listing(root: &Path, listed_marker: bool, stats: &mut WalkStats) {
    if listed_marker || !marker::is_present(root) {
        return;
    }
    tracing::warn!(root = %root.display(), "scan: the root listing left out the folder marker; nothing in the folder is diffed as deleted this walk");
    stats.errors += 1;
    stats.short_root_listing = true;
    stats.blind.add_dir(String::new());
}

/// Test hook: makes a root's listing come back empty, the short listing
/// [`note_root_listing`] guards against. Compiled only in unit tests.
#[cfg(test)]
pub(crate) mod short_listing {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, PoisonError};

    static SHORT: Mutex<Option<HashMap<PathBuf, u32>>> = Mutex::new(None);

    /// The next `times` listings of `root` come back empty.
    pub(crate) fn serve(root: &Path, times: u32) {
        let mut short = SHORT.lock().unwrap_or_else(PoisonError::into_inner);
        short
            .get_or_insert_with(HashMap::new)
            .insert(root.to_path_buf(), times);
    }

    pub(super) fn serves(root: &Path, dir_rel: &str) -> bool {
        if !dir_rel.is_empty() {
            return false;
        }
        let mut short = SHORT.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(left) = short.as_mut().and_then(|short| short.get_mut(root)) else {
            return false;
        };
        if *left == 0 {
            return false;
        }
        *left -= 1;
        true
    }
}

#[cfg(not(test))]
mod short_listing {
    use std::path::Path;

    pub(super) fn serves(_root: &Path, _dir_rel: &str) -> bool {
        false
    }
}

/// The row of the regular file at `path` (`rel` in the folder), `link` its
/// `lstat` and file ID: its content's hash, read unless the ledger vouches for the
/// file, or none when a listing reads nothing. `None` when the read failed,
/// which is counted.
fn file_row(
    path: &Path,
    rel: String,
    link: Stat,
    rules: &WalkRules<'_>,
    stats: &mut WalkStats,
) -> Option<ScanRow> {
    let Stat {
        meta: link_meta,
        file_id,
        ..
    } = link;
    let link_meta = &link_meta;
    let file_size = i64::try_from(link_meta.len()).unwrap_or(i64::MAX);
    let mtime_nanos = link_meta.modified().map_or(0, system_time_to_nanos);
    let ctime_nanos = change_time_nanos(link_meta);
    let (hashed, file_id, reused) = match rules.contents {
        Contents::Skipped => (Ok(String::new()), file_id, false),
        Contents::Hashed(recorded) => {
            if let Some(known) = recorded.get(&rel).filter(|known| {
                known.vouches_for(file_size, mtime_nanos, ctime_nanos, file_id.as_ref())
            }) {
                (Ok(known.file_hash.clone()), file_id, true)
            } else {
                let hashed = hash_file(path);
                (
                    hashed,
                    rules.volume.and_then(|v| v.still_at(path, file_id)),
                    false,
                )
            }
        }
    };
    let file_hash = match hashed {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!(path = %rel, error = %e, "scan: hash failed");
            stats.errors += 1;
            // Not a blind spot: the file was seen, and the diff's re-probe
            // spares its row.
            return None;
        }
    };
    // Counted once the row is made, so a failed read is an error only.
    if reused {
        stats.reused += 1;
    } else if matches!(rules.contents, Contents::Hashed(_)) {
        stats.hashed += 1;
    }
    Some(ScanRow {
        relative_path: rel,
        file_hash,
        file_size,
        mtime_nanos,
        ctime_nanos,
        is_directory: false,
        file_id,
        reused,
    })
}

/// Keep `rel`, an entry the walk skips as ignored, when its name is a recase
/// temp name.
fn note_recase_temp(rel: String, stats: &mut WalkStats) {
    let name = rel.rsplit('/').next().unwrap_or(&rel);
    if crate::sync::recase::stranded_name(name).is_some() {
        stats.recase_temps.push(rel);
    }
}

/// The path of `target` relative to `root`, forward-slash separated. Returns
/// `None` if `target` is not under `root`.
fn relative_slash(root: &Path, target: &Path) -> Option<String> {
    let rel = target.strip_prefix(root).ok()?;
    let s = rel.to_string_lossy();
    if MAIN_SEPARATOR == '/' {
        Some(s.into_owned())
    } else {
        Some(s.replace(MAIN_SEPARATOR, "/"))
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::Write as _;

    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "syncden-scan-test-{}-{name}-{}",
            std::process::id(),
            crate::db::time::now_utc_nanos()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn write(dir: &Path, rel: &str, bytes: &[u8]) {
        let full = dir.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        File::create(&full).unwrap().write_all(bytes).unwrap();
    }

    #[test]
    fn a_marked_root_listed_whole_is_seen() {
        let root = scratch("marked-whole");
        write(&root, "a.txt", b"a");
        marker::create(&root).unwrap();

        let (_, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert!(!stats.blind.covers("a.txt"));
        assert_eq!(stats.errors, 0);
    }

    #[test]
    fn one_short_root_listing_is_walked_again() {
        let root = scratch("short-once");
        write(&root, "a.txt", b"a");
        marker::create(&root).unwrap();
        short_listing::serve(&root, 1);

        let (rows, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert!(rows.iter().any(|row| row.relative_path == "a.txt"));
        assert!(!stats.short_root_listing);
        assert!(!stats.blind.covers_root());
    }

    #[test]
    fn two_short_root_listings_hide_the_whole_folder() {
        let root = scratch("short-twice");
        write(&root, "a.txt", b"a");
        marker::create(&root).unwrap();
        short_listing::serve(&root, 2);

        let (rows, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert!(rows.is_empty());
        assert!(stats.short_root_listing);
        assert!(stats.blind.covers_root());
    }

    /// On a case-insensitive volume the marker's `stat` answers a marker
    /// spelled otherwise, so the listing counts it too; on a case-sensitive
    /// one the root reads as unmarked.
    #[test]
    fn a_marker_spelled_in_another_case_is_listed() {
        let root = scratch("marker-case");
        write(&root, "a.txt", b"a");
        write(&root, &FOLDER_MARKER.to_uppercase(), b"m");

        let (_, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert!(!stats.short_root_listing);
    }

    #[test]
    fn a_marker_name_below_the_root_is_no_marker() {
        let root = scratch("marker-below");
        write(&root, &format!("sub/{FOLDER_MARKER}"), b"m");

        let (_, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert!(!stats.short_root_listing);
        assert!(!stats.blind.covers_root());
    }

    #[test]
    fn a_root_listing_that_left_out_the_marker_hides_the_whole_folder() {
        let root = scratch("marked-short");
        marker::create(&root).unwrap();
        let mut stats = WalkStats::default();

        note_root_listing(&root, false, &mut stats);
        assert!(stats.blind.covers("a.txt"));
        assert!(stats.blind.covers("sub/b.txt"));
        assert_eq!(stats.errors, 1);
    }

    #[test]
    fn an_unmarked_root_listing_is_trusted() {
        let root = scratch("unmarked");
        let mut stats = WalkStats::default();

        note_root_listing(&root, false, &mut stats);
        assert!(!stats.blind.covers("a.txt"));
        assert_eq!(stats.errors, 0);
    }

    #[test]
    fn walks_nested_and_emits_forward_slash_paths() {
        let root = scratch("nested");
        write(&root, "a.txt", b"a");
        write(&root, "sub/b.txt", b"bb");
        let ignorer = Ignorer::new(&[]);

        let (rows, stats) = walk(&root, &ignorer, &RecordedFiles::new());
        // Two files + the one directory `sub/`, counted separately.
        assert_eq!(stats.files, 2);
        assert_eq!(stats.dirs, 1);

        // The directory `sub` is emitted before its child `sub/b.txt`.
        let dir_idx = rows.iter().position(|r| r.relative_path == "sub").unwrap();
        let child_idx = rows
            .iter()
            .position(|r| r.relative_path == "sub/b.txt")
            .unwrap();
        assert!(dir_idx < child_idx, "parent dir must precede its child");

        let mut files: Vec<&str> = rows
            .iter()
            .filter(|r| !r.is_directory)
            .map(|r| r.relative_path.as_str())
            .collect();
        files.sort_unstable();
        assert_eq!(files, vec!["a.txt", "sub/b.txt"]);
        assert!(rows.iter().all(|r| !r.relative_path.contains('\\')));

        // The directory row carries no content.
        let dir = &rows[dir_idx];
        assert!(dir.is_directory);
        assert!(dir.file_hash.is_empty());
        assert_eq!(dir.file_size, 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn directory_ignore_prunes_subtree() {
        let root = scratch("prune");
        write(&root, "keep.txt", b"k");
        write(&root, ".Trashes/c.txt", b"c");
        let ignorer = Ignorer::new(&[".Trashes"]);

        let (rows, _) = walk(&root, &ignorer, &RecordedFiles::new());
        // Only the kept file: the pruned subtree emits neither its file nor a
        // row for `.Trashes` itself.
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative_path, "keep.txt");
        assert!(
            !rows.iter().any(|r| r.relative_path == ".Trashes"),
            "an ignored directory must not be emitted as a tracked dir row"
        );

        let _ = fs::remove_dir_all(&root);
    }

    /// The paths of `rows`, sorted.
    fn paths(rows: &[ScanRow]) -> Vec<&str> {
        let mut paths: Vec<&str> = rows.iter().map(|r| r.relative_path.as_str()).collect();
        paths.sort_unstable();
        paths
    }

    /// The saves-only folder the negation tests walk.
    fn game_folder(tag: &str) -> std::path::PathBuf {
        let root = scratch(tag);
        write(&root, "top.sav", b"s");
        write(&root, "top.nds", b"r");
        write(&root, "Pokemon/black.sav", b"s");
        write(&root, "Pokemon/black.nds", b"r");
        write(&root, "Zelda/saves/deep.sav", b"s");
        write(&root, "build/x.sav", b"s");
        root
    }

    fn lines(patterns: &[&str]) -> Ignorer {
        Ignorer::new(patterns)
    }

    #[test]
    fn walk_descends_an_ignored_directory_for_a_negation_and_emits_no_row_for_it() {
        let root = game_folder("descend");
        let (rows, stats) = walk(&root, &lines(&["*", "!*.sav"]), &RecordedFiles::new());
        assert_eq!(
            paths(&rows),
            vec![
                "Pokemon/black.sav",
                "Zelda/saves/deep.sav",
                "build/x.sav",
                "top.sav"
            ]
        );
        assert_eq!(stats.dirs, 0, "a skipped directory is never a row");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn walk_prunes_an_ignored_directory_without_a_later_negation() {
        let root = game_folder("prune-negation");
        let (rows, _) = walk(&root, &lines(&["!*.sav", "build/"]), &RecordedFiles::new());
        assert!(
            !rows.iter().any(|r| r.relative_path.starts_with("build")),
            "the later build/ line skips the save inside it: {:?}",
            paths(&rows)
        );
        assert!(rows.iter().any(|r| r.relative_path == "Pokemon/black.nds"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn walk_and_is_ignored_path_agree_under_negation() {
        let root = game_folder("agree");
        let all = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new()).0;
        for patterns in [
            &["*", "!*.sav"][..],
            &["*", "!*/", "!*.sav"],
            &["!*.sav", "build/"],
            &["*", "!Zelda/**"],
            &["Pokemon/", "!*.nds"],
        ] {
            let ignorer = lines(patterns);
            let (rows, _) = walk(&root, &ignorer, &RecordedFiles::new());
            let walked: Vec<&str> = paths(&rows);
            for row in &all {
                let kept = !ignorer.is_ignored_path(&row.relative_path, row.is_directory);
                assert_eq!(
                    walked.contains(&row.relative_path.as_str()),
                    kept,
                    "{patterns:?}: {}",
                    row.relative_path
                );
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_listing_below_the_root_inherits_what_the_directories_above_skip() {
        let root = game_folder("listing");
        let (rows, _) = list_under(&root, "Zelda", &lines(&["*", "!*.sav"]));
        assert_eq!(paths(&rows), vec!["Zelda/saves/deep.sav"]);
        let (pruned, _) = list_under(&root, "build", &lines(&["build/"]));
        assert!(pruned.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn file_ignore_drops_file() {
        let root = scratch("dropfile");
        write(&root, "keep.txt", b"k");
        write(&root, ".syncden.x.tmp", b"t");
        let ignorer = Ignorer::new(&[".syncden.*.tmp"]);

        let (rows, _) = walk(&root, &ignorer, &RecordedFiles::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative_path, "keep.txt");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn zero_byte_file_is_emitted_like_any_file() {
        let root = scratch("zero");
        write(&root, "empty.txt", b"");
        let (rows, _) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].file_size, 0);
        assert_eq!(
            rows[0].file_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_root_is_one_blind_spot_covering_the_whole_folder() {
        let root = scratch("goneroot");
        let _ = fs::remove_dir_all(&root);

        let (rows, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert!(rows.is_empty());
        assert_eq!(stats.errors, 1);
        assert_eq!(stats.blind.dirs(), 1);
        assert!(
            stats.blind.covers("anything/at/all"),
            "the root's empty prefix covers every path in the folder"
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unlistable_subtree_is_a_blind_spot_and_the_rest_of_the_walk_stands() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = scratch("blindsub");
        write(&root, "seen.txt", b"s");
        write(&root, "locked/hidden.txt", b"h");
        write(&root, "lockedtoo.txt", b"n");
        fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();

        let (rows, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());

        fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        let seen: Vec<&str> = rows.iter().map(|r| r.relative_path.as_str()).collect();
        assert!(seen.contains(&"seen.txt"), "the readable half still walks");
        assert!(seen.contains(&"lockedtoo.txt"));
        assert_eq!(stats.errors, 1);
        assert_eq!(stats.blind.dirs(), 1);
        assert!(stats.blind.covers("locked"));
        assert!(stats.blind.covers("locked/hidden.txt"));
        assert!(
            !stats.blind.covers("lockedtoo.txt"),
            "the prefix is a PATH prefix, not a string prefix"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_readable_walk_records_no_blind_spot() {
        let root = scratch("noblind");
        write(&root, "a.txt", b"a");
        write(&root, "sub/b.txt", b"b");
        let (_, stats) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert_eq!((stats.blind.dirs(), stats.blind.entries()), (0, 0));
        assert!(!stats.blind.covers("a.txt"));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_is_skipped_before_hash() {
        let root = scratch("symlink");
        write(&root, "real.txt", b"real");
        std::os::unix::fs::symlink(root.join("real.txt"), root.join("link.txt")).unwrap();
        let (rows, _) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].relative_path, "real.txt");
        let _ = fs::remove_dir_all(&root);
    }

    /// A listing under one directory: its subtree only, paths relative to the
    /// folder root, and no file read.
    #[test]
    fn list_under_lists_one_subtree_without_reading_it() {
        let root = scratch("list-under");
        write(&root, "outside.txt", b"o");
        write(&root, "moved/a.txt", b"a");
        write(&root, "moved/sub/b.txt", b"b");
        let ignorer = Ignorer::new(&[]);

        let (rows, stats) = list_under(&root, "moved", &ignorer);
        let mut paths: Vec<&str> = rows.iter().map(|r| r.relative_path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(paths, ["moved/a.txt", "moved/sub", "moved/sub/b.txt"]);
        assert_eq!((stats.files, stats.dirs), (2, 1));
        assert!(
            rows.iter().all(|r| r.file_hash.is_empty()),
            "no file was hashed"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Where the folder's filesystem keeps stable IDs, every walked node
    /// carries its own.
    #[test]
    fn a_walk_records_each_nodes_file_id() {
        let root = scratch("file-ids");
        write(&root, "a.txt", b"a");
        write(&root, "sub/b.txt", b"b");
        let Some(volume) = Volume::of(&root) else {
            return; // the temp dir's filesystem records no IDs
        };
        let (rows, _) = walk(&root, &Ignorer::new(&[]), &RecordedFiles::new());
        assert_eq!(rows.len(), 3);
        for row in &rows {
            let abs = root.join(&row.relative_path);
            assert_eq!(
                row.file_id,
                volume.file_id_at(&abs),
                "{}",
                row.relative_path
            );
            assert!(
                row.file_id.is_some(),
                "{} recorded an ID",
                row.relative_path
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A reading taken a minute after the modification time it recorded.
    const RECORDED_MTIME: i64 = 1_700_000_000_123_456_789;
    const READ_A_MINUTE_LATER: i64 = RECORDED_MTIME + 60_000_000_000;

    fn record() -> RecordedFile {
        RecordedFile {
            file_hash: "recorded".to_owned(),
            file_size: 10,
            mtime_nanos: RECORDED_MTIME,
            ctime_nanos: RECORDED_MTIME,
            hashed_at: READ_A_MINUTE_LATER,
            file_id: Some(FileId::from_stored(vec![7], None)),
        }
    }

    fn vouches(recorded: &RecordedFile) -> bool {
        recorded.vouches_for(
            10,
            RECORDED_MTIME,
            RECORDED_MTIME,
            Some(&FileId::from_stored(vec![7], None)),
        )
    }

    #[test]
    fn a_record_vouches_for_the_stat_it_recorded() {
        assert!(vouches(&record()));
    }

    #[test]
    fn a_record_does_not_vouch_for_another_size() {
        let recorded = record();
        assert!(!recorded.vouches_for(
            11,
            RECORDED_MTIME,
            RECORDED_MTIME,
            recorded.file_id.as_ref()
        ));
    }

    #[test]
    fn a_record_does_not_vouch_for_a_moved_modification_time() {
        let recorded = record();
        assert!(!recorded.vouches_for(
            10,
            RECORDED_MTIME + 1,
            RECORDED_MTIME,
            recorded.file_id.as_ref()
        ));
    }

    /// A same-size edit whose tool put the modification time back still
    /// moves the change time.
    #[test]
    fn a_record_does_not_vouch_for_a_moved_change_time() {
        let recorded = record();
        assert!(!recorded.vouches_for(
            10,
            RECORDED_MTIME,
            RECORDED_MTIME + 1,
            recorded.file_id.as_ref()
        ));
    }

    #[test]
    fn a_record_does_not_vouch_for_another_node() {
        let recorded = record();
        assert!(!recorded.vouches_for(
            10,
            RECORDED_MTIME,
            RECORDED_MTIME,
            Some(&FileId::from_stored(vec![8], None))
        ));
    }

    #[test]
    fn a_record_does_not_vouch_for_a_node_whose_id_was_not_read() {
        let recorded = record();
        assert!(!recorded.vouches_for(10, RECORDED_MTIME, RECORDED_MTIME, None));
    }

    /// A volume that records no IDs leaves the size and the two times to
    /// decide.
    #[test]
    fn a_record_with_no_file_id_vouches_on_the_stat_alone() {
        let recorded = RecordedFile {
            file_id: None,
            ..record()
        };
        assert!(recorded.vouches_for(10, RECORDED_MTIME, RECORDED_MTIME, None));
    }

    #[test]
    fn a_record_with_no_content_vouches_for_nothing() {
        assert!(!vouches(&RecordedFile {
            file_hash: String::new(),
            ..record()
        }));
    }

    #[test]
    fn a_record_with_no_modification_time_vouches_for_nothing() {
        let recorded = RecordedFile {
            mtime_nanos: 0,
            ..record()
        };
        assert!(!recorded.vouches_for(10, 0, RECORDED_MTIME, recorded.file_id.as_ref()));
    }

    /// A write in the same clock tick as the recorded time would leave that
    /// time unchanged, so a reading taken inside that tick proves nothing.
    #[test]
    fn a_record_read_within_the_clock_margin_of_its_time_vouches_for_nothing() {
        assert!(!vouches(&RecordedFile {
            hashed_at: RECORDED_MTIME + FINE_CLOCK_MARGIN_NANOS,
            ..record()
        }));
        assert!(vouches(&RecordedFile {
            hashed_at: RECORDED_MTIME + FINE_CLOCK_MARGIN_NANOS + 1,
            ..record()
        }));
    }

    /// A change in the same clock tick as the recorded change time would
    /// leave it unchanged too, so the change time needs the same margin.
    #[test]
    fn a_record_read_within_the_clock_margin_of_its_change_time_vouches_for_nothing() {
        let changed = RECORDED_MTIME + 30_000_000_000;
        let recorded = |hashed_at| RecordedFile {
            ctime_nanos: changed,
            hashed_at,
            ..record()
        };
        let id = FileId::from_stored(vec![7], None);
        assert!(!recorded(changed + FINE_CLOCK_MARGIN_NANOS).vouches_for(
            10,
            RECORDED_MTIME,
            changed,
            Some(&id)
        ));
        assert!(recorded(changed + FINE_CLOCK_MARGIN_NANOS + 1).vouches_for(
            10,
            RECORDED_MTIME,
            changed,
            Some(&id)
        ));
    }

    /// A platform with no change time leaves the modification time to decide.
    #[test]
    fn a_record_with_no_change_time_vouches_on_the_modification_time() {
        let recorded = RecordedFile {
            ctime_nanos: 0,
            ..record()
        };
        assert!(recorded.vouches_for(10, RECORDED_MTIME, 0, recorded.file_id.as_ref()));
    }

    /// A whole-second modification time is what a two-second filesystem
    /// records, so the margin is two seconds.
    #[test]
    fn a_whole_second_record_needs_two_seconds_of_margin() {
        let whole = 1_700_000_000_000_000_000;
        let recorded = |hashed_at| RecordedFile {
            mtime_nanos: whole,
            ctime_nanos: whole,
            hashed_at,
            file_id: None,
            ..record()
        };
        assert!(!recorded(whole + COARSE_CLOCK_MARGIN_NANOS).vouches_for(10, whole, whole, None));
        assert!(
            recorded(whole + COARSE_CLOCK_MARGIN_NANOS + 1).vouches_for(10, whole, whole, None)
        );
    }

    /// The record of `rel` in the walked folder at `root` as a walk would
    /// leave it, carrying `hash` and read a minute after the file's times.
    fn recorded_at(root: &Path, rel: &str, hash: &str) -> RecordedFiles {
        let meta = fs::symlink_metadata(root.join(rel)).unwrap();
        let mtime = meta.modified().map_or(0, system_time_to_nanos);
        let ctime = change_time_nanos(&meta);
        let known = RecordedFile {
            file_hash: hash.to_owned(),
            file_size: i64::try_from(meta.len()).unwrap(),
            mtime_nanos: mtime,
            ctime_nanos: ctime,
            hashed_at: mtime.max(ctime) + 60_000_000_000,
            file_id: lstat(Volume::of(root), &root.join(rel)).unwrap().file_id,
        };
        RecordedFiles::from([(rel.to_owned(), known)])
    }

    /// A file the ledger vouches for keeps the recorded hash, which here is
    /// not its content's: proof the walk did not read it.
    #[test]
    fn a_walk_takes_a_file_the_ledger_vouches_for_unread() {
        let root = scratch("vouched");
        write(&root, "kept.txt", b"kept");
        write(&root, "new.txt", b"new");
        let recorded = recorded_at(&root, "kept.txt", "recorded");

        let (rows, stats) = walk(&root, &Ignorer::new(&[]), &recorded);

        let kept = rows.iter().find(|r| r.relative_path == "kept.txt").unwrap();
        assert_eq!(kept.file_hash, "recorded");
        assert!(kept.reused);
        let new = rows.iter().find(|r| r.relative_path == "new.txt").unwrap();
        assert_eq!(new.file_hash, hash_file(&root.join("new.txt")).unwrap());
        assert!(!new.reused);
        assert_eq!((stats.files, stats.hashed, stats.reused), (2, 1, 1));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_walk_reads_a_file_whose_size_moved_since_its_record() {
        let root = scratch("moved-size");
        write(&root, "grown.txt", b"short");
        let recorded = recorded_at(&root, "grown.txt", "recorded");
        write(&root, "grown.txt", b"a longer text");

        let (rows, stats) = walk(&root, &Ignorer::new(&[]), &recorded);

        assert_eq!(
            rows[0].file_hash,
            hash_file(&root.join("grown.txt")).unwrap()
        );
        assert!(!rows[0].reused);
        assert_eq!((stats.hashed, stats.reused), (1, 0));
        let _ = fs::remove_dir_all(&root);
    }

    /// A listing reads no file whatever the ledger holds, and counts none as
    /// hashed or reused.
    #[test]
    fn a_listing_counts_no_file_as_hashed_or_reused() {
        let root = scratch("listing");
        write(&root, "dir/a.txt", b"a");
        let (rows, stats) = list_under(&root, "dir", &Ignorer::new(&[]));
        assert_eq!(rows[0].file_hash, "");
        assert_eq!((stats.files, stats.hashed, stats.reused), (1, 0, 0));
        let _ = fs::remove_dir_all(&root);
    }
}
