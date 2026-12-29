//! What kleene and a program of its own on the same computer prove to each other before either does anything
//! the other asks: that both hold one secret, which only this person's files give (ADR 0009). A port on the
//! loopback is open to every program of the computer; the secret is not.

use std::io::Write as _;

/// HMAC-SHA256 of `text` under `secret`, in hex: what kleene and a program of its own (its browser extension, its Blender
/// add-on) prove to each other with (`extension/link.js` has the same).
pub fn mac(secret: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut key = [0_u8; 64];
    if secret.len() > 64 {
        key[..32].copy_from_slice(&Sha256::digest(secret.as_bytes()));
    } else {
        key[..secret.len()].copy_from_slice(secret.as_bytes());
    }
    let inner = Sha256::new().chain_update(key.map(|b| b ^ 0x36)).chain_update(text.as_bytes()).finalize();
    let outer = Sha256::new().chain_update(key.map(|b| b ^ 0x5c)).chain_update(inner).finalize();
    hex(&outer)
}

/// Bytes as lowercase hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut all, b| {
        let _ = write!(all, "{b:02x}");
        all
    })
}

/// Whether two proofs are the same, in a time that does not tell where they differ.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |all, (x, y)| all | (x ^ y)) == 0
}

/// `n` bytes nobody can guess, in hex.
pub fn random(n: usize) -> Result<String, String> {
    let mut bytes = vec![0_u8; n];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("the system gave no random bytes: {e}"))?;
    Ok(hex(&bytes))
}

/// A secret of this person's kleene and a program of its own, kept in the file `name` of `dir` (the person's
/// settings folder), theirs alone to read; made the first time it is asked for.
pub fn token(dir: &std::path::Path, name: &str) -> Result<String, String> {
    let file = dir.join(name);
    let kept = || std::fs::read_to_string(&file).ok().map(|t| t.trim().to_string()).filter(|t| t.len() >= 32);
    if let Some(token) = kept() {
        return Ok(token);
    }
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    // (Written whole beside it, then given its name, which fails where another kleene was first: nobody reads half
    // of it, and there is one for both.)
    let token = random(32)?;
    let whole = dir.join(format!("{name}.{}", std::process::id()));
    let _ = std::fs::remove_file(&whole);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&whole).and_then(|mut made| made.write_all(token.as_bytes())).map_err(failed)?;
    let named = std::fs::hard_link(&whole, &file);
    let _ = std::fs::remove_file(&whole);
    match named {
        Ok(()) => Ok(token),
        Err(e) => kept().ok_or_else(|| failed(e)),
    }
}
