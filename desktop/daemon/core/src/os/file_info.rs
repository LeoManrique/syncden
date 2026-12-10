//! Windows node and volume facts the standard library does not expose: a
//! node's 128-bit file ID, its volume serial and link count, and the volume's
//! file system.
//!
//! [`lstat_with_id`] reads the metadata and the ID from one handle opened with
//! no data access. The serial is the 64-bit one from `FILE_ID_INFO`, so it is
//! only comparable with serials read through this module.

#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO,
    FILE_INFO_BY_HANDLE_CLASS, FILE_STANDARD_INFO, FileIdInfo, FileStandardInfo, GetDriveTypeW,
    GetFileInformationByHandleEx, GetVolumeInformationByHandleW, GetVolumePathNameW,
};
use windows_sys::Win32::System::SystemServices::FILE_SUPPORTS_OPEN_BY_FILE_ID;
use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

/// One node's metadata and identity, read through one handle.
#[derive(Debug)]
pub struct NodeInfo {
    /// What `std::fs::symlink_metadata` returns for the node.
    pub meta: Metadata,
    /// The 64-bit serial of the volume the node is on.
    pub volume_serial: u64,
    /// The node's ID on that volume, as the file system reports it.
    pub file_id: [u8; 16],
    /// How many names the node has (hard links).
    pub links: u32,
}

/// Read the node at `path` (a symlink or junction itself, not its target).
///
/// # Errors
///
/// The node cannot be opened, or a query on it fails.
pub fn lstat_with_id(path: &Path) -> io::Result<NodeInfo> {
    let file = open_node(path)?;
    let meta = file.metadata()?;
    let id: FILE_ID_INFO = info_by_handle(&file)?;
    let standard: FILE_STANDARD_INFO = info_by_handle(&file)?;
    Ok(NodeInfo {
        meta,
        volume_serial: id.VolumeSerialNumber,
        file_id: id.FileId.Identifier,
        links: standard.NumberOfLinks,
    })
}

/// The volume a folder root is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    /// The 64-bit serial its nodes report in [`NodeInfo::volume_serial`].
    pub serial: u64,
    /// The file system's name (`NTFS`, `ReFS`, `exFAT`, `FAT32`, …).
    pub fs_name: String,
    /// The file system can open a file by its ID, so it keeps IDs it can be
    /// held to (`FILE_SUPPORTS_OPEN_BY_FILE_ID`).
    pub opens_by_file_id: bool,
    /// The volume is a network share, whose IDs the server synthesises.
    pub remote: bool,
}

/// Read the volume of the directory at `root`.
///
/// # Errors
///
/// `root` cannot be opened, or a query on it or its volume fails.
pub fn volume_info(root: &Path) -> io::Result<VolumeInfo> {
    let file = open_node(root)?;
    let id: FILE_ID_INFO = info_by_handle(&file)?;
    let mut flags = 0u32;
    let mut name = [0u16; 64];
    // SAFETY: the handle is open for the life of `file`; `flags` and `name`
    // are writable for the sizes given, and the unused outputs are null, which
    // the function accepts.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw mut flags,
            name.as_mut_ptr(),
            buffer_len(&name),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(VolumeInfo {
        serial: id.VolumeSerialNumber,
        fs_name: from_wide(&name),
        opens_by_file_id: flags & FILE_SUPPORTS_OPEN_BY_FILE_ID != 0,
        remote: is_remote(root)?,
    })
}

