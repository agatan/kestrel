//! Byte offset → (line, column) with Java-compatible (UTF-16) 1-based columns.

pub struct LineIndex {
    /// Byte offset of each line start.
    starts: Vec<u32>,
}

impl LineIndex {
    pub fn new(text: &str) -> LineIndex {
        let mut starts = vec![0u32];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i as u32 + 1);
            }
        }
        LineIndex { starts }
    }

    /// 1-based line and 1-based UTF-16 column.
    pub fn line_col(&self, text: &str, offset: u32) -> (u32, u32) {
        let line = match self.starts.binary_search(&offset) {
            Ok(l) => l,
            Err(l) => l - 1,
        };
        let line_start = self.starts[line] as usize;
        let seg = &text[line_start..offset as usize];
        let col = if seg.is_ascii() { seg.len() } else { seg.encode_utf16().count() };
        (line as u32 + 1, col as u32 + 1)
    }

    /// UTF-16 offset (PSI `TextRange` offsets) of a byte offset.
    pub fn utf16_offset(&self, text: &str, offset: u32) -> u32 {
        let seg = &text[..offset as usize];
        if seg.is_ascii() {
            offset
        } else {
            seg.encode_utf16().count() as u32
        }
    }
}
