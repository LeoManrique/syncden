//! The whole-file SHA-256 hasher that produces `file_hash`, always over the
//! plaintext. It is both `tracked_files.file_hash` and the upload-init `file_hash`.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

/// The streaming read buffer size (64 KiB).
const READ_BUFFER: usize = 64 * 1024;

/// What [`hash_file`] answers for an empty file: every empty file holds these
/// bytes, so they identify none of them.
pub const EMPTY_CONTENT_HASH: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Stream `path` through SHA-256 and return the lowercase hex digest.
///
/// A 0-byte file hashes to the SHA-256 of the empty input; any I/O error is
/// returned.
pub fn hash_file(path: &Path) -> Result<String, io::Error> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    // Heap-allocated so the 64 KiB buffer never lands on the stack.
    let mut buf = vec![0_u8; READ_BUFFER];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("syncden-hash-test-{}-{name}", std::process::id()));
        let mut f = File::create(&p).unwrap();
        f.write_all(bytes).unwrap();
        p
    }

    #[test]
    fn known_vector_abc() {
        let p = temp_file("abc", b"abc");
        let got = hash_file(&p).unwrap();
        assert_eq!(
            got,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn empty_file_hashes_empty_input() {
        let p = temp_file("empty", b"");
        let got = hash_file(&p).unwrap();
        assert_eq!(got, EMPTY_CONTENT_HASH);
        assert_eq!(
            got,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn output_is_lowercase_hex() {
        let p = temp_file("lc", b"hello world");
        let got = hash_file(&p).unwrap();
        assert!(
            got.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        let _ = std::fs::remove_file(&p);
    }
}
