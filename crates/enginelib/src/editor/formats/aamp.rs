// agl parameter archives ("AAMP", version 2): the binary form of agl's ParameterIO, used for environment sets
// (.baglenv, .bgenv), post-effect settings and most other agl parameter files. A tree of lists; each list holds lists
// and objects, each object named parameters. Names are CRC32 hashes of the parameter names.
//
// Layout: a 0x30-byte header, the data type string ("aglenv"), the list table, the object table, the parameter table,
// a data section (values) and a string section. Offsets inside the tables are relative to the entry that holds them,
// in units of 4 bytes.

/// One parameter's value. Types the editor does not model keep their bytes, so a file round-trips unchanged.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    F32(f32),
    Int(i32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Color([f32; 4]),
    String32(String),
    String64(String),
    String256(String),
    StringRef(String),
    U32(u32),
    /// Any other type (curves, quaternions, buffers): its type number and its bytes as stored (a buffer's bytes start
    /// with its element count).
    Raw(u8, Vec<u8>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: u32,
    pub params: Vec<(u32, Value)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub name: u32,
    pub lists: Vec<List>,
    pub objects: Vec<Object>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParameterIo {
    pub version: u32,
    /// The data type the file declares ("aglenv", "xml", ...).
    pub data_type: String,
    pub root: List,
}

const HEADER: usize = 0x30;
const LIST: usize = 12;
const OBJECT: usize = 8;
const PARAM: usize = 8;

const T_BOOL: u8 = 0;
const T_F32: u8 = 1;
const T_INT: u8 = 2;
const T_VEC2: u8 = 3;
const T_VEC3: u8 = 4;
const T_VEC4: u8 = 5;
const T_COLOR: u8 = 6;
const T_STRING32: u8 = 7;
const T_STRING64: u8 = 8;
const T_CURVE1: u8 = 9;
const T_CURVE4: u8 = 12;
const T_BUFFER_INT: u8 = 13;
const T_BUFFER_F32: u8 = 14;
const T_STRING256: u8 = 15;
const T_QUAT: u8 = 16;
const T_U32: u8 = 17;
const T_BUFFER_U32: u8 = 18;
const T_BUFFER_BINARY: u8 = 19;
const T_STRING_REF: u8 = 20;

fn is_string(t: u8) -> bool {
    matches!(t, T_STRING32 | T_STRING64 | T_STRING256 | T_STRING_REF)
}

fn is_buffer(t: u8) -> bool {
    matches!(t, T_BUFFER_INT | T_BUFFER_F32 | T_BUFFER_U32 | T_BUFFER_BINARY)
}

/// Bytes a fixed-size value of type `t` takes (None for strings and buffers).
fn fixed_size(t: u8) -> Option<usize> {
    Some(match t {
        T_BOOL | T_F32 | T_INT | T_U32 => 4,
        T_VEC2 => 8,
        T_VEC3 => 12,
        T_VEC4 | T_COLOR | T_QUAT => 16,
        T_CURVE1..=T_CURVE4 => 0x80 * (t - T_CURVE1 + 1) as usize,
        _ => return None,
    })
}

struct Reader<'a> {
    d: &'a [u8],
}

impl Reader<'_> {
    fn bytes(&self, o: usize, n: usize) -> Result<&[u8], String> {
        self.d.get(o..o + n).ok_or_else(|| format!("AAMP truncated at {o:#x}"))
    }
    fn u16(&self, o: usize) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.bytes(o, 2)?.try_into().unwrap()))
    }
    fn u32(&self, o: usize) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(o, 4)?.try_into().unwrap()))
    }
    fn f32s<const N: usize>(&self, o: usize) -> Result<[f32; N], String> {
        let mut v = [0f32; N];
        for (i, x) in v.iter_mut().enumerate() {
            *x = f32::from_bits(self.u32(o + i * 4)?);
        }
        Ok(v)
    }
    fn cstr(&self, o: usize) -> Result<String, String> {
        let rest = self.d.get(o..).ok_or("AAMP string out of range")?;
        let end = rest.iter().position(|&b| b == 0).ok_or("AAMP string not terminated")?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    fn list(&self, o: usize, depth: u32) -> Result<List, String> {
        if depth > 64 {
            return Err("AAMP lists nested too deep".into());
        }
        let name = self.u32(o)?;
        let (lists_at, list_count) = (o + self.u16(o + 4)? as usize * 4, self.u16(o + 6)? as usize);
        let (objs_at, obj_count) = (o + self.u16(o + 8)? as usize * 4, self.u16(o + 10)? as usize);
        let lists = (0..list_count).map(|i| self.list(lists_at + i * LIST, depth + 1)).collect::<Result<_, _>>()?;
        let objects = (0..obj_count).map(|i| self.object(objs_at + i * OBJECT)).collect::<Result<_, _>>()?;
        Ok(List { name, lists, objects })
    }

    fn object(&self, o: usize) -> Result<Object, String> {
        let name = self.u32(o)?;
        let (at, count) = (o + self.u16(o + 4)? as usize * 4, self.u16(o + 6)? as usize);
        let params = (0..count).map(|i| self.param(at + i * PARAM)).collect::<Result<_, _>>()?;
        Ok(Object { name, params })
    }

    fn param(&self, o: usize) -> Result<(u32, Value), String> {
        let name = self.u32(o)?;
        let w = self.u32(o + 4)?;
        let (t, at) = ((w >> 24) as u8, o + (w & 0xFF_FFFF) as usize * 4);
        let v = match t {
            T_BOOL => Value::Bool(self.u32(at)? != 0),
            T_F32 => Value::F32(f32::from_bits(self.u32(at)?)),
            T_INT => Value::Int(self.u32(at)? as i32),
            T_U32 => Value::U32(self.u32(at)?),
            T_VEC2 => Value::Vec2(self.f32s(at)?),
            T_VEC3 => Value::Vec3(self.f32s(at)?),
            T_VEC4 => Value::Vec4(self.f32s(at)?),
            T_COLOR => Value::Color(self.f32s(at)?),
            T_STRING32 => Value::String32(self.cstr(at)?),
            T_STRING64 => Value::String64(self.cstr(at)?),
            T_STRING256 => Value::String256(self.cstr(at)?),
            T_STRING_REF => Value::StringRef(self.cstr(at)?),
            t if is_buffer(t) => {
                // A buffer's offset points past its u32 element count; keep the count with the elements.
                let count = self.u32(at - 4)? as usize;
                let elem = if t == T_BUFFER_BINARY { 1 } else { 4 };
                Value::Raw(t, self.bytes(at - 4, 4 + count * elem)?.to_vec())
            }
            t => {
                let n = fixed_size(t).ok_or_else(|| format!("AAMP parameter type {t} unknown"))?;
                Value::Raw(t, self.bytes(at, n)?.to_vec())
            }
        };
        Ok((name, v))
    }
}

