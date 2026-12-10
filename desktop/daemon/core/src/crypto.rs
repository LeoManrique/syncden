//! Per-block content encryption: deterministic AES-SIV (RFC 5297) under a
//! per-folder key, `HKDF-SHA256(vault_key, info = CONTENT_DOMAIN ‖ folder_id)`.
//! A sealed block is `FORMAT_V1 ‖ SIV tag ‖ ciphertext`, bound to its block
//! index and a last-block flag through the associated data.

use aes_siv::aead::KeyInit as _;
use aes_siv::siv::Aes256Siv;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize as _;

/// The vault key length in bytes.
pub const VAULT_KEY_LEN: usize = 32;

/// The AES-256-SIV key length: two AES-256 keys, one for S2V and one for CTR.
const FOLDER_KEY_LEN: usize = 64;

/// The first byte of every block sealed in this format.
const FORMAT_V1: u8 = 0x01;

/// The SIV tag every sealed block carries.
const TAG_LEN: usize = 16;

/// What sealing adds to a block: the format byte and the SIV tag.
pub const SEAL_OVERHEAD: usize = 1 + TAG_LEN;

/// Separates this format's keys and associated data from any other use of the
/// vault key. Every sealed block depends on these exact bytes, so they never
/// change; a different string is a different format.
const CONTENT_DOMAIN: &[u8] = b"syncden/content/v1";

/// Errors at the crypto boundary. None carries key material.
#[derive(Debug, thiserror::Error)]
pub enum CryptoError {
    /// The vault key was not exactly [`VAULT_KEY_LEN`] bytes.
    #[error("invalid vault key length: {0} (want {VAULT_KEY_LEN})")]
    KeyLength(usize),

    /// HKDF could not expand a folder key (only on an absurd output length).
    #[error("folder key derivation failed")]
    KeyDerivation,

    /// The sealed block holds no bytes at all.
    #[error("sealed block is empty")]
    Empty,

    /// The sealed block starts with a format byte this daemon does not seal.
    #[error("unsupported sealed-block format {0:#04x} (want {FORMAT_V1:#04x})")]
    Format(u8),

    /// AES-SIV seal failed (plaintext too large).
    #[error("block encryption failed")]
    Encrypt,

    /// AES-SIV open failed: another folder's key, another index or flag, or
    /// tampered bytes.
    #[error("block decryption failed (wrong folder key, position, or corrupt ciphertext)")]
    Decrypt,
}

/// A 32-byte symmetric vault key. It seals nothing itself: each folder's
/// blocks are sealed under the [`FolderKey`] derived from it.
#[derive(Clone)]
pub struct VaultKey {
    raw: [u8; VAULT_KEY_LEN],
}

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print key material.
        f.write_str("VaultKey(<redacted>)")
    }
}

impl Drop for VaultKey {
    fn drop(&mut self) {
        self.raw.zeroize();
    }
}

impl VaultKey {
    /// Build a vault key from raw bytes, validating the 32-byte length.
    ///
    /// # Errors
    /// [`CryptoError::KeyLength`] if `bytes` is not exactly 32 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CryptoError> {
        let raw: [u8; VAULT_KEY_LEN] = bytes
            .try_into()
            .map_err(|_| CryptoError::KeyLength(bytes.len()))?;
        Ok(Self { raw })
    }

    /// The key `folder_id`'s blocks are sealed under, the same on every device
    /// holding this vault key.
    ///
    /// # Errors
    /// [`CryptoError::KeyDerivation`] if HKDF refuses the output length, which
    /// 64 bytes is well within.
    pub fn folder_key(&self, folder_id: &str) -> Result<FolderKey, CryptoError> {
        let mut info = Vec::with_capacity(CONTENT_DOMAIN.len() + folder_id.len());
        info.extend_from_slice(CONTENT_DOMAIN);
        info.extend_from_slice(folder_id.as_bytes());
        let mut key = [0_u8; FOLDER_KEY_LEN];
        Hkdf::<Sha256>::new(None, &self.raw)
            .expand(&info, &mut key)
            .map_err(|_| CryptoError::KeyDerivation)?;
        Ok(FolderKey { key })
    }
}

