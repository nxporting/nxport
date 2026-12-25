// SARC archives (what sead::SharcArchiveRes reads), read on the host: the files' paths and where their bytes are.

/// The files of `archive` (little-endian SARC): each path with its bytes' range in `archive`. Files without a name are
/// left out.
pub fn files(archive: &[u8]) -> Result<Vec<(String, std::ops::Range<usize>)>, String> {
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
    let data = u32_at(0xc)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let node = nodes + i * 0x10;
        let attributes = u32_at(node + 4)?;
        if attributes >> 24 == 0 {
            continue;
        }
        let at = names + (attributes & 0xff_ffff) as usize * 4;
        let rest = archive.get(at..).ok_or("SARC name out of range")?;
        let name = &rest[..rest.iter().position(|&c| c == 0).ok_or("SARC name unterminated")?];
        let (start, end) = (data + u32_at(node + 8)? as usize, data + u32_at(node + 12)? as usize);
        if end < start || end > archive.len() {
            return Err("SARC file out of range".into());
        }
        out.push((String::from_utf8_lossy(name).into_owned(), start..end));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SARC of `files` (path, bytes), in order, names 4-aligned.
    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (fat, nodes) = (0x14usize, 0x20usize);
        let fnt = nodes + files.len() * 0x10;
        let mut names = Vec::new();
        let mut offsets = Vec::new();
        for (n, _) in files {
            offsets.push(names.len() / 4);
            names.extend_from_slice(n.as_bytes());
            names.push(0);
            names.resize(names.len().next_multiple_of(4), 0);
        }
        let data = (fnt + 8 + names.len()).next_multiple_of(0x10);
        let mut a = vec![0u8; data];
        a[0..4].copy_from_slice(b"SARC");
        a[4..6].copy_from_slice(&(fat as u16).to_le_bytes());
        a[6..8].copy_from_slice(&0xfeffu16.to_le_bytes());
        a[0xc..0x10].copy_from_slice(&(data as u32).to_le_bytes());
        a[fat..fat + 4].copy_from_slice(b"SFAT");
        a[fat + 4..fat + 6].copy_from_slice(&0xcu16.to_le_bytes());
        a[fat + 6..fat + 8].copy_from_slice(&(files.len() as u16).to_le_bytes());
        let mut at = 0u32;
        for (i, (_, bytes)) in files.iter().enumerate() {
            let node = nodes + i * 0x10;
            a[node + 4..node + 8].copy_from_slice(&((1u32 << 24) | offsets[i] as u32).to_le_bytes());
            a[node + 8..node + 12].copy_from_slice(&at.to_le_bytes());
            a[node + 12..node + 16].copy_from_slice(&(at + bytes.len() as u32).to_le_bytes());
            at += bytes.len() as u32;
        }
        a[fnt..fnt + 4].copy_from_slice(b"SFNT");
        a[fnt + 4..fnt + 6].copy_from_slice(&8u16.to_le_bytes());
        a[fnt + 8..fnt + 8 + names.len()].copy_from_slice(&names);
        for (_, bytes) in files {
            a.extend_from_slice(bytes);
        }
        a
    }

    #[test]
    fn paths_and_bytes() {
        let a = archive(&[("Actor/A.bgyml", b"one"), ("Component/B/C.bgyml", b"second")]);
        let f = files(&a).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[1].0, "Component/B/C.bgyml");
        assert_eq!(&a[f[1].1.clone()], b"second");
        assert!(files(b"nope").is_err());
    }
}