impl ParameterIo {
    pub fn parse(d: &[u8]) -> Result<Self, String> {
        let r = Reader { d };
        if r.bytes(0, 4)? != b"AAMP" {
            return Err("not an AAMP file".into());
        }
        let version = r.u32(4)?;
        if version != 2 {
            return Err(format!("AAMP version {version} unsupported"));
        }
        if r.u32(8)? & 1 == 0 {
            return Err("big-endian AAMP unsupported".into());
        }
        let type_len = r.u32(0x14)? as usize;
        let data_type = r.cstr(HEADER)?;
        let root = r.list(HEADER + type_len, 0)?;
        Ok(ParameterIo { version, data_type, root })
    }

    /// The file's bytes. Tables are written list by list (each list's child lists, then their contents), objects and
    /// parameters in tree order, values in the data section and strings (deduplicated) in the string section.
    pub fn write(&self) -> Vec<u8> {
        // Flatten the tree: lists breadth-first, so every list's children are contiguous.
        let mut lists: Vec<&List> = vec![&self.root];
        let mut list_children = Vec::new(); // index of each list's first child list
        let mut i = 0;
        while i < lists.len() {
            list_children.push(lists.len());
            let l = lists[i];
            lists.extend(l.lists.iter());
            i += 1;
        }
        let mut objects: Vec<&Object> = Vec::new();
        let mut list_objects = Vec::new(); // index of each list's first object
        for l in &lists {
            list_objects.push(objects.len());
            objects.extend(l.objects.iter());
        }
        let mut obj_params = Vec::new(); // index of each object's first parameter
        let mut params: Vec<&(u32, Value)> = Vec::new();
        for o in &objects {
            obj_params.push(params.len());
            params.extend(o.params.iter());
        }

        let mut type_bytes = self.data_type.as_bytes().to_vec();
        type_bytes.push(0);
        while type_bytes.len() % 4 != 0 {
            type_bytes.push(0);
        }
        let lists_at = HEADER + type_bytes.len();
        let objects_at = lists_at + lists.len() * LIST;
        let params_at = objects_at + objects.len() * OBJECT;
        let data_at = params_at + params.len() * PARAM;

        // Values: the data section holds everything but strings; strings go to the string section, once each.
        let mut data = Vec::new();
        let mut strings = Vec::new();
        let mut string_at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let mut value_at = Vec::with_capacity(params.len()); // (section, offset of the value) per parameter
        for (_, v) in &params {
            let put_f32s = |data: &mut Vec<u8>, xs: &[f32]| {
                for x in xs {
                    data.extend_from_slice(&x.to_bits().to_le_bytes());
                }
            };
            match v {
                Value::String32(s) | Value::String64(s) | Value::String256(s) | Value::StringRef(s) => {
                    let off = *string_at.entry(s.as_str()).or_insert_with(|| {
                        let off = strings.len();
                        strings.extend_from_slice(s.as_bytes());
                        strings.push(0);
                        while strings.len() % 4 != 0 {
                            strings.push(0);
                        }
                        off
                    });
                    value_at.push((true, off));
                }
                Value::Raw(t, bytes) if is_buffer(*t) => {
                    value_at.push((false, data.len() + 4));
                    data.extend_from_slice(bytes);
                }
                _ => {
                    value_at.push((false, data.len()));
                    match v {
                        Value::Bool(b) => data.extend_from_slice(&(*b as u32).to_le_bytes()),
                        Value::F32(f) => put_f32s(&mut data, &[*f]),
                        Value::Int(n) => data.extend_from_slice(&n.to_le_bytes()),
                        Value::U32(n) => data.extend_from_slice(&n.to_le_bytes()),
                        Value::Vec2(x) => put_f32s(&mut data, x),
                        Value::Vec3(x) => put_f32s(&mut data, x),
                        Value::Vec4(x) | Value::Color(x) => put_f32s(&mut data, x),
                        Value::Raw(_, bytes) => data.extend_from_slice(bytes),
                        _ => unreachable!(),
                    }
                }
            }
            while data.len() % 4 != 0 {
                data.push(0);
            }
        }
        let strings_at = data_at + data.len();
        let file_size = strings_at + strings.len();

        let mut out = Vec::with_capacity(file_size);
        out.extend_from_slice(b"AAMP");
        for v in [
            self.version,
            3, // little-endian, UTF-8
            file_size as u32,
            0, // ParameterIO version
            type_bytes.len() as u32,
            lists.len() as u32,
            objects.len() as u32,
            params.len() as u32,
            data.len() as u32,
            strings.len() as u32,
            0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&type_bytes);
        let rel = |from: usize, to: usize| -> u16 { ((to - from) / 4) as u16 };
        for (i, l) in lists.iter().enumerate() {
            let at = lists_at + i * LIST;
            out.extend_from_slice(&l.name.to_le_bytes());
            out.extend_from_slice(&rel(at, lists_at + list_children[i] * LIST).to_le_bytes());
            out.extend_from_slice(&(l.lists.len() as u16).to_le_bytes());
            out.extend_from_slice(&rel(at, objects_at + list_objects[i] * OBJECT).to_le_bytes());
            out.extend_from_slice(&(l.objects.len() as u16).to_le_bytes());
        }
        for (i, o) in objects.iter().enumerate() {
            let at = objects_at + i * OBJECT;
            out.extend_from_slice(&o.name.to_le_bytes());
            out.extend_from_slice(&rel(at, params_at + obj_params[i] * PARAM).to_le_bytes());
            out.extend_from_slice(&(o.params.len() as u16).to_le_bytes());
        }
        for (i, (name, v)) in params.iter().enumerate() {
            let at = params_at + i * PARAM;
            let (in_strings, off) = value_at[i];
            let target = if in_strings { strings_at + off } else { data_at + off };
            out.extend_from_slice(&name.to_le_bytes());
            out.extend_from_slice(&(((target - at) / 4) as u32 | (type_of(v) as u32) << 24).to_le_bytes());
        }
        out.extend_from_slice(&data);
        out.extend_from_slice(&strings);
        out
    }
}

