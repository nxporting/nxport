// Message files (.msbt, "MsgStdBn"): a file's messages by label, to be read, changed and written again. Everything but the
// text itself (labels, attributes, styles) is kept as it is in the file. The game's own look-up gives one label's text of a
// file it has loaded: neither a file's labels nor a way to write one.

const MAGIC: &[u8; 8] = b"MsgStdBn";
const HEADER: usize = 0x20;
const SECTION_HEADER: usize = 0x10;
const ALIGN: usize = 0x10;
/// What fills a section up to the next one.
const PAD: u8 = 0xab;
/// The header's text encoding byte.
const UTF16: u8 = 1;
/// The characters that start and end a control tag in a text: (start, group, type, size in bytes, that many bytes) and
/// (end, group, type).
const TAG: u16 = 0xe;
const TAG_END: u16 = 0xf;

struct Section {
    magic: [u8; 4],
    /// The header's bytes after the size.
    rest: [u8; 8],
    data: Vec<u8>,
}

pub struct Msbt {
    header: [u8; HEADER],
    sections: Vec<Section>,
    /// Each message's UTF-16 units, without the 0 that ends it.
    texts: Vec<Vec<u16>>,
}

/// A piece of a message.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// A control tag: its group and type, and its parameters' bytes.
    Tag { group: u16, kind: u16, data: Vec<u8> },
    TagEnd { group: u16, kind: u16 },
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

impl Msbt {
    pub fn read(b: &[u8]) -> Result<Msbt, String> {
        const SHORT: &str = "the file ends too early";
        let header: [u8; HEADER] = b.get(..HEADER).ok_or(SHORT)?.try_into().unwrap();
        if &header[..8] != MAGIC || header[8..10] != [0xff, 0xfe] {
            return Err("not a little-endian message file".to_string());
        }
        if header[0xc] != UTF16 {
            return Err(format!("text encoding {} is not known", header[0xc]));
        }
        let count = u16_at(b, 0xe).unwrap();
        let (mut sections, mut texts, mut at) = (Vec::new(), None, HEADER);
        for _ in 0..count {
            let head = b.get(at..at + SECTION_HEADER).ok_or(SHORT)?;
            let size = u32_at(head, 4).unwrap();
            let data = b.get(at + SECTION_HEADER..at + SECTION_HEADER + size).ok_or(SHORT)?;
            let magic: [u8; 4] = head[..4].try_into().unwrap();
            if &magic == b"TXT2" {
                texts = Some(read_texts(data).ok_or("its texts are not as expected")?);
            }
            sections.push(Section { magic, rest: head[8..].try_into().unwrap(), data: data.to_vec() });
            at = (at + SECTION_HEADER + size).next_multiple_of(ALIGN);
        }
        Ok(Msbt { header, sections, texts: texts.ok_or("it has no texts")? })
    }

    /// The labels, each with its message's index, in the messages' order.
    pub fn labels(&self) -> Vec<(String, usize)> {
        let Some(s) = self.sections.iter().find(|s| &s.magic == b"LBL1") else { return Vec::new() };
        let mut out = read_labels(&s.data).unwrap_or_default();
        out.sort_by_key(|l| l.1);
        out
    }

    pub fn len(&self) -> usize {
        self.texts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    /// The message `index` in pieces.
    pub fn message(&self, index: usize) -> Option<Vec<Piece>> {
        pieces(self.texts.get(index)?)
    }

    /// Makes `to` the message `index`.
    pub fn set_message(&mut self, index: usize, to: &[Piece]) -> Result<(), String> {
        let units = units(to)?;
        *self.texts.get_mut(index).ok_or("no such message")? = units;
        Ok(())
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = self.header.to_vec();
        for s in &self.sections {
            let texts;
            let data = if &s.magic == b"TXT2" {
                texts = write_texts(&self.texts);
                &texts
            } else {
                &s.data
            };
            out.extend_from_slice(&s.magic);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&s.rest);
            out.extend_from_slice(data);
            out.resize(out.len().next_multiple_of(ALIGN), PAD);
        }
        let size = out.len() as u32;
        out[0x12..0x16].copy_from_slice(&size.to_le_bytes());
        out
    }
}

/// TXT2: a count, the texts' offsets, the texts, each to the next one's start.
fn read_texts(d: &[u8]) -> Option<Vec<Vec<u16>>> {
    let count = u32_at(d, 0)?;
    let starts = (0..count).map(|i| u32_at(d, 4 + i * 4)).collect::<Option<Vec<_>>>()?;
    let ends = starts.iter().copied().skip(1).chain([d.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&from, to)| {
            let mut units: Vec<u16> = d.get(from..to)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            (units.pop()? == 0).then_some(units)
        })
        .collect()
}

