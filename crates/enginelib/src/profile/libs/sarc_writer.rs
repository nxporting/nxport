// SARC archives (what sead::SharcArchiveRes reads) written again with one file changed. The games only read archives; the
// editor saves a map file that lives in one. The header, the file table and the name table stay as they are (names and
// their hashes do not change); the files' data is laid out again in its order, each file at least as aligned as it was.

/// `archive` (little-endian SARC) with the file `path` holding `data`.
pub fn with_file(archive: &[u8], path: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let u16_at = |o: usize| archive.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("SARC truncated");
    let u32_at = |o: usize| archive.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or("SARC truncated");
    if archive.get(0..4) != Some(b"SARC") || u16_at(6)? != 0xfeff {
        return Err("not a little-endian SARC".into());
    }
    let fat = u16_at(4)? as usize;
    if archive.get(fat..fat + 4) != Some(b"SFAT") {
        return Err("SARC without SFAT".into());
    }
    let count = u16_at(fat + 6)? as usize;
    let nodes = fat + u16_at(fat + 4)? as usize;
    let fnt = nodes + count * 0x10;
    if archive.get(fnt..fnt + 4) != Some(b"SFNT") {
        return Err("SARC without SFNT".into());
    }
    let names = fnt + u16_at(fnt + 4)? as usize;
    let data_offset = u32_at(0xc)? as usize;
    let name_of = |i: usize| -> Result<Option<&[u8]>, String> {
        let attributes = u32_at(nodes + i * 0x10 + 4)?;
        if attributes >> 24 == 0 {
            return Ok(None);
        }
        let at = names + (attributes & 0xff_ffff) as usize * 4;
        let rest = archive.get(at..).ok_or("SARC name out of range")?;
        Ok(Some(&rest[..rest.iter().position(|&c| c == 0).ok_or("SARC name unterminated")?]))
    };
    let mut files = Vec::with_capacity(count);
    let mut found = false;
    for i in 0..count {
        let (start, end) = (u32_at(nodes + i * 0x10 + 8)? as usize, u32_at(nodes + i * 0x10 + 12)? as usize);
        let bytes = archive.get(data_offset + start..data_offset + end).ok_or("SARC file out of range")?;
        let is_it = name_of(i)? == Some(path.as_bytes());
        found |= is_it;
        files.push((i, start, if is_it { data } else { bytes }));
    }
    if !found {
        return Err(format!("{path} is not in the archive"));
    }
    files.sort_by_key(|&(_, start, _)| start);
    let mut out = archive[..data_offset].to_vec();
    for (i, start, bytes) in files {
        // As aligned as it was in the archive: the lowest set bit of where it was.
        let was = data_offset + start;
        let align = if was == 0 { 1 } else { 1 << was.trailing_zeros() };
        out.resize(out.len().next_multiple_of(align), 0);
        let new_start = (out.len() - data_offset) as u32;
        out.extend_from_slice(bytes);
        let node = nodes + i * 0x10;
        out[node + 8..node + 12].copy_from_slice(&new_start.to_le_bytes());
        out[node + 12..node + 16].copy_from_slice(&(new_start + bytes.len() as u32).to_le_bytes());
    }
    let size = out.len() as u32;
    out[8..12].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

/// A file of an archive: its name, its bytes and the alignment its data had (a power of two).
pub struct File {
    pub name: String,
    pub data: Vec<u8>,
    pub align: usize,
}

/// The file `path` of `archive`, if it has one of that name.
pub fn file(archive: &[u8], path: &str) -> Result<Option<Vec<u8>>, String> {
    Ok(read(archive)?.0.into_iter().find(|f| f.name == path).map(|f| f.data))
}

/// The files of a little-endian SARC, and the alignment of its data block.
pub fn read(archive: &[u8]) -> Result<(Vec<File>, usize), String> {
    let u16_at = |o: usize| archive.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or("SARC truncated");
    let u32_at = |o: usize| archive.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or("SARC truncated");
    if archive.get(0..4) != Some(b"SARC") || u16_at(6)? != 0xfeff {
        return Err("not a little-endian SARC".into());
    }
    let fat = u16_at(4)? as usize;
    if archive.get(fat..fat + 4) != Some(b"SFAT") {
        return Err("SARC without SFAT".into());
    }
    let count = u16_at(fat + 6)? as usize;
    let nodes = fat + u16_at(fat + 4)? as usize;
    let fnt = nodes + count * 0x10;
    if archive.get(fnt..fnt + 4) != Some(b"SFNT") {
        return Err("SARC without SFNT".into());
    }
    let names = fnt + u16_at(fnt + 4)? as usize;
    let data_offset = u32_at(0xc)? as usize;
    let mut files = Vec::with_capacity(count);
    for i in 0..count {
        let node = nodes + i * 0x10;
        let attributes = u32_at(node + 4)?;
        if attributes >> 24 == 0 {
            return Err("SARC file without a name".into());
        }
        let at = names + (attributes & 0xff_ffff) as usize * 4;
        let rest = archive.get(at..).ok_or("SARC name out of range")?;
        let name = rest.iter().position(|&c| c == 0).ok_or("SARC name unterminated")?;
        let (start, end) = (u32_at(node + 8)? as usize, u32_at(node + 12)? as usize);
        let data = archive.get(data_offset + start..data_offset + end).ok_or("SARC file out of range")?.to_vec();
        let was = data_offset + start;
        let align = if was == 0 { 1 } else { 1 << was.trailing_zeros().min(12) };
        files.push(File { name: String::from_utf8(rest[..name].to_vec()).map_err(|_| "SARC name is not text")?, data, align });
    }
    let data_align = if data_offset == 0 { 1 } else { 1 << data_offset.trailing_zeros().min(12) };
    Ok((files, data_align))
}

/// The hash a SARC sorts its file table by.
fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0u32, |h, c| h.wrapping_mul(0x65).wrapping_add(c as u32))
}

