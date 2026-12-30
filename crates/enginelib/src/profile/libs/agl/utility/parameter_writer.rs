// agl parameter archives (AAMP, version 2) written from a tree of agl::utl parameters: the IO's root list
// ("param_root"), its child lists and objects and their typed parameters. The games only read these files; the editor
// saves edited parameters as one. Lists are laid out with each list's children together, then each child's subtree in
// turn; objects in the same walk; parameters object by object, a list's subtrees before its own objects. Values go to a
// data section and strings to a string section, in the order the archives the games ship have them, each value stored
// once: a value already in the section (also as the tail of a longer one) is pointed at again.

use crate::profile::libs::sead::codec::hash_crc32::calc_hash;
use std::collections::HashMap;

/// The name hash of the root list.
pub const PARAM_ROOT: u32 = 0xA4F6_CB6C;

/// agl::utl::IParameterIO: the root list and the file's type and version.
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterIo {
    pub version: u32,
    pub type_name: String,
    pub root: ParameterList,
}

/// agl::utl::IParameterList: child lists and objects, in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParameterList {
    pub name: u32,
    pub lists: Vec<ParameterList>,
    pub objs: Vec<ParameterObj>,
}

/// agl::utl::IParameterObj: parameters, in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParameterObj {
    pub name: u32,
    pub params: Vec<Parameter>,
}

/// agl::utl::ParameterBase: a name hash and a value.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub name: u32,
    pub value: ParameterValue,
}

/// agl::utl::ParameterCurve's data: two header words and 30 values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub info: [u32; 2],
    pub values: [f32; 30],
}

/// A parameter's value, one variant per ParameterType (the variant order is the type id).
#[derive(Debug, Clone, PartialEq)]
pub enum ParameterValue {
    Bool(bool),
    F32(f32),
    Int(i32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Color([f32; 4]),
    String32(String),
    String64(String),
    Curve1([Curve; 1]),
    Curve2([Curve; 2]),
    Curve3([Curve; 3]),
    Curve4([Curve; 4]),
    BufferInt(Vec<i32>),
    BufferF32(Vec<f32>),
    String256(String),
    Quat([f32; 4]),
    U32(u32),
    BufferU32(Vec<u32>),
    BufferBinary(Vec<u8>),
    StringRef(String),
}

impl ParameterList {
    /// An empty list named `name`.
    pub fn named(name: &str) -> Self {
        ParameterList { name: calc_hash(name.as_bytes()), ..Default::default() }
    }
}

impl ParameterObj {
    /// An empty object named `name`.
    pub fn named(name: &str) -> Self {
        ParameterObj { name: calc_hash(name.as_bytes()), ..Default::default() }
    }
}

impl Parameter {
    /// A parameter named `name`.
    pub fn named(name: &str, value: ParameterValue) -> Self {
        Parameter { name: calc_hash(name.as_bytes()), value }
    }
}

impl ParameterValue {
    /// The ParameterType id.
    pub fn type_id(&self) -> u8 {
        use ParameterValue::*;
        match self {
            Bool(_) => 0,
            F32(_) => 1,
            Int(_) => 2,
            Vec2(_) => 3,
            Vec3(_) => 4,
            Vec4(_) => 5,
            Color(_) => 6,
            String32(_) => 7,
            String64(_) => 8,
            Curve1(_) => 9,
            Curve2(_) => 10,
            Curve3(_) => 11,
            Curve4(_) => 12,
            BufferInt(_) => 13,
            BufferF32(_) => 14,
            String256(_) => 15,
            Quat(_) => 16,
            U32(_) => 17,
            BufferU32(_) => 18,
            BufferBinary(_) => 19,
            StringRef(_) => 20,
        }
    }

    /// The text of a string type (stored in the string section).
    fn string(&self) -> Option<&str> {
        use ParameterValue::*;
        match self {
            String32(s) | String64(s) | String256(s) | StringRef(s) => Some(s),
            _ => None,
        }
    }