fn write_texts(texts: &[Vec<u16>]) -> Vec<u8> {
    let mut out = (texts.len() as u32).to_le_bytes().to_vec();
    let mut at = 4 + texts.len() * 4;
    for t in texts {
        out.extend_from_slice(&(at as u32).to_le_bytes());
        at += (t.len() + 1) * 2;
    }
    for t in texts {
        out.extend(t.iter().chain([&0]).flat_map(|u| u.to_le_bytes()));
    }
    out
}

/// LBL1: a hash table's buckets (count, offset), each label a length, its characters and its message's index.
fn read_labels(d: &[u8]) -> Option<Vec<(String, usize)>> {
    let mut out = Vec::new();
    for bucket in 0..u32_at(d, 0)? {
        let (count, mut at) = (u32_at(d, 4 + bucket * 8)?, u32_at(d, 8 + bucket * 8)?);
        for _ in 0..count {
            let len = *d.get(at)? as usize;
            let name = String::from_utf8_lossy(d.get(at + 1..at + 1 + len)?).into_owned();
            out.push((name, u32_at(d, at + 1 + len)?));
            at += len + 5;
        }
    }
    Some(out)
}

fn pieces(units: &[u16]) -> Option<Vec<Piece>> {
    fn flush(text: &mut Vec<u16>, out: &mut Vec<Piece>) -> Option<()> {
        if !text.is_empty() {
            out.push(Piece::Text(String::from_utf16(text).ok()?));
            text.clear();
        }
        Some(())
    }
    let (mut out, mut text, mut i) = (Vec::new(), Vec::new(), 0);
    while i < units.len() {
        match units[i] {
            TAG => {
                flush(&mut text, &mut out)?;
                let (group, kind, size) = (*units.get(i + 1)?, *units.get(i + 2)?, *units.get(i + 3)? as usize);
                if size % 2 != 0 {
                    return None;
                }
                let data = units.get(i + 4..i + 4 + size / 2)?.iter().flat_map(|u| u.to_le_bytes()).collect();
                out.push(Piece::Tag { group, kind, data });
                i += 4 + size / 2;
            }
            TAG_END => {
                flush(&mut text, &mut out)?;
                out.push(Piece::TagEnd { group: *units.get(i + 1)?, kind: *units.get(i + 2)? });
                i += 3;
            }
            u => {
                text.push(u);
                i += 1;
            }
        }
    }
    flush(&mut text, &mut out)?;
    Some(out)
}

fn units(pieces: &[Piece]) -> Result<Vec<u16>, String> {
    let mut out = Vec::new();
    for p in pieces {
        match p {
            Piece::Text(t) => {
                let from = out.len();
                out.extend(t.encode_utf16());
                if out[from..].iter().any(|u| [0, TAG, TAG_END].contains(u)) {
                    return Err("the text has a control character".to_string());
                }
            }
            Piece::Tag { group, kind, data } => {
                let size = u16::try_from(data.len()).ok().filter(|s| s % 2 == 0).ok_or("a tag's data has no size a file can hold")?;
                out.extend([TAG, *group, *kind, size]);
                out.extend(data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])));
            }
            Piece::TagEnd { group, kind } => out.extend([TAG_END, *group, *kind]),
        }
    }
    Ok(out)
}

/// A message as text to edit: a tag as `<group:type data>` with its data in hexadecimal, an end tag as `</group:type>`, and
/// a `<` or `\\` of the text itself after a `\\`.
pub fn to_edit(pieces: &[Piece]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for p in pieces {
        match p {
            Piece::Text(t) => out.push_str(&t.replace('\\', "\\\\").replace('<', "\\<")),
            Piece::Tag { group, kind, data } => {
                let _ = write!(out, "<{group}:{kind}{}", if data.is_empty() { "" } else { " " });
                data.iter().for_each(|b| {
                    let _ = write!(out, "{b:02x}");
                });
                out.push('>');
            }
            Piece::TagEnd { group, kind } => {
                let _ = write!(out, "</{group}:{kind}>");
            }
        }
    }
    out
}