/// A little-endian SARC of `files`, the table in hash order as the game's archives are, the data block at `data_align`.
pub fn write(files: &[File], data_align: usize) -> Vec<u8> {
    let mut order: Vec<&File> = files.iter().collect();
    order.sort_by_key(|f| (name_hash(&f.name), f.name.as_str()));
    let count = order.len();
    let mut names = Vec::new();
    let mut name_at = Vec::with_capacity(count);
    for f in &order {
        name_at.push(names.len() / 4);
        names.extend_from_slice(f.name.as_bytes());
        names.push(0);
        names.resize(names.len().next_multiple_of(4), 0);
    }
    let fnt = 0x14 + 0xc + count * 0x10;
    let data_offset = (fnt + 8 + names.len()).next_multiple_of(data_align.max(1));
    let mut out = vec![0u8; data_offset];
    out[0..4].copy_from_slice(b"SARC");
    out[4..6].copy_from_slice(&0x14u16.to_le_bytes());
    out[6..8].copy_from_slice(&0xfeffu16.to_le_bytes());
    out[12..16].copy_from_slice(&(data_offset as u32).to_le_bytes());
    out[16..18].copy_from_slice(&0x100u16.to_le_bytes());
    out[0x14..0x18].copy_from_slice(b"SFAT");
    out[0x18..0x1a].copy_from_slice(&0xcu16.to_le_bytes());
    out[0x1a..0x1c].copy_from_slice(&(count as u16).to_le_bytes());
    out[0x1c..0x20].copy_from_slice(&0x65u32.to_le_bytes());
    out[fnt..fnt + 4].copy_from_slice(b"SFNT");
    out[fnt + 4..fnt + 6].copy_from_slice(&8u16.to_le_bytes());
    out[fnt + 8..fnt + 8 + names.len()].copy_from_slice(&names);
    for (i, f) in order.iter().enumerate() {
        out.resize(data_offset + (out.len() - data_offset).next_multiple_of(f.align.max(1)), 0);
        let start = (out.len() - data_offset) as u32;
        out.extend_from_slice(&f.data);
        let node = 0x20 + i * 0x10;
        out[node..node + 4].copy_from_slice(&name_hash(&f.name).to_le_bytes());
        out[node + 4..node + 8].copy_from_slice(&(0x0100_0000 | name_at[i] as u32).to_le_bytes());
        out[node + 8..node + 12].copy_from_slice(&start.to_le_bytes());
        out[node + 12..node + 16].copy_from_slice(&(start + f.data.len() as u32).to_le_bytes());
    }
    let size = out.len() as u32;
    out[8..12].copy_from_slice(&size.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SARC of `files` (name, data, offset in the data block), with nodes in the order given.
    fn archive(files: &[(&str, &[u8], usize)]) -> Vec<u8> {
        let count = files.len();
        let mut names = Vec::new();
        let mut name_at = Vec::new();
        for (name, _, _) in files {
            name_at.push(names.len() / 4);
            names.extend_from_slice(name.as_bytes());
            names.push(0);
            names.resize(names.len().next_multiple_of(4), 0);
        }
        let fnt = 0x14 + 0xc + count * 0x10;
        let data_offset = (fnt + 8 + names.len()).next_multiple_of(0x100);
        let end = files.iter().map(|(_, d, at)| at + d.len()).max().unwrap();
        let mut out = vec![0u8; data_offset + end];
        out[0..4].copy_from_slice(b"SARC");
        out[4..6].copy_from_slice(&0x14u16.to_le_bytes());
        out[6..8].copy_from_slice(&0xfeffu16.to_le_bytes());
        let size = out.len() as u32;
        out[8..12].copy_from_slice(&size.to_le_bytes());
        out[12..16].copy_from_slice(&(data_offset as u32).to_le_bytes());
        out[16..18].copy_from_slice(&0x100u16.to_le_bytes());
        out[0x14..0x18].copy_from_slice(b"SFAT");
        out[0x18..0x1a].copy_from_slice(&0xcu16.to_le_bytes());
        out[0x1a..0x1c].copy_from_slice(&(count as u16).to_le_bytes());
        out[0x1c..0x20].copy_from_slice(&0x65u32.to_le_bytes());
        for (i, (_, data, at)) in files.iter().enumerate() {
            let node = 0x20 + i * 0x10;
            out[node + 4..node + 8].copy_from_slice(&(0x0100_0000 | name_at[i] as u32).to_le_bytes());
            out[node + 8..node + 12].copy_from_slice(&(*at as u32).to_le_bytes());
            out[node + 12..node + 16].copy_from_slice(&((at + data.len()) as u32).to_le_bytes());
            out[data_offset + at..data_offset + at + data.len()].copy_from_slice(data);
        }
        out[fnt..fnt + 4].copy_from_slice(b"SFNT");
        out[fnt + 4..fnt + 6].copy_from_slice(&8u16.to_le_bytes());
        out[fnt + 8..fnt + 8 + names.len()].copy_from_slice(&names);
        out
    }

    /// The files of an archive: name, data, absolute offset.
    fn files(a: &[u8]) -> Vec<(String, Vec<u8>, usize)> {
        let r16 = |o: usize| u16::from_le_bytes([a[o], a[o + 1]]) as usize;
        let r32 = |o: usize| u32::from_le_bytes(a[o..o + 4].try_into().unwrap()) as usize;
        let (count, data) = (r16(0x1a), r32(0xc));
        let names = 0x20 + count * 0x10 + 8;
        (0..count)
            .map(|i| {
                let node = 0x20 + i * 0x10;
                let at = names + (r32(node + 4) & 0xff_ffff) * 4;
                let end = a[at..].iter().position(|&c| c == 0).unwrap();
                let (s, e) = (r32(node + 8), r32(node + 12));
                (String::from_utf8(a[at..at + end].to_vec()).unwrap(), a[data + s..data + e].to_vec(), data + s)
            })
            .collect()
    }

    #[test]
    fn a_file_is_replaced_and_the_others_keep_their_bytes_and_alignment() {
        let a = archive(&[("b/second.bfres", &[2; 0x40], 0x1000), ("a/first.byml", &[1; 10], 0), ("c/third", &[3; 5], 0x1040)]);
        let b = with_file(&a, "a/first.byml", &[9; 0x1234]).unwrap();
        let (before, after) = (files(&a), files(&b));
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()) as usize, b.len());
        for ((name, data, at), (name2, data2, at2)) in before.iter().zip(&after) {
            assert_eq!(name, name2);
            if name == "a/first.byml" {
                assert_eq!(data2, &vec![9; 0x1234]);
            } else {
                assert_eq!(data, data2);
            }
            assert!(at2.trailing_zeros() >= at.trailing_zeros(), "{name} at {at:#x} -> {at2:#x}");
        }
        assert!(with_file(&a, "missing", &[]).is_err());
    }
}
