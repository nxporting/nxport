// A value's place in an agl parameter archive (AAMP v2) as the game holds it loaded: from the root list, down child
// lists by name hash, to an object and one of its parameters; where its value lies (from the archive's start) and its
// type. Editing an env set in place writes there: the game applies the loaded archives to its env objects (agl's
// EnvObjMgr::applyResource_), so a value written into one shows at the next apply and is what a save writes.

/// Where a parameter's value is: its byte offset from the archive's start and its type id (agl's ParameterType).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub offset: usize,
    pub type_id: u8,
}

/// An archive (agl::utl::ResParameterArchive), and its lists and objects by where they are in it.
struct Archive<'a>(&'a [u8]);

impl<'a> Archive<'a> {
    fn new(a: &'a [u8]) -> Option<Self> {
        let archive = Archive(a);
        (a.get(0..4)? == b"AAMP" && archive.u32_at(4)? == 2).then_some(archive)
    }

    fn u16_at(&self, o: usize) -> Option<usize> {
        self.0.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    }

    fn u32_at(&self, o: usize) -> Option<u32> {
        self.0.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The records (`size` bytes each) that an offset in words and a count at `at` of the list or object `of` give.
    fn records(&self, of: usize, at: usize, size: usize) -> Option<impl Iterator<Item = usize>> {
        let (first, count) = (of + self.u16_at(of + at)? * 4, self.u16_at(of + at + 2)?);
        Some((0..count).map(move |i| first + i * size))
    }

    /// The list reached from the root through `lists` (name hashes).
    fn list(&self, lists: &[u32]) -> Option<usize> {
        // The root list follows the header (0x30) and the type string, whose padded length the header gives.
        let root = 0x30 + self.u32_at(0x14)? as usize;
        lists.iter().try_fold(root, |list, &name| self.records(list, 4, 12)?.find(|&l| self.u32_at(l) == Some(name)))
    }

    fn objects(&self, list: usize) -> Option<impl Iterator<Item = usize>> {
        self.records(list, 8, 8)
    }

    fn parameter(&self, object: usize, name: u32) -> Option<Place> {
        let p = self.records(object, 4, 8)?.find(|&p| self.u32_at(p) == Some(name))?;
        let word = self.u32_at(p + 4)?;
        Some(Place { offset: p + (word & 0xff_ffff) as usize * 4, type_id: (word >> 24) as u8 })
    }

    fn text(&self, at: usize) -> Option<&'a [u8]> {
        self.0.get(at..)?.split(|&c| c == 0).next()
    }
}

/// The value of the parameter `param` of the object `obj` in the list reached from the root through `lists` (name
/// hashes), in the archive `a`; None if the archive is not an AAMP v2 or has no such parameter.
pub fn locate(a: &[u8], lists: &[u32], obj: u32, param: u32) -> Option<Place> {
    let a = Archive::new(a)?;
    let o = a.objects(a.list(lists)?)?.find(|&o| a.u32_at(o) == Some(obj))?;
    a.parameter(o, param)
}

/// As `locate`, but the object is the one in the list whose string parameter `key` (a name hash, e.g. of "name") holds
/// `value`: agl's env sets match their objects to the live ones by that string, not by the object's own name hash.
pub fn locate_by(a: &[u8], lists: &[u32], key: u32, value: &str, param: u32) -> Option<Place> {
    let a = Archive::new(a)?;
    let o = a.objects(a.list(lists)?)?.find(|&o| a.parameter(o, key).and_then(|k| a.text(k.offset)) == Some(value.as_bytes()))?;
    a.parameter(o, param)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::libs::agl::utility::parameter_writer::{write, Parameter, ParameterIo, ParameterList, ParameterObj, ParameterValue};
    use crate::profile::libs::sead::codec::hash_crc32::calc_hash;

    fn archive() -> Vec<u8> {
        let mut root = ParameterList::named("param_root");
        let mut env = ParameterList::named("DirectionalLight");
        let mut obj = ParameterObj::named("DirectionalLight0");
        obj.params.push(Parameter::named("enable", ParameterValue::Bool(true)));
        obj.params.push(Parameter::named("Intensity", ParameterValue::F32(4.5)));
        env.objs.push(obj);
        root.lists.push(env);
        root.objs.push(ParameterObj { params: vec![Parameter::named("Version", ParameterValue::Int(3))], ..ParameterObj::named("Header") });
        write(&ParameterIo { version: 0, type_name: "xml".into(), root })
    }

    #[test]
    fn a_value_is_found_where_it_is_stored() {
        let a = archive();
        let p = locate(&a, &[calc_hash(b"DirectionalLight")], calc_hash(b"DirectionalLight0"), calc_hash(b"Intensity")).unwrap();
        assert_eq!(p.type_id, 1);
        assert_eq!(f32::from_le_bytes(a[p.offset..p.offset + 4].try_into().unwrap()), 4.5);
        let h = locate(&a, &[], calc_hash(b"Header"), calc_hash(b"Version")).unwrap();
        assert_eq!(i32::from_le_bytes(a[h.offset..h.offset + 4].try_into().unwrap()), 3);
    }

    #[test]
    fn an_object_is_found_by_its_name_string() {
        let mut root = ParameterList::named("param_root");
        let mut env = ParameterList::named("DirectionalLight");
        for (obj, name, v) in [("DirectionalLight0", "dir_sub", 1.0), ("DirectionalLight1", "dir_main", 4.5)] {
            let mut o = ParameterObj::named(obj);
            o.params.push(Parameter::named("name", ParameterValue::String32(name.into())));
            o.params.push(Parameter::named("Intensity", ParameterValue::F32(v)));
            env.objs.push(o);
        }
        root.lists.push(env);
        let a = write(&ParameterIo { version: 0, type_name: "xml".into(), root });
        let p = locate_by(&a, &[calc_hash(b"DirectionalLight")], calc_hash(b"name"), "dir_main", calc_hash(b"Intensity")).unwrap();
        assert_eq!(f32::from_le_bytes(a[p.offset..p.offset + 4].try_into().unwrap()), 4.5);
        assert_eq!(locate_by(&a, &[calc_hash(b"DirectionalLight")], calc_hash(b"name"), "dir_none", calc_hash(b"Intensity")), None);
    }

    #[test]
    fn missing_names_and_other_files_find_nothing() {
        let a = archive();
        assert_eq!(locate(&a, &[calc_hash(b"Fog")], calc_hash(b"DirectionalLight0"), calc_hash(b"Intensity")), None);
        assert_eq!(locate(&a, &[calc_hash(b"DirectionalLight")], calc_hash(b"DirectionalLight0"), calc_hash(b"Color")), None);
        assert_eq!(locate(b"SARC....", &[], 0, 0), None);
    }
}