/// Open the node at `path` for its attributes only, as
/// `std::fs::symlink_metadata` does.
fn open_node(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// A `GetFileInformationByHandleEx` result struct and the class that fills it.
/// Pairing them here is what keeps [`info_by_handle`] sound.
trait ByHandleClass: Default {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS;
}

impl ByHandleClass for FILE_ID_INFO {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS = FileIdInfo;
}

impl ByHandleClass for FILE_STANDARD_INFO {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS = FileStandardInfo;
}

/// Read one information class from an open handle.
fn info_by_handle<T: ByHandleClass>(file: &File) -> io::Result<T> {
    let mut info = T::default();
    let size = u32::try_from(size_of::<T>()).map_err(io::Error::other)?;
    // SAFETY: the handle is open for the life of `file`; `info` is a writable
    // `T` of `size` bytes, and `T::CLASS` is the class whose output is a `T`.
    let ok = unsafe {
        GetFileInformationByHandleEx(file.as_raw_handle(), T::CLASS, (&raw mut info).cast(), size)
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

/// Whether `path` is on a network share (a mapped drive or a UNC path).
fn is_remote(path: &Path) -> io::Result<bool> {
    let wide = to_wide(path.as_os_str());
    // The volume's mount point is a prefix of the path, so it fits in the
    // path's own length plus the trailing separator the function adds.
    let mut mount = vec![0u16; wide.len() + 1];
    // SAFETY: `wide` is NUL-terminated; `mount` is writable for the length
    // given.
    let ok = unsafe { GetVolumePathNameW(wide.as_ptr(), mount.as_mut_ptr(), buffer_len(&mount)) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `GetVolumePathNameW` NUL-terminated `mount`.
    Ok(unsafe { GetDriveTypeW(mount.as_ptr()) } == DRIVE_REMOTE)
}

/// `s` as a NUL-terminated UTF-16 string.
fn to_wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// The text of a NUL-terminated UTF-16 buffer.
fn from_wide(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// A buffer's length in UTF-16 units, as Win32 takes it.
fn buffer_len(buffer: &[u16]) -> u32 {
    u32::try_from(buffer.len()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "syncden-file-info-{name}-{}",
            crate::test_scratch::unique()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The metadata is the one `symlink_metadata` reads, for a file, a
    /// directory and a symlink's own node.
    #[test]
    fn the_metadata_is_what_symlink_metadata_reads() {
        let root = scratch("meta");
        std::fs::write(root.join("a.txt"), b"hello").unwrap();
        std::fs::create_dir(root.join("d")).unwrap();
        let mut paths = vec![root.join("a.txt"), root.join("d")];
        // Creating a symlink needs Developer Mode or elevation.
        if std::os::windows::fs::symlink_file(root.join("a.txt"), root.join("link")).is_ok() {
            paths.push(root.join("link"));
        }
        for path in paths {
            let info = lstat_with_id(&path).unwrap();
            let std_meta = std::fs::symlink_metadata(&path).unwrap();
            assert_eq!(info.meta.file_type(), std_meta.file_type(), "{path:?}");
            assert_eq!(info.meta.len(), std_meta.len(), "{path:?}");
            assert_eq!(
                info.meta.modified().unwrap(),
                std_meta.modified().unwrap(),
                "{path:?}"
            );
            assert_eq!(
                info.meta.created().unwrap(),
                std_meta.created().unwrap(),
                "{path:?}"
            );
        }
    }

    /// A node and its root report the same volume serial, and a file with a
    /// second name reports both names.
    #[test]
    fn a_node_reports_its_volume_and_its_names() {
        let root = scratch("links");
        std::fs::write(root.join("a.txt"), b"x").unwrap();
        let volume = volume_info(&root).unwrap();
        let before = lstat_with_id(&root.join("a.txt")).unwrap();
        assert_eq!(before.volume_serial, volume.serial);
        assert_eq!(before.links, 1);
        std::fs::hard_link(root.join("a.txt"), root.join("b.txt")).unwrap();
        assert_eq!(lstat_with_id(&root.join("a.txt")).unwrap().links, 2);
    }

    /// A file another handle holds with no sharing at all still yields its
    /// metadata and ID: the open asks for no data access.
    #[test]
    fn an_exclusively_open_file_still_yields_its_id() {
        let root = scratch("exclusive");
        let path = root.join("locked.txt");
        std::fs::write(&path, b"x").unwrap();
        let before = lstat_with_id(&path).unwrap();
        let _held = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let during = lstat_with_id(&path).unwrap();
        assert_eq!(during.file_id, before.file_id);
    }

    /// The temp directory is on a local volume, and an extended-length
    /// (`\\?\`) spelling of it is read the same way.
    #[test]
    fn the_volume_of_a_local_folder_reads_under_either_spelling() {
        let root = scratch("volume");
        let plain = volume_info(&root).unwrap();
        assert!(!plain.remote);
        assert!(!plain.fs_name.is_empty());
        let verbatim = std::fs::canonicalize(&root).unwrap();
        assert_eq!(volume_info(&verbatim).unwrap(), plain);
    }
}
