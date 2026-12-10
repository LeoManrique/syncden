//! Unix file IDs: the inode on the root's device, confirmed by the birth time
//! (`st_birthtime` on Apple systems, `statx` on Linux).

use std::fs::Metadata;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use super::{FileId, Stat, Volume};

/// The volume of `root`: its device, when its filesystem keeps IDs stable.
pub(super) fn volume_of(root: &Path) -> Option<Volume> {
    if !keeps_stable_ids(root) {
        return None;
    }
    let meta = std::fs::metadata(root).ok()?;
    Some(Volume { dev: meta.dev() })
}

/// `lstat` the node at `abs`, and read its ID when `volume` keeps them.
pub(super) fn lstat(volume: Option<Volume>, abs: &Path) -> io::Result<Stat> {
    let meta = std::fs::symlink_metadata(abs)?;
    let file_id = volume.and_then(|volume| file_id(volume, abs, &meta));
    let links = u32::try_from(meta.nlink()).unwrap_or(u32::MAX);
    Ok(Stat {
        meta,
        file_id,
        links,
    })
}

/// The ID of the node at `abs` that `meta` describes, or `None` when it is on
/// another device than the root (a nested mount), or has no birth time.
fn file_id(volume: Volume, abs: &Path, meta: &Metadata) -> Option<FileId> {
    if meta.dev() != volume.dev {
        return None;
    }
    Some(FileId {
        number: meta.ino().to_be_bytes().to_vec(),
        birth_ns: Some(birth_ns(abs, meta)?),
    })
}

/// When the node `meta` describes was created: Apple's `lstat` carries it.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn birth_ns(_abs: &Path, meta: &Metadata) -> Option<i64> {
    super::created_ns(meta)
}

/// When the node `meta` describes was created, as unix-nanos, read with
/// `statx`: the standard library asks for it on glibc Linux only, never on
/// Android. `None` when the filesystem keeps none, or when the node at `abs`
/// is no longer the one `meta` describes.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn birth_ns(abs: &Path, meta: &Metadata) -> Option<i64> {
    use rustix::fs::{AtFlags, CWD, StatxFlags, statx};
    let stx = statx(
        CWD,
        abs,
        AtFlags::SYMLINK_NOFOLLOW,
        StatxFlags::INO | StatxFlags::BTIME,
    )
    .ok()?;
    if stx.stx_mask & StatxFlags::BTIME.bits() == 0 || stx.stx_ino != meta.ino() {
        return None;
    }
    let ns = stx
        .stx_btime
        .tv_sec
        .checked_mul(1_000_000_000)?
        .checked_add(i64::from(stx.stx_btime.tv_nsec))?;
    Some(ns).filter(|&ns| ns != 0)
}

/// No other Unix is a supported target: [`keeps_stable_ids`] records no IDs
/// there, so this is never asked.
#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "android"
    ))
))]
fn birth_ns(_abs: &Path, _meta: &Metadata) -> Option<i64> {
    None
}

/// Whether the filesystem holding `root` numbers its nodes stably: a node
/// keeps its number across a rename and a remount. Local journaled and
/// copy-on-write filesystems do; FAT, exFAT, network and FUSE filesystems do
/// not promise it.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn keeps_stable_ids(root: &Path) -> bool {
    const STABLE: [&[u8]; 2] = [b"apfs", b"hfs"];
    let Ok(stat) = rustix::fs::statfs(root) else {
        return false;
    };
    let name: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c.cast_unsigned())
        .collect();
    STABLE.contains(&name.as_slice())
}

/// Whether the filesystem holding `root` numbers its nodes stably (see the
/// Apple variant). Matched by the superblock magic `statfs` reports.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn keeps_stable_ids(root: &Path) -> bool {
    const STABLE: [i128; 6] = [
        0xEF53,      // ext2, ext3, ext4
        0x5846_5342, // xfs
        0x9123_683E, // btrfs
        0xF2F5_2010, // f2fs
        0x0102_1994, // tmpfs
        0x2FC1_2FC1, // zfs
    ];
    let Ok(stat) = rustix::fs::statfs(root) else {
        return false;
    };
    STABLE.contains(&i128::from(stat.f_type))
}

/// No other Unix is a supported target: record no IDs there.
#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "android"
    ))
))]
fn keeps_stable_ids(_root: &Path) -> bool {
    false
}
