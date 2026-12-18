//! LZ4 block decoding (the raw block format, no frame header), used by binary KV3 and texture mips.

/// Decodes one LZ4 block from `src`, appending to `out`. Matches may reach back into what `out` held before
/// (chained blocks share their history that way). Stops after `max` new bytes or at the end of the input.
pub fn decode_append(src: &[u8], out: &mut Vec<u8>, max: usize) -> Result<usize, String> {
    let start = out.len();
    let limit = start + max;
    let mut i = 0usize;
    let err = || "damaged LZ4 data".to_string();
    while i < src.len() {
        let token = src[i];
        i += 1;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            loop {
                let b = *src.get(i).ok_or_else(err)?;
                i += 1;
                lit += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        let lits = src.get(i..i + lit).ok_or_else(err)?;
        if out.len() + lit > limit {
            return Err(err());
        }
        out.extend_from_slice(lits);
        i += lit;
        if i >= src.len() {
            break; // the last sequence has literals only
        }
        let off = u16::from_le_bytes([src[i], *src.get(i + 1).ok_or_else(err)?]) as usize;
        i += 2;
        let mut len = (token & 15) as usize;
        if len == 15 {
            loop {
                let b = *src.get(i).ok_or_else(err)?;
                i += 1;
                len += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        len += 4;
        if off == 0 || off > out.len() || out.len() + len > limit {
            return Err(err());
        }
        let from = out.len() - off;
        if off >= len {
            out.extend_from_within(from..from + len);
        } else {
            for k in 0..len {
                let b = out[from + k];
                out.push(b);
            }
        }
    }
    Ok(out.len() - start)
}

/// Decodes a whole block of known size.
pub fn decode(src: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(size);
    decode_append(src, &mut out, size)?;
    if out.len() != size {
        return Err(format!("LZ4 gave {} bytes, expected {size}", out.len()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_and_overlapping_match() {
        // "abc" then a match of 6 at offset 3 -> "abcabcabc"
        let block = [0x32, b'a', b'b', b'c', 3, 0];
        assert_eq!(decode(&block, 9).unwrap(), b"abcabcabc");
    }
}