    /// The bytes of a non-string value in the data section, buffers with their count first, padded to 4.
    fn data(&self) -> Vec<u8> {
        use ParameterValue::*;
        let mut out = Vec::new();
        let floats = |out: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|f| out.extend_from_slice(&f.to_le_bytes()));
        let curves = |out: &mut Vec<u8>, v: &[Curve]| {
            for c in v {
                out.extend_from_slice(&c.info[0].to_le_bytes());
                out.extend_from_slice(&c.info[1].to_le_bytes());
                c.values.iter().for_each(|f| out.extend_from_slice(&f.to_le_bytes()));
            }
        };
        match self {
            Bool(b) => out.extend_from_slice(&(*b as u32).to_le_bytes()),
            F32(f) => floats(&mut out, &[*f]),
            Int(i) => out.extend_from_slice(&i.to_le_bytes()),
            Vec2(v) => floats(&mut out, v),
            Vec3(v) => floats(&mut out, v),
            Vec4(v) | Color(v) | Quat(v) => floats(&mut out, v),
            Curve1(c) => curves(&mut out, c),
            Curve2(c) => curves(&mut out, c),
            Curve3(c) => curves(&mut out, c),
            Curve4(c) => curves(&mut out, c),
            BufferInt(v) => {
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                v.iter().for_each(|i| out.extend_from_slice(&i.to_le_bytes()));
            }
            BufferF32(v) => {
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                floats(&mut out, v);
            }
            U32(u) => out.extend_from_slice(&u.to_le_bytes()),
            BufferU32(v) => {
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                v.iter().for_each(|u| out.extend_from_slice(&u.to_le_bytes()));
            }
            BufferBinary(v) => {
                out.extend_from_slice(&(v.len() as u32).to_le_bytes());
                out.extend_from_slice(v);
            }
            String32(_) | String64(_) | String256(_) | StringRef(_) => {}
        }
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }

    /// Whether the value's offset points past a count word.
    fn is_buffer(&self) -> bool {
        matches!(self.type_id(), 13 | 14 | 18 | 19)
    }
}

