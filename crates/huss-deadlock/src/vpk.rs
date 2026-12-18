//! VPK (Valve package) directory: the paths a .vpk holds. Paths only, like 1.2.7's readVpk.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Lists the paths in a VPK directory tree (bytes from the start of the file).
pub fn list_bytes(head_and_tree: &[u8]) -> io::Result<Vec<String>> {
    if head_and_tree.len() < 12 || u32::from_le_bytes(head_and_tree[0..4].try_into().unwrap()) != 0x55aa_1234 {
        return Err(bad("not a VPK file"));
    }
    let version = u32::from_le_bytes(head_and_tree[4..8].try_into().unwrap());
    let tree_size = u32::from_le_bytes(head_and_tree[8..12].try_into().unwrap()) as usize;
    let header = if version == 2 { 28 } else { 12 };
    let tree = head_and_tree.get(header..header + tree_size).ok_or_else(|| bad("the VPK directory is cut short"))?;
    parse_tree(tree)
}

fn parse_tree(tree: &[u8]) -> io::Result<Vec<String>> {
    let mut o = 0usize;
    let mut entries = Vec::new();
    let str = |o: &mut usize| -> io::Result<String> {
        let e = tree[*o..].iter().position(|&b| b == 0).map(|p| p + *o).ok_or_else(|| bad("the VPK directory is cut short"))?;
        let s = String::from_utf8_lossy(&tree[*o..e]).into_owned();
        *o = e + 1;
        Ok(s)
    };
    loop {
        let ext = str(&mut o)?;
        if ext.is_empty() {
            break;
        }
        loop {
            let dir = str(&mut o)?;
            if dir.is_empty() {
                break;
            }
            loop {
                let name = str(&mut o)?;
                if name.is_empty() {
                    break;
                }
                let preload = tree.get(o + 4..o + 6).ok_or_else(|| bad("the VPK directory is cut short"))?;
                let preload = u16::from_le_bytes([preload[0], preload[1]]) as usize;
                o += 18 + preload;
                entries.push(format!("{}{}.{}", if dir == " " { String::new() } else { format!("{dir}/") }, name, ext));
            }
        }
    }
    Ok(entries)
}

/// Lists a .vpk file's paths (only its directory tree is read).
pub fn list(file: &Path) -> io::Result<Vec<String>> {
    let mut f = std::fs::File::open(file)?;
    let mut head = [0u8; 28];
    let got = f.read(&mut head)?;
    if got < 12 || u32::from_le_bytes(head[0..4].try_into().unwrap()) != 0x55aa_1234 {
        return Err(bad("not a VPK file"));
    }
    let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
    let tree_size = u32::from_le_bytes(head[8..12].try_into().unwrap()) as usize;
    let header = if version == 2 { 28 } else { 12 };
    let mut tree = vec![0u8; tree_size];
    f.seek(SeekFrom::Start(header))?;
    f.read_exact(&mut tree)?;
    parse_tree(&tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A v2 VPK directory built by hand: two extensions, a root file and a preload.
    fn sample() -> Vec<u8> {
        let mut tree = Vec::new();
        let entry = |tree: &mut Vec<u8>, preload: &[u8]| {
            tree.extend_from_slice(&0u32.to_le_bytes()); // crc
            tree.extend_from_slice(&(preload.len() as u16).to_le_bytes());
            tree.extend_from_slice(&0x7fffu16.to_le_bytes()); // archive index
            tree.extend_from_slice(&0u32.to_le_bytes()); // offset
            tree.extend_from_slice(&0u32.to_le_bytes()); // length
            tree.extend_from_slice(&0xffffu16.to_le_bytes()); // terminator
            tree.extend_from_slice(preload);
        };
        tree.extend_from_slice(b"vmdl_c\0models/heroes_wip/nurse\0nurse\0");
        entry(&mut tree, b"abc");
        tree.extend_from_slice(b"\0\0"); // end of names, end of dirs
        tree.extend_from_slice(b"txt\0 \0readme\0");
        entry(&mut tree, b"");
        tree.extend_from_slice(b"\0\0\0");
        let mut out = Vec::new();
        out.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(&tree);
        out
    }

    #[test]
    fn lists_paths() {
        let b = sample();
        assert_eq!(list_bytes(&b).unwrap(), vec!["models/heroes_wip/nurse/nurse.vmdl_c", "readme.txt"]);
        let dir = std::env::temp_dir().join(format!("huss-vpk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("t_dir.vpk");
        std::fs::write(&f, &b).unwrap();
        assert_eq!(list(&f).unwrap().len(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rejects_other_files() {
        assert!(list_bytes(b"PK\x03\x04............").is_err());
    }
}