/// The message `to_edit` text stands for.
pub fn from_edit(text: &str) -> Result<Vec<Piece>, String> {
    fn tag(inside: &str) -> Option<Piece> {
        let (end, inside) = inside.strip_prefix('/').map_or((false, inside), |i| (true, i));
        let (name, data) = inside.split_once(' ').unwrap_or((inside, ""));
        let (group, kind) = name.split_once(':')?;
        let (group, kind) = (group.parse().ok()?, kind.parse().ok()?);
        if end {
            return data.is_empty().then_some(Piece::TagEnd { group, kind });
        }
        // Whole UTF-16 units.
        if data.len() % 4 != 0 || !data.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let data = (0..data.len()).step_by(2).map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap()).collect();
        Some(Piece::Tag { group, kind, data })
    }
    let (mut out, mut plain, mut rest) = (Vec::new(), String::new(), text);
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\\' => {
                let next = rest.chars().next().ok_or("a \\ at the end stands for nothing")?;
                plain.push(next);
                rest = &rest[next.len_utf8()..];
            }
            '<' => {
                let (inside, after) = rest.split_once('>').ok_or("a tag has no end (write \\< for the character)")?;
                if !plain.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut plain)));
                }
                out.push(tag(inside).ok_or_else(|| format!("<{inside}> is no tag (write \\< for the character)"))?);
                rest = after;
            }
            c => plain.push(c),
        }
    }
    if !plain.is_empty() {
        out.push(Piece::Text(plain));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(magic: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut s = magic.to_vec();
        s.extend((data.len() as u32).to_le_bytes());
        s.extend([0; 8]);
        s.extend(data);
        s.resize(s.len().next_multiple_of(ALIGN), PAD);
        s
    }

    fn file() -> Vec<u8> {
        // One bucket with two labels, in another order than the messages.
        let mut labels = [1u32, 2, 12].map(u32::to_le_bytes).concat();
        for (name, index) in [("Second", 1u32), ("First", 0)] {
            labels.push(name.len() as u8);
            labels.extend(name.bytes());
            labels.extend(index.to_le_bytes());
        }
        let texts = write_texts(&["Hello".encode_utf16().collect(), vec![TAG, 2, 3, 4, 0x1122, 0x3344, b'a' as u16, TAG_END, 2, 3]]);
        let mut b = MAGIC.to_vec();
        b.extend([0xff, 0xfe, 0, 0, UTF16, 3, 2, 0]);
        b.resize(HEADER, 0);
        b.extend(section(b"LBL1", &labels));
        b.extend(section(b"TXT2", &texts));
        let size = b.len() as u32;
        b[0x12..0x16].copy_from_slice(&size.to_le_bytes());
        b
    }

    #[test]
    fn written_as_read() {
        assert_eq!(Msbt::read(&file()).unwrap().write(), file());
    }

    #[test]
    fn labels_and_pieces() {
        let m = Msbt::read(&file()).unwrap();
        assert_eq!(m.labels(), vec![("First".to_string(), 0), ("Second".to_string(), 1)]);
        let tagged = vec![Piece::Tag { group: 2, kind: 3, data: vec![0x22, 0x11, 0x44, 0x33] }, Piece::Text("a".to_string()), Piece::TagEnd { group: 2, kind: 3 }];
        assert_eq!(m.message(1), Some(tagged));
    }

    #[test]
    fn a_changed_message_leaves_the_others() {
        let mut m = Msbt::read(&file()).unwrap();
        let other = m.message(1);
        m.set_message(0, &[Piece::Text("A longer text".to_string())]).unwrap();
        let again = Msbt::read(&m.write()).unwrap();
        assert_eq!(again.message(0), Some(vec![Piece::Text("A longer text".to_string())]));
        assert_eq!((again.message(1), again.labels()), (other, m.labels()));
        assert!(m.set_message(0, &[Piece::Text("\u{e}".to_string())]).is_err());
    }

    #[test]
    fn edited_as_text() {
        let m = vec![
            Piece::Text("a < b \\ ".to_string()),
            Piece::Tag { group: 2, kind: 3, data: vec![0x22, 0x11] },
            Piece::Text("x".to_string()),
            Piece::TagEnd { group: 2, kind: 3 },
            Piece::Tag { group: 0, kind: 4, data: vec![] },
        ];
        assert_eq!(to_edit(&m), "a \\< b \\\\ <2:3 2211>x</2:3><0:4>");
        assert_eq!(from_edit(&to_edit(&m)), Ok(m));
        for wrong in ["<", "<2>", "<2:3 1>", "<2:3 zzzz>", "\\"] {
            assert!(from_edit(wrong).is_err(), "{wrong}");
        }
    }
}
