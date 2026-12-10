//! Keeping a losing version's bytes on this device as a conflict copy: the
//! copy's name, its placement next to the file, and the counter.
//!
//! The copy is an ordinary file of the folder, so the watcher uploads it. Its
//! name follows the same format as the relay's conflict copies:
//!
//! `<stem> (conflicted copy[ <n>][ from <label>] <YYYY-MM-DD HHMMSS>)<ext>`
//!
//! Preservation is best-effort and never fails its caller: a failure logs and
//! the caller proceeds.

use std::fmt::Write as _;
use std::path::Path;

use super::download::{TempFile, temp_path};

/// The longest copy name: `NAME_MAX` (255 bytes on Linux and macOS, 255 UTF-16
/// units on NTFS) less what the download temp name `.syncden.<name>.tmp` adds,
/// so every device can fetch the copy through its temp file too.
const MAX_CONFLICT_NAME_BYTES: usize = 255 - ".syncden..tmp".len();

/// The longest device label; a device name longer than this says nothing a
/// shorter one does not.
const MAX_DEVICE_LABEL_LEN: usize = 32;

/// How many names one copy tries. Each clash is a different version of one
/// file written by one device in one second, so real edits never reach it.
pub(crate) const MAX_CONFLICT_COPY_NAMES: u32 = 100;

/// Copy the losing bytes at `src` next to `rel` under the first free copy name
/// ([`conflict_copy_rel`]) and return the copy's folder-relative path. A name
/// already holding these bytes (`content_hash` is the plaintext hash) is
/// reused; a copy never replaces a file. `None` when no copy landed (logged).
pub(crate) fn preserve_as_conflict_copy(
    root: &Path,
    src: &Path,
    rel: &str,
    content_hash: &str,
    mtime_nanos: i64,
    label: &str,
    counters: &crate::metrics::SyncCounters,
) -> Option<String> {
    let src_len = std::fs::metadata(src).map(|m| m.len()).ok();
    for n in 1..=MAX_CONFLICT_COPY_NAMES {
        let copy_rel = conflict_copy_rel(rel, label, mtime_nanos, n);
        let copy_abs = root.join(crate::sync::rel_to_native(&copy_rel));
        // A name that something takes while the bytes are copied is looked at
        // again: it may be the same version arriving from the relay.
        for _ in 0..2 {
            match std::fs::symlink_metadata(&copy_abs) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    match place_copy(src, &copy_abs) {
                        Ok(true) => {
                            counters.inc_conflict_copies_created();
                            return Some(copy_rel);
                        }
                        Ok(false) => continue,
                        Err(e) => {
                            tracing::warn!(path = %rel, conflict = %copy_rel, error = %e, "conflict copy: copying the losing bytes failed");
                            return None;
                        }
                    }
                }
                Ok(meta) if holds_same_bytes(&copy_abs, &meta, src_len, content_hash) => {
                    return Some(copy_rel);
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(path = %rel, conflict = %copy_rel, error = %e, "conflict copy: reading the copy's name failed");
                    return None;
                }
            }
            break;
        }
    }
    tracing::warn!(path = %rel, names = MAX_CONFLICT_COPY_NAMES, "conflict copy: every copy name is taken");
    None
}

/// Whether the file at `path` (whose metadata is `meta`) already holds the
/// bytes hashing to `content_hash`; the length is compared first so a name
/// held by another version is not hashed.
fn holds_same_bytes(
    path: &Path,
    meta: &std::fs::Metadata,
    src_len: Option<u64>,
    content_hash: &str,
) -> bool {
    meta.is_file()
        && src_len.is_none_or(|len| len == meta.len())
        && crate::scan::hash::hash_file(path).is_ok_and(|h| h == content_hash)
}

/// Copy `src` to the free name `dest` through a temp sibling. `Ok(false)` when
/// something took `dest` while the bytes were copied: the rename would replace
/// it, so the caller tries the next name.
fn place_copy(src: &Path, dest: &Path) -> std::io::Result<bool> {
    let tmp = TempFile::new(temp_path(dest));
    std::fs::copy(src, tmp.path())?;
    if std::fs::symlink_metadata(dest).is_ok() {
        return Ok(false);
    }
    crate::os::rename::rename(tmp.path(), dest)?;
    tmp.disarm();
    Ok(true)
}