/// One folder's content key: seals and opens that folder's blocks.
#[derive(Clone)]
pub struct FolderKey {
    key: [u8; FOLDER_KEY_LEN],
}

impl std::fmt::Debug for FolderKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print key material.
        f.write_str("FolderKey(<redacted>)")
    }
}

impl Drop for FolderKey {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

impl FolderKey {
    /// Seal block `index` of a file, `last` when it is the file's final block.
    ///
    /// # Errors
    /// [`CryptoError::Encrypt`] if the seal fails (plaintext too large).
    pub fn seal_block(
        &self,
        plaintext: &[u8],
        index: u64,
        last: bool,
    ) -> Result<Vec<u8>, CryptoError> {
        let sealed = self
            .cipher()
            .encrypt(associated_data(index, last), plaintext)
            .map_err(|_| CryptoError::Encrypt)?;
        let mut block = Vec::with_capacity(1 + sealed.len());
        block.push(FORMAT_V1);
        block.extend_from_slice(&sealed);
        Ok(block)
    }

    /// Open block `index` of a file, `last` when it is the file's final block.
    ///
    /// # Errors
    /// [`CryptoError::Empty`] or [`CryptoError::Format`] when the bytes are not
    /// a block in this format, [`CryptoError::Decrypt`] when they do not open
    /// under this key at this position.
    pub fn open_block(
        &self,
        sealed: &[u8],
        index: u64,
        last: bool,
    ) -> Result<Vec<u8>, CryptoError> {
        let (&format, body) = sealed.split_first().ok_or(CryptoError::Empty)?;
        if format != FORMAT_V1 {
            return Err(CryptoError::Format(format));
        }
        self.cipher()
            .decrypt(associated_data(index, last), body)
            .map_err(|_| CryptoError::Decrypt)
    }

