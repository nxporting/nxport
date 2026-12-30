// Rails: the paths a map file lays out (its Rails section). A rail is named by its hash and holds its points (Points), open
// or closed (IsClosed): each point is a place (Translate), with the handles of the curve before and after it (Control0,
// Control1) where the rail bends there, and the points of other rails it joins (Connections: RailHash, RailPointIndex). A
// map entry names the rails it goes by in the records of its own Rails field: the rail (Dst) and the kind of reference
// (Name, and the record's class Gyaml where it has one), as its links name entries.

use std::collections::BTreeMap;

use crate::profile::libs::byaml::byml::Byml;
use crate::profile::engines::modulesystem::engine::banc::links::Kind;

/// The field of a map entry that names its rails, and the map file's section of rails.
pub const FIELD: &str = "Rails";

pub use crate::profile::libs::sead::math::vector::Vec3;

/// The rail's hash.
pub fn hash(rail: &Byml) -> Option<u64> {
    rail.get("Hash").and_then(Byml::as_u64)
}

pub fn points(rail: &Byml) -> &[Byml] {
    rail.get("Points").and_then(Byml::as_array).unwrap_or_default()
}

pub fn closed(rail: &Byml) -> bool {
    matches!(rail.get("IsClosed"), Some(Byml::Bool(true)))
}

fn vec3(b: Option<&Byml>) -> Option<Vec3> {
    let a = b?.as_array()?;
    match a {
        [x, y, z] => Some([x.as_f32()?, y.as_f32()?, z.as_f32()?]),
        _ => None,
    }
}

/// Each point's place and outgoing handle, as the game's rails keep them; None if a point has no place.
pub fn places(rail: &Byml) -> Option<Vec<(Vec3, Option<Vec3>)>> {
    points(rail).iter().map(|p| Some((position(p)?, vec3(p.get("Control1"))))).collect()
}

fn vec3_byml(v: Vec3) -> Byml {
    Byml::Array(v.map(Byml::F32).to_vec())
}

/// Where a point is, in its map file.
pub fn position(point: &Byml) -> Option<Vec3> {
    vec3(point.get("Translate"))
}

/// The rail's curve, piece by piece from each point to the next (the last back to the first where it is closed), as the
/// game's rail curve makes it (TotK 1.1.2 main+0x248d9b8): the point, its handle after it (Control1), the next point's
/// Control1 mirrored through that point, the next point. The game never reads Control0. A point without a handle is its
/// own. (The game's gives one place at a time on a rail it has loaded; this is for a document's rail, loaded or not.)
pub fn curve(rail: &Byml) -> Vec<[Vec3; 4]> {
    let points = points(rail);
    let n = points.len();
    let pieces = if closed(rail) && n > 1 { n } else { n.saturating_sub(1) };
    (0..pieces)
        .filter_map(|i| {
            let (p, q) = (&points[i], &points[(i + 1) % n]);
            let (a, b) = (position(p)?, position(q)?);
            let before = vec3(q.get("Control1")).map_or(b, |h| std::array::from_fn(|k| 2.0 * b[k] - h[k]));
            Some([a, vec3(p.get("Control1")).unwrap_or(a), before, b])
        })
        .collect()
}

/// `rail` with its point `i` at `to`; its handles go with it.
pub fn with_point_at(rail: &Byml, i: usize, to: Vec3) -> Byml {
    let mut rail = rail.clone();
    let Some(Byml::Dict(point)) = points_mut(&mut rail).and_then(|p| p.get_mut(i)) else { return rail };
    let Some(from) = vec3(point.get("Translate")) else { return rail };
    let by = [0, 1, 2].map(|k| to[k] - from[k]);
    point.insert("Translate".to_string(), vec3_byml(to));
    for key in ["Control0", "Control1"] {
        if let Some(c) = vec3(point.get(key)) {
            point.insert(key.to_string(), vec3_byml([0, 1, 2].map(|k| c[k] + by[k])));
        }
    }
    rail
}

/// The point's outgoing handle (Control1), where it has one.
pub fn handle(point: &Byml) -> Option<Vec3> {
    vec3(point.get("Control1"))
}

/// `rail` with its point `i`'s outgoing handle at `to` (the incoming one is its mirror), or without one.
pub fn with_handle_at(rail: &Byml, i: usize, to: Option<Vec3>) -> Byml {
    let mut rail = rail.clone();
    let Some(Byml::Dict(point)) = points_mut(&mut rail).and_then(|p| p.get_mut(i)) else { return rail };
    match to {
        Some(to) => point.insert("Control1".to_string(), vec3_byml(to)),
        None => point.remove("Control1"),
    };
    rail
}