/// Name this device in a copy: the part of `device_name` before its first dot
/// (a hostname's domain), with every character outside `[A-Za-z0-9_-]` turned
/// into `-`, or the first 7 characters of `device_id` when the name says
/// nothing (empty, or "localhost", the hostname of a machine nobody named).
/// Empty when neither is known, and the name then leaves the device out.
pub(crate) fn device_label(device_name: &str, device_id: &str) -> String {
    let label = sanitize_label(device_name.split('.').next().unwrap_or_default());
    if !label.is_empty() && !label.eq_ignore_ascii_case("localhost") {
        return label;
    }
    let mut id = sanitize_label(device_id);
    id.truncate(7);
    id
}

/// Keep a label to characters every filesystem accepts in a name and that the
/// name's own parentheses cannot be confused with.
fn sanitize_label(s: &str) -> String {
    let label: String = s
        .chars()
        .take(MAX_DEVICE_LABEL_LEN)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    label.trim_matches('-').to_owned()
}

/// The `n`-th name (from 1) for a copy of `rel`, in `rel`'s directory. The
/// stem is shortened when the name would pass [`MAX_CONFLICT_NAME_BYTES`], so
/// the marker and the extension always survive; when they alone leave no room
/// for the stem (an early dot in a long name reads as a long extension), the
/// whole name is the stem instead.
pub(crate) fn conflict_copy_rel(rel: &str, label: &str, mtime_nanos: i64, n: u32) -> String {
    let (dir, base) = match rel.rsplit_once('/') {
        Some((dir, base)) => (Some(dir), base),
        None => (None, rel),
    };
    let (mut stem, ext) = split_stem_ext(base);

    let mut marker = String::from("conflicted copy");
    if n > 1 {
        let _ = write!(marker, " {n}");
    }
    if !label.is_empty() {
        marker.push_str(" from ");
        marker.push_str(label);
    }
    let stamp = conflict_time(mtime_nanos);
    let mut suffix = format!(" ({marker} {stamp}){ext}");
    if suffix.len() >= MAX_CONFLICT_NAME_BYTES {
        stem = base;
        suffix = format!(" ({marker} {stamp})");
    }
    let stem = truncate_utf8(stem, MAX_CONFLICT_NAME_BYTES - suffix.len());

    match dir {
        Some(dir) => format!("{dir}/{stem}{suffix}"),
        None => format!("{stem}{suffix}"),
    }
}

/// Split a file name at its last `.`, the extension keeping the dot. A name
/// whose only dot leads it (`.env`) is all stem, like a name with no dot.
fn split_stem_ext(base: &str) -> (&str, &str) {
    match base.rfind('.') {
        Some(i) if i > 0 => base.split_at(i),
        _ => (base, ""),
    }
}