    fn cipher(&self) -> Aes256Siv {
        Aes256Siv::new(&self.key.into())
    }
}

/// The associated data that binds a block to its position in the file.
fn associated_data(index: u64, last: bool) -> [Vec<u8>; 3] {
    [
        CONTENT_DOMAIN.to_vec(),
        index.to_be_bytes().to_vec(),
        vec![u8::from(last)],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_key() -> VaultKey {
        // A fixed non-trivial 32-byte key (0,1,2,...,31).
        let raw: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
        VaultKey::from_bytes(&raw).unwrap()
    }

    fn folder_key() -> FolderKey {
        vault_key().folder_key("folder-a").unwrap()
    }

    #[test]
    fn a_vault_key_is_exactly_32_bytes() {
        assert!(matches!(
            VaultKey::from_bytes(&[0_u8; 16]),
            Err(CryptoError::KeyLength(16))
        ));
        assert!(matches!(
            VaultKey::from_bytes(&[0_u8; 33]),
            Err(CryptoError::KeyLength(33))
        ));
        assert!(VaultKey::from_bytes(&[0_u8; 32]).is_ok());
    }

    #[test]
    fn a_block_opens_to_its_plaintext() {
        let k = folder_key();
        for len in [0_usize, 1, 15, 16, 17, 262_144] {
            let plaintext = vec![0xAB_u8; len];
            let sealed = k.seal_block(&plaintext, 3, false).unwrap();
            assert_eq!(k.open_block(&sealed, 3, false).unwrap(), plaintext);
        }
    }

    #[test]
    fn sealing_adds_the_format_byte_and_the_tag() {
        let plaintext = b"the quick brown fox jumps over the lazy dog";
        let sealed = folder_key().seal_block(plaintext, 0, true).unwrap();
        assert_eq!(sealed.len(), plaintext.len() + SEAL_OVERHEAD);
        assert_eq!(sealed[0], FORMAT_V1);
        assert_ne!(&sealed[SEAL_OVERHEAD..], &plaintext[..]);
    }

    #[test]
    fn the_same_block_seals_to_the_same_bytes() {
        let k = folder_key();
        let plaintext = vec![7_u8; 1024];
        assert_eq!(
            k.seal_block(&plaintext, 2, false).unwrap(),
            k.seal_block(&plaintext, 2, false).unwrap()
        );
    }

    #[test]
    fn two_contents_at_one_position_share_no_keystream() {
        let k = folder_key();
        let first = vec![0x11_u8; 1024];
        let second = vec![0x22_u8; 1024];
        let a = k.seal_block(&first, 0, true).unwrap();
        let b = k.seal_block(&second, 0, true).unwrap();
        let sealed_xor: Vec<u8> = a[SEAL_OVERHEAD..]
            .iter()
            .zip(&b[SEAL_OVERHEAD..])
            .map(|(x, y)| x ^ y)
            .collect();
        let plain_xor: Vec<u8> = first.iter().zip(&second).map(|(x, y)| x ^ y).collect();
        assert_ne!(sealed_xor, plain_xor);
    }

    #[test]
    fn a_block_sealed_in_one_folder_does_not_open_in_another() {
        let sealed = folder_key().seal_block(b"secret", 0, true).unwrap();
        let other = vault_key().folder_key("folder-b").unwrap();
        assert!(matches!(
            other.open_block(&sealed, 0, true),
            Err(CryptoError::Decrypt)
        ));
    }

    #[test]
    fn a_block_moved_to_another_index_does_not_open() {
        let k = folder_key();
        let sealed = k.seal_block(b"secret", 0, false).unwrap();
        assert!(matches!(
            k.open_block(&sealed, 1, false),
            Err(CryptoError::Decrypt)
        ));
    }

    #[test]
    fn a_middle_block_does_not_open_as_the_last() {
        let k = folder_key();
        let sealed = k.seal_block(b"secret", 4, false).unwrap();
        assert!(matches!(
            k.open_block(&sealed, 4, true),
            Err(CryptoError::Decrypt)
        ));
    }

    #[test]
    fn a_tampered_block_does_not_open() {
        let k = folder_key();
        let mut sealed = k.seal_block(b"secret", 0, true).unwrap();
        let end = sealed.len() - 1;
        sealed[end] ^= 0xFF;
        assert!(matches!(
            k.open_block(&sealed, 0, true),
            Err(CryptoError::Decrypt)
        ));
    }

    #[test]
    fn another_format_byte_is_refused() {
        let k = folder_key();
        let mut sealed = k.seal_block(b"secret", 0, true).unwrap();
        sealed[0] = 0x02;
        assert!(matches!(
            k.open_block(&sealed, 0, true),
            Err(CryptoError::Format(0x02))
        ));
    }

    #[test]
    fn an_empty_sealed_block_is_refused() {
        assert!(matches!(
            folder_key().open_block(&[], 0, true),
            Err(CryptoError::Empty)
        ));
    }

    /// Known answers computed with an independent AES-SIV and HKDF (Python's
    /// `cryptography`): they pin the key derivation, the key split, the
    /// associated data and the block layout.
    #[test]
    fn a_block_seals_to_the_formats_known_answer() {
        let k = folder_key();
        assert_eq!(
            hex::encode(k.seal_block(b"notes", 0, true).unwrap()),
            "01c0b5ffeb9426cf79e80907ab1d5f9bdab334bebb50"
        );
        assert_eq!(
            hex::encode(k.seal_block(b"abc", 7, false).unwrap()),
            "014a099ed9690b5e38928072d77e2b949135b42b"
        );
    }

    #[test]
    fn an_empty_block_seals_to_the_formats_known_answer() {
        let sealed = folder_key().seal_block(b"", 0, true).unwrap();
        assert_eq!(hex::encode(&sealed), "019aba3a319c126d41f2bb79a0c5ed52eb");
        assert!(
            folder_key()
                .open_block(&sealed, 0, true)
                .unwrap()
                .is_empty()
        );
    }
}
