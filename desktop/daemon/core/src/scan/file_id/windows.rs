//! Windows file IDs: the node's 128-bit ID on a local NTFS volume, read from
//! the same handle as its metadata ([`crate::os::file_info`]), confirmed by its
//! creation time. Other volumes (network shares, FAT, exFAT, `ReFS`) record none.

use std::io;
use std::path::Path;

use super::{FileId, Stat, Volume};
use crate::os::file_info::{self, NodeInfo, VolumeInfo};

/// The volume of `root`: its serial, when it is a volume whose IDs hold.
pub(super) fn volume_of(root: &Path) -> Option<Volume> {
    let volume = file_info::volume_info(root).ok()?;
    keeps_stable_ids(&volume).then_some(Volume {
        serial: volume.serial,
    })
}

/// Whether the volume's file IDs name its nodes stably.
fn keeps_stable_ids(volume: &VolumeInfo) -> bool {
    volume.fs_name == "NTFS" && volume.opens_by_file_id && !volume.remote
}

/// `lstat` the node at `abs`, and read its ID from the same handle when
/// `volume` keeps them. A node whose ID cannot be read gets the plain `lstat`
/// and no ID, so it pairs by content.
pub(super) fn lstat(volume: Option<Volume>, abs: &Path) -> io::Result<Stat> {
    let Some(volume) = volume else {
        return plain(abs);
    };
    match file_info::lstat_with_id(abs) {
        Ok(node) => Ok(Stat {
            file_id: file_id(volume, &node),
            links: node.links,
            meta: node.meta,
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(e),
        Err(_) => plain(abs),
    }
}

/// The node's `lstat` alone, which says nothing of its other names: one is
/// assumed.
fn plain(abs: &Path) -> io::Result<Stat> {
    Ok(Stat {
        meta: std::fs::symlink_metadata(abs)?,
        file_id: None,
        links: 1,
    })
}

/// The node's ID, or `None` when it is on another volume than the root (a
/// mounted folder), or has no creation time.
fn file_id(volume: Volume, node: &NodeInfo) -> Option<FileId> {
    if node.volume_serial != volume.serial {
        return None;
    }
    Some(FileId {
        number: node.file_id.to_vec(),
        birth_ns: Some(super::created_ns(&node.meta)?),
    })
}
