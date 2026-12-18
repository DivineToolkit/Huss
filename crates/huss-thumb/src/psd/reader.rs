//! Big-endian byte reading for PSD files (the parts of ag-psd's psdReader.js the templates need).

pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

pub type R<T> = Result<T, String>;

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    fn need(&self, n: usize) -> R<()> {
        if self.pos.checked_add(n).is_none_or(|e| e > self.data.len()) {
            Err(format!("PSD: read of {n} bytes past the end at 0x{:x}", self.pos))
        } else {
            Ok(())
        }
    }
    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        self.need(n)?;
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub fn skip(&mut self, n: usize) {
        self.pos += n;
    }
    pub fn u8(&mut self) -> R<u8> {
        Ok(self.bytes(1)?[0])
    }
    pub fn peek_u8(&self) -> R<u8> {
        self.data.get(self.pos).copied().ok_or_else(|| "PSD: unexpected end".to_string())
    }
    pub fn u16(&mut self) -> R<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    pub fn i16(&mut self) -> R<i16> {
        Ok(self.u16()? as i16)
    }
    pub fn u32(&mut self) -> R<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i32(&mut self) -> R<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn i32_le(&mut self) -> R<i32> {
        let b = self.bytes(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn f64(&mut self) -> R<f64> {
        let b = self.bytes(8)?;
        Ok(f64::from_be_bytes(b.try_into().unwrap()))
    }
    /// Bytes as a JS string of char codes (latin-1).
    pub fn latin1(&mut self, n: usize) -> R<String> {
        Ok(self.bytes(n)?.iter().map(|&b| b as char).collect())
    }
    pub fn sig(&mut self) -> R<String> {
        self.latin1(4)
    }
    pub fn sig_at(&self, at: usize) -> Option<&'a [u8]> {
        self.data.get(at..at + 4)
    }
    pub fn pascal(&mut self, pad_to: usize) -> R<String> {
        let mut len = self.u8()? as usize;
        let text = if len > 0 { self.latin1(len)? } else { String::new() };
        len += 1;
        while len % pad_to != 0 {
            self.pos += 1;
            len += 1;
        }
        Ok(text)
    }
    /// UTF-16 BE of `n` code units, one trailing NUL removed.
    pub fn utf16(&mut self, n: usize, le: bool) -> R<String> {
        if n == 0 {
            return Ok(String::new());
        }
        let b = self.bytes(n * 2)?;
        let mut units: Vec<u16> = b.chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        if units.last() == Some(&0) {
            units.pop();
        }
        Ok(String::from_utf16_lossy(&units))
    }
    pub fn unicode(&mut self) -> R<String> {
        let n = self.u32()? as usize;
        self.utf16(n, false)
    }
    /// A section with a u32 (or u64) length; `f` reads inside it and the reader ends at its (rounded) end.
    pub fn section<T>(&mut self, round: usize, eight: bool, skip_empty: bool, f: impl FnOnce(&mut Self, usize) -> R<T>) -> R<Option<T>> {
        let mut length = self.u32()? as usize;
        if eight {
            if length != 0 {
                return Err("PSD: sizes over 4 GB are not supported".into());
            }
            length = self.u32()? as usize;
        }
        if length == 0 && skip_empty {
            return Ok(None);
        }
        let end = self.pos + length;
        if end > self.data.len() {
            return Err("PSD: section exceeds the file".into());
        }
        let r = f(self, end)?;
        let mut end = end;
        let mut l = length;
        while l % round != 0 {
            l += 1;
            end += 1;
        }
        self.pos = end;
        Ok(Some(r))
    }
}