fn type_of(v: &Value) -> u8 {
    match v {
        Value::Bool(_) => T_BOOL,
        Value::F32(_) => T_F32,
        Value::Int(_) => T_INT,
        Value::Vec2(_) => T_VEC2,
        Value::Vec3(_) => T_VEC3,
        Value::Vec4(_) => T_VEC4,
        Value::Color(_) => T_COLOR,
        Value::String32(_) => T_STRING32,
        Value::String64(_) => T_STRING64,
        Value::String256(_) => T_STRING256,
        Value::StringRef(_) => T_STRING_REF,
        Value::U32(_) => T_U32,
        Value::Raw(t, _) => *t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ParameterIo {
        let obj = |name, params| Object { name, params };
        ParameterIo {
            version: 2,
            data_type: "aglenv".into(),
            root: List {
                name: 0xa4f6cb6c,
                objects: vec![],
                lists: vec![
                    List {
                        name: 1,
                        lists: vec![],
                        objects: vec![obj(
                            10,
                            vec![
                                (1, Value::Bool(true)),
                                (2, Value::String32("dir_main".into())),
                                (3, Value::String32("main_env".into())),
                                (4, Value::Color([0.988, 0.586, 0.595, 1.0])),
                                (5, Value::F32(4.0)),
                                (6, Value::Vec3([0.855, -0.473, -0.212])),
                                (7, Value::U32(7)),
                                (8, Value::Raw(T_CURVE1, (0..0x80).collect())),
                            ],
                        )],
                    },
                    List {
                        name: 2,
                        lists: vec![List { name: 3, lists: vec![], objects: vec![obj(11, vec![(9, Value::Int(-3))])] }],
                        objects: vec![obj(12, vec![(2, Value::String32("main_env".into()))])],
                    },
                ],
            },
        }
    }

    #[test]
    fn written_files_read_back_unchanged() {
        let pio = sample();
        let bytes = pio.write();
        assert_eq!(&bytes[0..4], b"AAMP");
        assert_eq!(u32::from_le_bytes(bytes[0xC..0x10].try_into().unwrap()) as usize, bytes.len());
        assert_eq!(ParameterIo::parse(&bytes).unwrap(), pio);
    }

    #[test]
    fn rewriting_is_stable() {
        let once = sample().write();
        let twice = ParameterIo::parse(&once).unwrap().write();
        assert_eq!(once, twice);
    }

    #[test]
    fn rejects_other_files() {
        assert!(ParameterIo::parse(b"SARC....").is_err());
        assert!(ParameterIo::parse(b"AAMP").is_err());
    }
}
