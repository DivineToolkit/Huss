//! Name hashes used by the game formats. All lowercase their input first,
//! matching the original JS (formats/skl.js, bin.js, xxh64.js, glbhero.js).

/// ELF hash (League .skl / .anm joint names).
pub fn elf(name: &str) -> u32 {
    let mut h: u32 = 0;
    for c in name.bytes().map(|b| b.to_ascii_lowercase()) {
        h = (h << 4).wrapping_add(c as u32);
        let high = h & 0xF000_0000;
        if high != 0 {
            h ^= high >> 24;
        }
        h &= !high;
    }
    h
}

/// FNV-1a 32-bit (League .bin class, field and entry names; clip names).
pub fn fnv1a(name: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for c in name.bytes().map(|b| b.to_ascii_lowercase()) {
        h ^= c as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// MurmurHash2 with seed `0x31415926 ^ len` (Source 2 bone names, Deadlock constraints).
pub fn murmur2(name: &str) -> u32 {
    let data: Vec<u8> = name.bytes().map(|b| b.to_ascii_lowercase()).collect();
    const M: u32 = 0x5bd1_e995;
    let len = data.len() as u32;
    let mut h: u32 = 0x3141_5926 ^ len;
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let rest = chunks.remainder();
    if rest.len() >= 3 {
        h ^= (rest[2] as u32) << 16;
    }
    if rest.len() >= 2 {
        h ^= (rest[1] as u32) << 8;
    }
    if !rest.is_empty() {
        h ^= rest[0] as u32;
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_known() {
        // FNV-1a of the empty string is the offset basis; "a" is a published test vector.
        assert_eq!(fnv1a(""), 0x811c_9dc5);
        assert_eq!(fnv1a("a"), 0xe40c_292c);
        assert_eq!(fnv1a("A"), fnv1a("a"));
    }

    #[test]
    fn elf_known() {
        assert_eq!(elf(""), 0);
        assert_eq!(elf("a"), 0x61);
        assert_eq!(elf("ab"), 0x672);
        assert_eq!(elf("Root"), elf("root"));
    }

    /// Values computed by the 1.2.7 JS (bin.js fnv1a, skl.js elfHash, glbhero.js boneHash).
    #[test]
    fn matches_js() {
        let cases: [(&str, u32, u32, u32); 8] = [
            ("Idle1", 2648300550, 7320193, 473806671),
            ("skinMeshProperties", 1174362372, 234148243, 4001750996),
            ("Root", 553455173, 497252, 3153423456),
            ("L_Hand", 3669896029, 119924804, 1953694944),
            ("head", 845761475, 453492, 1237665725),
            ("spine_2", 3228181625, 175131474, 322482005),
            ("clavicle_L", 1019333161, 218139100, 18463961),
            ("weapon", 1865621569, 131827550, 3957205779),
        ];
        for (n, f, e, m) in cases {
            assert_eq!(fnv1a(n), f, "fnv1a {n}");
            assert_eq!(elf(n), e, "elf {n}");
            assert_eq!(murmur2(n), m, "murmur2 {n}");
        }
    }

    #[test]
    fn murmur2_case_insensitive() {
        assert_eq!(murmur2("Head"), murmur2("head"));
        assert_ne!(murmur2("head"), murmur2("neck"));
    }
}