/// The tree in file order: lists (with where their child lists and objects start), objects (with where their
/// parameters start), parameters.
struct Layout<'a> {
    lists: Vec<(&'a ParameterList, usize, usize)>,
    objs: Vec<(&'a ParameterObj, usize)>,
    params: Vec<&'a Parameter>,
}

impl<'a> Layout<'a> {
    fn of(root: &'a ParameterList) -> Self {
        let mut l = Layout { lists: vec![(root, 0, 0)], objs: Vec::new(), params: Vec::new() };
        l.place_lists(0);
        l.place_objs(0);
        l.place_params(0);
        l
    }

    /// The parameters of each child list's subtree, then those of the list's own objects.
    fn place_params(&mut self, at: usize) {
        let (list, first_list, first_obj) = self.lists[at];
        for i in 0..list.lists.len() {
            self.place_params(first_list + i);
        }
        for o in first_obj..first_obj + list.objs.len() {
            self.objs[o].1 = self.params.len();
            let obj = self.objs[o].0;
            self.params.extend(obj.params.iter());
        }
    }

    /// A list's children together, then each child's subtree.
    fn place_lists(&mut self, at: usize) {
        let list = self.lists[at].0;
        let first = self.lists.len();
        self.lists[at].1 = first;
        self.lists.extend(list.lists.iter().map(|c| (c, 0, 0)));
        for i in 0..list.lists.len() {
            self.place_lists(first + i);
        }
    }

    /// A list's objects together, then those of each child's subtree.
    fn place_objs(&mut self, at: usize) {
        let (list, first_list, _) = self.lists[at];
        self.lists[at].2 = self.objs.len();
        self.objs.extend(list.objs.iter().map(|o| (o, 0)));
        for i in 0..list.lists.len() {
            self.place_objs(first_list + i);
        }
    }

    /// Parameter indices in the order their values are stored: the root's objects first, then its child lists in
    /// turn; inside a child list, one of its own objects before every second of its child lists and the rest after
    /// them.
    fn value_order(&self) -> Vec<usize> {
        let mut order = Vec::new();
        self.collect(0, true, &mut order);
        order
    }

    fn collect(&self, at: usize, top: bool, order: &mut Vec<usize>) {
        let (list, first_list, first_obj) = self.lists[at];
        let obj_params = |o: usize, order: &mut Vec<usize>| {
            let (obj, first) = self.objs[first_obj + o];
            order.extend(first..first + obj.params.len());
        };
        let mut next_obj = 0;
        if top {
            for o in 0..list.objs.len() {
                obj_params(o, order);
            }
            next_obj = list.objs.len();
        }
        for i in 0..list.lists.len() {
            if !top && i % 2 == 0 && next_obj < list.objs.len() {
                obj_params(next_obj, order);
                next_obj += 1;
            }
            self.collect(first_list + i, false, order);
        }
        for o in next_obj..list.objs.len() {
            obj_params(o, order);
        }
    }
}

/// The archive of `io`.
pub fn write(io: &ParameterIo) -> Vec<u8> {
    let layout = Layout::of(&io.root);
    let mut out = vec![0u8; 0x30];
    out.extend_from_slice(io.type_name.as_bytes());
    out.push(0);
    out.resize(out.len().next_multiple_of(4), 0);
    let lists_at = out.len();
    let objs_at = lists_at + layout.lists.len() * 12;
    let params_at = objs_at + layout.objs.len() * 8;
    let data_at = params_at + layout.params.len() * 8;
    out.resize(data_at, 0);

    let put16 = |out: &mut Vec<u8>, at: usize, v: usize| out[at..at + 2].copy_from_slice(&(v as u16).to_le_bytes());
    let put32 = |out: &mut Vec<u8>, at: usize, v: u32| out[at..at + 4].copy_from_slice(&v.to_le_bytes());

    for (i, &(list, first_list, first_obj)) in layout.lists.iter().enumerate() {
        let at = lists_at + i * 12;
        put32(&mut out, at, list.name);
        put16(&mut out, at + 4, (lists_at + first_list * 12 - at) / 4);
        put16(&mut out, at + 6, list.lists.len());
        put16(&mut out, at + 8, (objs_at + first_obj * 8 - at) / 4);
        put16(&mut out, at + 10, list.objs.len());
    }
    for (i, &(obj, first)) in layout.objs.iter().enumerate() {
        let at = objs_at + i * 8;
        put32(&mut out, at, obj.name);
        put16(&mut out, at + 4, (params_at + first * 8 - at) / 4);
        put16(&mut out, at + 6, obj.params.len());
    }

    // Values, then strings, each stored once.
    let order = layout.value_order();
    let mut value_at = vec![0usize; layout.params.len()];
    for &p in &order {
        let value = &layout.params[p].value;
        if value.string().is_some() {
            continue;
        }
        let bytes = value.data();
        let found = (data_at..=out.len().saturating_sub(bytes.len()))
            .step_by(4)
            .find(|&at| out[at..at + bytes.len()] == bytes[..]);
        let at = found.unwrap_or_else(|| {
            let at = out.len();
            out.extend_from_slice(&bytes);
            at
        });
        value_at[p] = at + if value.is_buffer() { 4 } else { 0 };
    }
    let strings_at = out.len();
    let mut strings: HashMap<&str, usize> = HashMap::new();
    for &p in &order {
        let Some(s) = layout.params[p].value.string() else { continue };
        value_at[p] = *strings.entry(s).or_insert_with(|| {
            let at = out.len();
            out.extend_from_slice(s.as_bytes());
            out.push(0);
            out.resize(out.len().next_multiple_of(4), 0);
            at
        });
    }
    for (i, param) in layout.params.iter().enumerate() {
        let at = params_at + i * 8;
        put32(&mut out, at, param.name);
        let offset = (value_at[i] - at) as u32 / 4;
        put32(&mut out, at + 4, (offset & 0xff_ffff) | (param.value.type_id() as u32) << 24);
    }

    let end = out.len();
    out[0..4].copy_from_slice(b"AAMP");
    let header = [
        2,
        3,
        end as u32,
        io.version,
        (lists_at - 0x30) as u32,
        layout.lists.len() as u32,
        layout.objs.len() as u32,
        layout.params.len() as u32,
        (strings_at - data_at) as u32,
        (end - strings_at) as u32,
        0,
    ];
    for (i, v) in header.into_iter().enumerate() {
        put32(&mut out, 4 + i * 4, v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads an archive back into the tree, following every offset.
    fn read(a: &[u8]) -> ParameterIo {
        let u16_at = |o: usize| u16::from_le_bytes([a[o], a[o + 1]]) as usize;
        let u32_at = |o: usize| u32::from_le_bytes(a[o..o + 4].try_into().unwrap());
        let f32_at = |o: usize| f32::from_le_bytes(a[o..o + 4].try_into().unwrap());
        let floats = |o: usize, n: usize| (0..n).map(|i| f32_at(o + i * 4)).collect::<Vec<_>>();
        let string = |o: usize| String::from_utf8(a[o..o + a[o..].iter().position(|&c| c == 0).unwrap()].to_vec()).unwrap();
        let curves = |o: usize, n: usize| {
            (0..n)
                .map(|i| {
                    let c = o + i * 0x80;
                    Curve { info: [u32_at(c), u32_at(c + 4)], values: floats(c + 8, 30).try_into().unwrap() }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(&a[0..4], b"AAMP");
        assert_eq!(u32_at(4), 2);
        assert_eq!(u32_at(12) as usize, a.len());
        let param = |at: usize| -> Parameter {
            let word = u32_at(at + 4);
            let o = at + (word & 0xff_ffff) as usize * 4;
            let count = || u32_at(o - 4) as usize;
            use ParameterValue::*;
            let value = match word >> 24 {
                0 => Bool(u32_at(o) != 0),
                1 => F32(f32_at(o)),
                2 => Int(u32_at(o) as i32),
                3 => Vec2(floats(o, 2).try_into().unwrap()),
                4 => Vec3(floats(o, 3).try_into().unwrap()),
                5 => Vec4(floats(o, 4).try_into().unwrap()),
                6 => Color(floats(o, 4).try_into().unwrap()),
                7 => String32(string(o)),
                8 => String64(string(o)),
                9 => Curve1(curves(o, 1).try_into().unwrap()),
                10 => Curve2(curves(o, 2).try_into().unwrap()),
                11 => Curve3(curves(o, 3).try_into().unwrap()),
                12 => Curve4(curves(o, 4).try_into().unwrap()),
                13 => BufferInt((0..count()).map(|i| u32_at(o + i * 4) as i32).collect()),
                14 => BufferF32(floats(o, count())),
                15 => String256(string(o)),
                16 => Quat(floats(o, 4).try_into().unwrap()),
                17 => U32(u32_at(o)),
                18 => BufferU32((0..count()).map(|i| u32_at(o + i * 4)).collect()),
                19 => BufferBinary(a[o..o + count()].to_vec()),
                20 => StringRef(string(o)),
                t => panic!("type {t}"),
            };
            Parameter { name: u32_at(at), value }
        };
        let obj = |at: usize| ParameterObj {
            name: u32_at(at),
            params: (0..u16_at(at + 6)).map(|i| param(at + u16_at(at + 4) * 4 + i * 8)).collect(),
        };
        fn list(at: usize, a: &[u8], obj: &dyn Fn(usize) -> ParameterObj) -> ParameterList {
            let u16_at = |o: usize| u16::from_le_bytes([a[o], a[o + 1]]) as usize;
            ParameterList {
                name: u32::from_le_bytes(a[at..at + 4].try_into().unwrap()),
                lists: (0..u16_at(at + 6)).map(|i| list(at + u16_at(at + 4) * 4 + i * 12, a, obj)).collect(),
                objs: (0..u16_at(at + 10)).map(|i| obj(at + u16_at(at + 8) * 4 + i * 8)).collect(),
            }
        }
        let root_at = 0x30 + u32_at(0x14) as usize;
        ParameterIo { version: u32_at(0x10), type_name: string(0x30), root: list(root_at, a, &obj) }
    }

    fn curve(seed: f32) -> Curve {
        Curve { info: [seed as u32, 7], values: std::array::from_fn(|i| seed + i as f32 * 0.25) }
    }

    fn every_type() -> Vec<Parameter> {
        use ParameterValue::*;
        vec![
            Parameter::named("bool", Bool(true)),
            Parameter::named("f32", F32(-1.5)),
            Parameter::named("int", Int(-7)),
            Parameter::named("vec2", Vec2([1.0, 2.0])),
            Parameter::named("vec3", Vec3([1.0, 2.0, 3.0])),
            Parameter::named("vec4", Vec4([4.0, 5.0, 6.0, 7.0])),
            Parameter::named("color", Color([0.1, 0.2, 0.3, 1.0])),
            Parameter::named("str32", String32("Short".into())),
            Parameter::named("str64", String64("A longer name".into())),
            Parameter::named("curve1", Curve1([curve(1.0)])),
            Parameter::named("curve2", Curve2([curve(2.0), curve(3.0)])),
            Parameter::named("curve3", Curve3([curve(4.0), curve(5.0), curve(6.0)])),
            Parameter::named("curve4", Curve4([curve(7.0), curve(8.0), curve(9.0), curve(10.0)])),
            Parameter::named("bufint", BufferInt(vec![1, -2, 3])),
            Parameter::named("buff32", BufferF32(vec![0.5, 0.25])),
            Parameter::named("str256", String256("Text".into())),
            Parameter::named("quat", Quat([0.0, 0.0, 0.0, 1.0])),
            Parameter::named("u32", U32(0xdead_beef)),
            Parameter::named("bufu32", BufferU32(vec![])),
            Parameter::named("bufbin", BufferBinary(vec![1, 2, 3, 4, 5])),
            Parameter::named("strref", StringRef("Path/To/File".into())),
        ]
    }

    fn io(root: ParameterList) -> ParameterIo {
        ParameterIo { version: 1, type_name: "xml".into(), root: ParameterList { name: PARAM_ROOT, ..root } }
    }

    #[test]
    fn param_root_is_its_hash() {
        assert_eq!(calc_hash(b"param_root"), PARAM_ROOT);
    }

    #[test]
    fn every_type_reads_back() {
        let mut root = ParameterList::named("param_root");
        root.objs.push(ParameterObj { params: every_type(), ..ParameterObj::named("All") });
        let io = io(root);
        assert_eq!(read(&write(&io)), io);
    }

    #[test]
    fn nested_and_empty_lists_and_objects_read_back() {
        let leaf = |name: &str, n: i32| {
            let mut l = ParameterList::named(name);
            l.objs.push(ParameterObj { params: vec![Parameter::named("v", ParameterValue::Int(n))], ..ParameterObj::named("o") });
            l.objs.push(ParameterObj::named("empty"));
            l
        };
        let mut a = ParameterList::named("a");
        a.lists = vec![leaf("a0", 1), ParameterList::named("a1"), leaf("a2", 2)];
        a.lists[0].lists.push(leaf("a00", 3));
        a.objs = vec![ParameterObj { params: every_type(), ..ParameterObj::named("x") }, ParameterObj::named("y")];
        let mut root = ParameterList::named("param_root");
        root.lists = vec![a, ParameterList::named("b"), leaf("c", 4)];
        root.objs.push(ParameterObj { params: vec![Parameter::named("top", ParameterValue::F32(1.0))], ..ParameterObj::named("t") });
        let io = io(root);
        let bytes = write(&io);
        assert_eq!(read(&bytes), io);
        assert_eq!(read(&write(&ParameterIo { root: ParameterList::named("param_root"), ..io.clone() })).root.lists.len(), 0);
    }

    #[test]
    fn equal_values_and_strings_are_stored_once() {
        use ParameterValue::*;
        let one = |params: Vec<Parameter>| {
            let mut root = ParameterList::named("param_root");
            root.objs.push(ParameterObj { params, ..ParameterObj::named("o") });
            write(&io(root))
        };
        let single = one(vec![Parameter::named("a", Vec4([1.0, 2.0, 3.0, 4.0])), Parameter::named("s", String32("Same".into()))]);
        let doubled = one(vec![
            Parameter::named("a", Vec4([1.0, 2.0, 3.0, 4.0])),
            Parameter::named("s", String32("Same".into())),
            Parameter::named("b", Vec4([1.0, 2.0, 3.0, 4.0])),
            Parameter::named("t", StringRef("Same".into())),
            // The tail of the first value.
            Parameter::named("c", Vec2([3.0, 4.0])),
        ]);
        let size = |a: &[u8], at: usize| u32::from_le_bytes(a[at..at + 4].try_into().unwrap());
        assert_eq!(size(&single, 0x28), size(&doubled, 0x28));
        assert_eq!(size(&single, 0x2c), size(&doubled, 0x2c));
        assert_eq!(read(&doubled).root.objs[0].params[4].value, Vec2([3.0, 4.0]));
    }
}