/// Where a new handle of point `i` goes: a third of the way to the next point (the previous one for the last of an open
/// rail, mirrored), which keeps a straight piece straight.
pub fn new_handle(rail: &Byml, i: usize) -> Option<Vec3> {
    let points = points(rail);
    let p = position(points.get(i)?)?;
    let n = points.len();
    let next = if i + 1 < n { Some(i + 1) } else if closed(rail) && n > 1 { Some(0) } else { None };
    match next {
        Some(j) => {
            let q = position(&points[j])?;
            Some(std::array::from_fn(|k| p[k] + (q[k] - p[k]) / 3.0))
        }
        None => {
            let q = position(points.get(i.checked_sub(1)?)?)?;
            Some(std::array::from_fn(|k| p[k] - (q[k] - p[k]) / 3.0))
        }
    }
}

fn points_mut(rail: &mut Byml) -> Option<&mut Vec<Byml>> {
    match rail {
        Byml::Dict(d) => match d.get_mut("Points") {
            Some(Byml::Array(a)) => Some(a),
            _ => None,
        },
        _ => None,
    }
}

/// The rails of a map file with a copy of the point `i` of the rail `of` right after it, at the same place, under the hash
/// `new`. The copy is not that point: it has no name and joins no other rail. Points of `of` after it are counted one
/// further where other rails join them.
pub fn with_point_added(rails: &[Byml], of: u64, i: usize, new: u64) -> Vec<Byml> {
    let mut rails = rails.to_vec();
    let Some(points) = rails.iter_mut().find(|r| hash(r) == Some(of)).and_then(points_mut) else { return rails };
    let Some(mut copy) = points.get(i).cloned() else { return rails };
    if let Byml::Dict(d) = &mut copy {
        d.insert("Hash".to_string(), Byml::U64(new));
        d.remove("Name");
        d.remove("Connections");
    }
    points.insert(i + 1, copy);
    renumber(&mut rails, of, |k| Some(if k > i { k + 1 } else { k }));
    rails
}

/// The rails of a map file without the point `i` of the rail `of`; where other rails join it, they do no longer, and
/// points after it are counted one less.
pub fn with_point_removed(rails: &[Byml], of: u64, i: usize) -> Vec<Byml> {
    let mut rails = rails.to_vec();
    let Some(points) = rails.iter_mut().find(|r| hash(r) == Some(of)).and_then(points_mut) else { return rails };
    if i >= points.len() {
        return rails;
    }
    points.remove(i);
    renumber(&mut rails, of, |k| match k.cmp(&i) {
        std::cmp::Ordering::Less => Some(k),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(k - 1),
    });
    rails
}

/// Counts the points of the rail `of` anew where points join them (`to` gives a point's new place, None where it is
/// gone); a point's Connections go where it joins nothing any more, as the game's files leave them out.
fn renumber(rails: &mut [Byml], of: u64, to: impl Fn(usize) -> Option<usize>) {
    for rail in rails.iter_mut() {
        let Some(points) = points_mut(rail) else { continue };
        for point in points.iter_mut() {
            let Byml::Dict(p) = point else { continue };
            let Some(Byml::Array(joins)) = p.get_mut("Connections") else { continue };
            joins.retain_mut(|c| {
                let names = c.get("RailHash").and_then(Byml::as_u64) == Some(of);
                let Some(index) = c.get("RailPointIndex").and_then(index).filter(|_| names) else { return true };
                match to(index) {
                    Some(k) => {
                        if let Byml::Dict(c) = c {
                            c.insert("RailPointIndex".to_string(), Byml::I32(k as i32));
                        }
                        true
                    }
                    None => false,
                }
            });
            if joins.is_empty() {
                p.remove("Connections");
            }
        }
    }
}

fn index(b: &Byml) -> Option<usize> {
    match *b {
        Byml::I32(v) => usize::try_from(v).ok(),
        Byml::U32(v) => Some(v as usize),
        _ => None,
    }
}

