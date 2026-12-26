use std::fmt::Write;

/// A file's fingerprint in the settings files: its length and FNV-1a's 64 bits. It tells a changed file from an unchanged one; it is no
/// protection against somebody who wants two files to look the same.
pub fn hash(bytes: &[u8]) -> String {
    let h = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    let mut out = String::with_capacity(28);
    let _ = write!(out, "{:x}-{h:016x}", bytes.len());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_hash_is_fnv_1a_with_the_length() {
        assert_eq!(super::hash(b""), "0-cbf29ce484222325");
        assert_eq!(super::hash(b"foobar"), "6-85944171f73967e8");
    }
}
