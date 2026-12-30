// ZsDic (Pack/ZsDic.pack): the zstd dictionaries the resource system reads its files with. A compressed file names the
// dictionary it needs by number, or none, and each dictionary carries its number. Here to read the game's files as shipped,
// whatever mods put in their place (the game's own load gives a mod's file), and to compress changed files as it ships them.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use zstd::zstd_safe::{get_dict_id_from_dict, get_dict_id_from_frame};

use crate::horizon::fs::mod_writer::game_path;
use crate::profile::libs::sead::resource::archive_writer;

/// The level the editor compresses at. The game decompresses any level.
const LEVEL: i32 = 16;

const PACK: &str = "Pack/ZsDic.pack.zs";

type R<T> = Result<T, String>;

struct Dictionary {
    /// The ending of the files it is for ("pack"), "zs" for those with no dictionary of their own.
    files: String,
    data: Vec<u8>,
}

/// The dictionaries of the game whose RomFS is at `romfs`; none in a game without them.
pub struct ZsDic {
    romfs: PathBuf,
    dictionaries: Vec<Dictionary>,
}

impl ZsDic {
    /// Those of the running game.
    pub fn instance() -> R<Arc<ZsDic>> {
        Self::of(crate::game::romfs())
    }

    pub fn of(romfs: &Path) -> R<Arc<ZsDic>> {
        static LAST: Mutex<Option<Arc<ZsDic>>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap();
        if let Some(read) = last.as_ref().filter(|z| z.romfs == romfs) {
            return Ok(read.clone());
        }
        let mut read = ZsDic { romfs: romfs.to_path_buf(), dictionaries: Vec::new() };
        if let Some(pack) = read.shipped(PACK)? {
            for file in archive_writer::read(&pack)?.0 {
                let files = file.name.strip_suffix(".zsdic").ok_or_else(|| format!("{PACK}: {} is no dictionary", file.name))?.to_string();
                read.dictionaries.push(Dictionary { files, data: file.data });
            }
        }
        Ok(last.insert(Arc::new(read)).clone())
    }

    /// The game's file `path` (RomFS path, ".zs" or not) as shipped, not compressed. None: it has none of that name.
    pub fn shipped(&self, path: &str) -> R<Option<Vec<u8>>> {
        let path = game_path(path);
        match read(&self.romfs.join(format!("{path}.zs")))? {
            Some(file) => self.decompress(&file).map(Some).map_err(|e| format!("{path}.zs: {e}")),
            None => read(&self.romfs.join(path)),
        }
    }

    /// `file` (a ".zs") decompressed.
    pub fn decompress(&self, file: &[u8]) -> R<Vec<u8>> {
        let error = |e: std::io::Error| format!("zstd decompress: {e}");
        let mut out = Vec::new();
        let mut from = zstd::stream::Decoder::with_dictionary(file, self.named_by(file)?).map_err(error)?;
        std::io::Read::read_to_end(&mut from, &mut out).map_err(error)?;
        Ok(out)
    }

    /// `data` compressed as the game ships its file `path` (".zs" or not), or files of its ending if it has none of that name.
    pub fn compress(&self, path: &str, data: &[u8]) -> R<Vec<u8>> {
        let path = game_path(path);
        let dictionary = match read(&self.romfs.join(format!("{path}.zs")))? {
            Some(shipped) => self.named_by(&shipped)?,
            None => self.for_ending(path),
        };
        let error = |e: std::io::Error| format!("zstd compress: {e}");
        zstd::bulk::Compressor::with_dictionary(LEVEL, dictionary).and_then(|mut c| c.compress(data)).map_err(error)
    }

    /// The dictionary the compressed `file` names, empty for none.
    fn named_by(&self, file: &[u8]) -> R<&[u8]> {
        let Some(number) = get_dict_id_from_frame(file) else { return Ok(&[]) };
        let named = self.dictionaries.iter().find(|d| get_dict_id_from_dict(&d.data) == Some(number));
        named.map(|d| &d.data[..]).ok_or_else(|| format!("the game has no dictionary {number}"))
    }

    fn for_ending(&self, path: &str) -> &[u8] {
        let of = |files: &str| self.dictionaries.iter().find(|d| d.files == files);
        let own = self.dictionaries.iter().find(|d| path.strip_suffix(&d.files).is_some_and(|p| p.ends_with('.')));
        own.or_else(|| of("zs")).map_or(&[], |d| &d.data)
    }
}

/// A file on disk, None if there is none.
fn read(path: &Path) -> R<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dictionary as zstd makes them, with `number`.
    fn dictionary(files: &str, number: u32) -> Dictionary {
        let samples: Vec<Vec<u8>> = (0..400u32).map(|i| format!("{files} entry {i} of {} with some text {}", i * 7, i % 13).into_bytes()).collect();
        let mut data = zstd::dict::from_samples(&samples, 4096).expect("a dictionary");
        data[4..8].copy_from_slice(&number.to_le_bytes());
        Dictionary { files: files.to_string(), data }
    }

    fn number_of(file: &[u8]) -> u32 {
        get_dict_id_from_frame(file).map_or(0, |n| n.get())
    }

    #[test]
    fn a_file_is_compressed_as_the_one_it_replaces() {
        let romfs = std::env::temp_dir().join(format!("zs_dic_{}", std::process::id()));
        std::fs::create_dir_all(romfs.join("A")).unwrap();
        let zs = ZsDic { romfs: romfs.clone(), dictionaries: vec![dictionary("zs", 1), dictionary("bcett.byml", 2), dictionary("pack", 3)] };
        let data = b"an entry of some text with some text".repeat(20);

        // Of its ending where the game has no such file.
        for (path, number) in [("A/x.bcett.byml", 2), ("A/x.byml.zs", 1), ("A/x.pack", 3), ("A/xpack", 1)] {
            let z = zs.compress(path, &data).unwrap();
            assert_eq!((number_of(&z), zs.decompress(&z).unwrap() == data), (number, true), "{path}");
        }
        // As the game's own where it has: without a dictionary here.
        std::fs::write(romfs.join("A/plain.ta.zs"), zstd::bulk::compress(b"as shipped", 1).unwrap()).unwrap();
        assert_eq!(number_of(&zs.compress("A/plain.ta", &data).unwrap()), 0);
        assert_eq!(zs.shipped("A/plain.ta.zs").unwrap().unwrap(), b"as shipped");
        assert_eq!(zs.shipped("A/plain.ta").unwrap().unwrap(), b"as shipped");
        std::fs::write(romfs.join("A/loose.txtg"), b"loose").unwrap();
        assert_eq!(zs.shipped("A/loose.txtg").unwrap().unwrap(), b"loose");
        assert_eq!(zs.shipped("A/none").unwrap(), None);
        std::fs::remove_dir_all(&romfs).unwrap();
    }

    #[test]
    fn an_unknown_dictionary_is_an_error() {
        let zs = ZsDic { romfs: PathBuf::new(), dictionaries: vec![dictionary("pack", 3)] };
        let with = ZsDic { romfs: PathBuf::new(), dictionaries: vec![dictionary("pack", 9)] };
        assert!(zs.decompress(&with.compress("a.pack", b"text text text").unwrap()).is_err());
    }
}