/// `s` shortened to at most `limit` bytes without splitting a character.
fn truncate_utf8(s: &str, limit: usize) -> &str {
    let mut end = limit.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `YYYY-MM-DD HHMMSS` in UTC for `mtime_nanos`, or for now when the file
/// reported no usable time: the name still has to say when the copy was made.
fn conflict_time(mtime_nanos: i64) -> String {
    let at = Some(mtime_nanos)
        .filter(|nanos| *nanos != 0)
        .and_then(|nanos| jiff::Timestamp::from_nanosecond(i128::from(nanos)).ok())
        .unwrap_or_else(jiff::Timestamp::now);
    at.strftime("%Y-%m-%d %H%M%S").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2023-11-14T22:13:20Z. The relay's tests use the same inputs.
    const FIXTURE_NANOS: i64 = 1_700_000_000 * 1_000_000_000;

    #[test]
    fn a_copy_sits_next_to_the_file_it_was_taken_from() {
        assert_eq!(
            conflict_copy_rel("sub/data.bin", "Leos-MacBook-Pro", FIXTURE_NANOS, 1),
            "sub/data (conflicted copy from Leos-MacBook-Pro 2023-11-14 221320).bin"
        );
    }

    #[test]
    fn a_copy_at_the_folder_root_has_no_directory() {
        assert_eq!(
            conflict_copy_rel("notes.txt", "box", FIXTURE_NANOS, 1),
            "notes (conflicted copy from box 2023-11-14 221320).txt"
        );
    }

    #[test]
    fn a_copy_after_a_clash_carries_its_number() {
        assert_eq!(
            conflict_copy_rel("notes.txt", "box", FIXTURE_NANOS, 2),
            "notes (conflicted copy 2 from box 2023-11-14 221320).txt"
        );
    }

    #[test]
    fn a_copy_with_no_known_device_leaves_the_device_out() {
        assert_eq!(
            conflict_copy_rel("notes.txt", "", FIXTURE_NANOS, 1),
            "notes (conflicted copy 2023-11-14 221320).txt"
        );
    }

    #[test]
    fn a_copy_of_a_file_with_no_extension_ends_with_the_marker() {
        assert_eq!(
            conflict_copy_rel("README", "box", FIXTURE_NANOS, 1),
            "README (conflicted copy from box 2023-11-14 221320)"
        );
    }

    #[test]
    fn a_copy_of_a_dotfile_keeps_the_whole_name() {
        assert_eq!(
            conflict_copy_rel("sub/.env", "box", FIXTURE_NANOS, 1),
            "sub/.env (conflicted copy from box 2023-11-14 221320)"
        );
    }

    #[test]
    fn a_copy_splits_at_the_last_dot() {
        assert_eq!(
            conflict_copy_rel("a.tar.gz", "box", FIXTURE_NANOS, 1),
            "a.tar (conflicted copy from box 2023-11-14 221320).gz"
        );
    }

    #[test]
    fn a_copy_of_a_copy_nests() {
        assert_eq!(
            conflict_copy_rel(
                "notes (conflicted copy from box 2023-11-14 221320).txt",
                "box",
                FIXTURE_NANOS,
                1
            ),
            "notes (conflicted copy from box 2023-11-14 221320) (conflicted copy from box 2023-11-14 221320).txt"
        );
    }

    #[test]
    fn a_long_name_shortens_its_stem_and_keeps_the_marker_and_extension() {
        let rel = conflict_copy_rel(
            &format!("sub/{}.txt", "a".repeat(300)),
            "box",
            FIXTURE_NANOS,
            1,
        );
        let name = rel.strip_prefix("sub/").unwrap();
        assert_eq!(name.len(), MAX_CONFLICT_NAME_BYTES);
        assert!(
            name.ends_with(" (conflicted copy from box 2023-11-14 221320).txt"),
            "{name}"
        );
    }

    #[test]
    fn a_long_name_is_never_cut_inside_a_character() {
        let rel = conflict_copy_rel(&format!("{}.txt", "é".repeat(200)), "box", FIXTURE_NANOS, 1);
        assert!(rel.len() <= MAX_CONFLICT_NAME_BYTES, "{} bytes", rel.len());
        assert!(
            rel.ends_with(" (conflicted copy from box 2023-11-14 221320).txt"),
            "{rel}"
        );
    }

    #[test]
    fn a_name_whose_extension_leaves_no_room_is_all_stem() {
        let rel = conflict_copy_rel(
            &format!("Notes v1.{}", "x".repeat(230)),
            "box",
            FIXTURE_NANOS,
            1,
        );
        assert_eq!(
            rel,
            format!(
                "Notes v1.{} (conflicted copy from box 2023-11-14 221320)",
                "x".repeat(188)
            )
        );
    }

    #[test]
    fn a_file_with_no_usable_time_is_named_by_the_current_time() {
        let rel = conflict_copy_rel("notes.txt", "box", 0, 1);
        assert!(!rel.contains("1970-01-01"), "{rel}");
        assert!(rel.starts_with("notes (conflicted copy from box "), "{rel}");
    }

    #[test]
    fn a_device_is_named_by_the_first_label_of_its_hostname() {
        assert_eq!(
            device_label("Leos-MacBook-Pro.local", "c7a33fdf9757"),
            "Leos-MacBook-Pro"
        );
    }

    #[test]
    fn a_hostname_keeps_only_characters_every_filesystem_accepts() {
        assert_eq!(device_label("my host(1)", "c7a33fdf9757"), "my-host-1");
    }

    #[test]
    fn a_long_hostname_is_capped() {
        assert_eq!(
            device_label(&"h".repeat(40), "c7a33fdf9757"),
            "h".repeat(MAX_DEVICE_LABEL_LEN)
        );
    }

    #[test]
    fn a_device_with_no_hostname_is_named_by_its_short_id() {
        assert_eq!(device_label("", "c7a33fdf9757"), "c7a33fd");
    }

    #[test]
    fn a_device_reporting_localhost_is_named_by_its_short_id() {
        assert_eq!(device_label("localhost", "c7a33fdf9757"), "c7a33fd");
    }

    #[test]
    fn an_unknown_device_has_no_label() {
        assert_eq!(device_label("", ""), "");
    }

    /// A scratch folder root holding `sub/doc.txt` with the losing bytes.
    fn scratch_root(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "syncden-conflict-{name}-{}",
            crate::test_scratch::unique()
        ));
        let root = dir.join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/doc.txt"), b"the losing bytes").unwrap();
        (dir, root)
    }

    fn losing_hash(root: &Path) -> String {
        crate::scan::hash::hash_file(&root.join("sub/doc.txt")).unwrap()
    }

    fn preserve(
        root: &Path,
        hash: &str,
        counters: &crate::metrics::SyncCounters,
    ) -> Option<String> {
        preserve_as_conflict_copy(
            root,
            &root.join("sub/doc.txt"),
            "sub/doc.txt",
            hash,
            FIXTURE_NANOS,
            "box",
            counters,
        )
    }

    const FIRST_NAME: &str = "sub/doc (conflicted copy from box 2023-11-14 221320).txt";

    #[test]
    fn a_copy_lands_next_to_the_file_with_the_losing_bytes_and_is_counted() {
        let (dir, root) = scratch_root("lands");
        let counters = crate::metrics::SyncCounters::new();

        let rel = preserve(&root, &losing_hash(&root), &counters).expect("the copy landed");

        assert_eq!(rel, FIRST_NAME);
        assert_eq!(
            std::fs::read(root.join(crate::sync::rel_to_native(&rel))).unwrap(),
            b"the losing bytes"
        );
        assert_eq!(counters.conflict_copies_created(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_leaves_no_temp_file_behind() {
        let (dir, root) = scratch_root("temp");
        let counters = crate::metrics::SyncCounters::new();

        preserve(&root, &losing_hash(&root), &counters).expect("the copy landed");

        let mut names: Vec<String> = std::fs::read_dir(root.join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "doc (conflicted copy from box 2023-11-14 221320).txt",
                "doc.txt"
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_holding_other_bytes_is_skipped_for_the_next_number() {
        let (dir, root) = scratch_root("clash");
        let counters = crate::metrics::SyncCounters::new();
        let taken = root.join(crate::sync::rel_to_native(FIRST_NAME));
        std::fs::write(&taken, b"another version").unwrap();

        let rel = preserve(&root, &losing_hash(&root), &counters).expect("the copy landed");

        assert_eq!(
            rel,
            "sub/doc (conflicted copy 2 from box 2023-11-14 221320).txt"
        );
        assert_eq!(std::fs::read(&taken).unwrap(), b"another version");
        assert_eq!(counters.conflict_copies_created(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_already_holding_the_bytes_is_the_copy() {
        let (dir, root) = scratch_root("again");
        let counters = crate::metrics::SyncCounters::new();
        let hash = losing_hash(&root);
        preserve(&root, &hash, &counters).expect("the first copy landed");

        let again = preserve(&root, &hash, &counters);

        assert_eq!(again.as_deref(), Some(FIRST_NAME));
        assert_eq!(counters.conflict_copies_created(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_source_makes_no_copy() {
        let (dir, root) = scratch_root("gone");
        let counters = crate::metrics::SyncCounters::new();

        let rel = preserve_as_conflict_copy(
            &root,
            &root.join("gone.txt"),
            "gone.txt",
            "abc",
            FIXTURE_NANOS,
            "box",
            &counters,
        );

        assert!(rel.is_none());
        assert_eq!(counters.conflict_copies_created(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