/// A record of a map entry naming the rail `dst`.
pub fn record(dst: u64, (gyaml, name): &Kind) -> Byml {
    let mut d = BTreeMap::from([("Dst".to_string(), Byml::U64(dst))]);
    if let Some(g) = gyaml {
        d.insert("Gyaml".to_string(), Byml::String(g.clone()));
    }
    if let Some(n) = name {
        d.insert("Name".to_string(), Byml::String(n.clone()));
    }
    Byml::Dict(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(h: u64, at: Vec3, joins: &[(u64, i32)]) -> Byml {
        let mut d = BTreeMap::from([("Hash".to_string(), Byml::U64(h)), ("Translate".to_string(), vec3_byml(at))]);
        if !joins.is_empty() {
            let joins = joins
                .iter()
                .map(|&(r, i)| Byml::Dict(BTreeMap::from([("RailHash".to_string(), Byml::U64(r)), ("RailPointIndex".to_string(), Byml::I32(i))])))
                .collect();
            d.insert("Connections".to_string(), Byml::Array(joins));
        }
        Byml::Dict(d)
    }

    fn rail(h: u64, closed: bool, points: Vec<Byml>) -> Byml {
        Byml::Dict(BTreeMap::from([
            ("Hash".to_string(), Byml::U64(h)),
            ("IsClosed".to_string(), Byml::Bool(closed)),
            ("Points".to_string(), Byml::Array(points)),
        ]))
    }

    fn joins(rail: &Byml, i: usize) -> Vec<(u64, usize)> {
        let p = &points(rail)[i];
        p.get("Connections")
            .and_then(Byml::as_array)
            .unwrap_or_default()
            .iter()
            .map(|c| (c.get("RailHash").and_then(Byml::as_u64).unwrap(), c.get("RailPointIndex").and_then(index).unwrap()))
            .collect()
    }

    #[test]
    fn a_curve_goes_through_its_points_and_handles() {
        let mut bent = point(2, [1.0, 0.0, 0.0], &[]);
        if let Byml::Dict(d) = &mut bent {
            d.insert("Control0".to_string(), vec3_byml([0.5, 1.0, 0.0]));
            d.insert("Control1".to_string(), vec3_byml([1.5, 1.0, 0.0]));
        }
        let open = rail(9, false, vec![point(1, [0.0; 3], &[]), bent.clone(), point(3, [2.0, 0.0, 0.0], &[])]);
        let c = curve(&open);
        assert_eq!(c, [[[0.0; 3], [0.0; 3], [0.5, -1.0, 0.0], [1.0, 0.0, 0.0]], [[1.0, 0.0, 0.0], [1.5, 1.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 0.0]]]);
        let closed_rail = rail(9, true, points(&open).to_vec());
        assert_eq!(curve(&closed_rail).len(), 3);
        // Its handles go with a point.
        let moved = with_point_at(&open, 1, [1.0, 2.0, 0.0]);
        let p = &points(&moved)[1];
        assert_eq!((position(p), vec3(p.get("Control0")), vec3(p.get("Control1"))), (Some([1.0, 2.0, 0.0]), Some([0.5, 3.0, 0.0]), Some([1.5, 3.0, 0.0])));
    }

    /// Points added and removed are counted anew where other rails join the rail.
    #[test]
    fn points_added_and_removed_keep_joins() {
        let a = rail(10, false, vec![point(1, [0.0; 3], &[(20, 0)]), point(2, [1.0, 0.0, 0.0], &[]), point(3, [2.0, 0.0, 0.0], &[(20, 1)])]);
        let b = rail(20, false, vec![point(4, [0.0; 3], &[(10, 0)]), point(5, [2.0, 0.0, 0.0], &[(10, 2)])]);
        let rails = vec![a, b];
        let added = with_point_added(&rails, 10, 0, 99);
        assert_eq!(points(&added[0]).iter().map(|p| hash(p).unwrap()).collect::<Vec<_>>(), [1, 99, 2, 3]);
        assert_eq!(position(&points(&added[0])[1]), Some([0.0; 3]));
        assert!(joins(&added[0], 1).is_empty(), "a copy joins nothing");
        assert_eq!((joins(&added[1], 0), joins(&added[1], 1)), (vec![(10, 0)], vec![(10, 3)]));
        let removed = with_point_removed(&rails, 10, 0);
        assert_eq!(points(&removed[0]).len(), 2);
        assert!(points(&removed[1])[0].get("Connections").is_none(), "a join to a point gone goes, and the field with the last");
        assert_eq!(joins(&removed[1], 1), [(10, 1)]);
        assert_eq!(with_point_removed(&with_point_added(&rails, 10, 1, 99), 10, 2), rails);
    }
}
