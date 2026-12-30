// engine::component::ModelBind: an actor held by another (ModelBindParam): bound to the other's actor, model or bone,
// placed by an offset in what it is bound to (world = bound-to * offset) each time the actor's transform is updated.
// Whoever binds it gives the offset (the param's DefaultOffset / DefaultRotation, or its own); a new bind starts from the
// param's defaults again.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::engines::modulesystem::engine::actor::actor_link::ActorLink;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it: the actor's component table and its size (where known), the component's slot, its vtable
/// (main + offset), the link to what it is bound to and the link's handle id (none: !0), its offset matrix (3x4 by rows),
/// the bone's name (a string's pointer), the bind type and the flags (bit 0 IsEntityBind).
pub struct At {
    pub components: u64,
    pub component_count: Option<u64>,
    pub slot: u64,
    pub vtable: usize,
    pub bound: u64,
    pub bound_to: u64,
    pub offset: u64,
    pub bone: u64,
    pub bind_type: u64,
    pub flags: u64,
    /// bind(component, request) and unbind(component) (main + offset); where whoever binds it binds it again on its own,
    /// why it is not bound by the editor.
    pub bind: Result<(usize, usize), &'static str>,
}

pub static AT: Given<At> = Given::new();

/// BindType, as ModelBindParam names them.
pub const BIND_TYPES: [&str; 6] = ["RotTrans", "RotYOnlyTrans", "ScaleRotTrans", "Trans", "TransModelRot", "MultiBone"];

/// The ModelBind of `actor`, bound or not.
pub fn of(actor: u64) -> Option<u64> {
    let a = AT.get()?;
    if let Some(count) = a.component_count {
        if read_u32(actor + count)? as u64 <= a.slot {
            return None;
        }
    }
    let c = read_u64(read_u64(actor + a.components)? + a.slot * 8).filter(|&c| c != 0)?;
    (read_u64(c)? == in_main(a.vtable) as u64).then_some(c)
}

/// The ModelBind of `actor` while it is bound: its component.
pub fn bound(actor: u64) -> Option<u64> {
    let a = AT.get()?;
    of(actor).filter(|&c| read_u32(c + a.bound_to).is_some_and(|id| id != !0))
}

/// Where its offset matrix is.
pub fn offset(component: u64) -> Option<u64> {
    Some(component + AT.get()?.offset)
}

/// An actor attached to another (held, worn, carried): the matrix placing it in what it hangs from (3x4 by rows: world =
/// what it hangs from * this), and where it is in the world now (3x4).
#[derive(Clone, Copy)]
pub struct Attached {
    pub offset: u64,
    pub world: [f32; 12],
}

/// A version's own ways of attaching (beyond the engine's ModelBind): what an actor is attached by, if anything.
pub static ATTACHED: Given<fn(u64) -> Option<Attached>> = Given::new();

/// What `actor` is attached by: the engine's ModelBind while it is bound, else the version's own.
pub fn attached(actor: u64) -> Option<Attached> {
    use crate::profile::engines::modulesystem::engine::actor::actor::Actor;
    if let Some(offset) = bound(actor).and_then(offset) {
        let (p, r) = (Actor(actor).position()?, Actor(actor).rotation()?);
        let world = std::array::from_fn(|i| if i % 4 == 3 { p[i / 4] } else { r[i / 4 * 3 + i % 4] });
        return Some(Attached { offset, world });
    }
    ATTACHED.get()?(actor)
}

/// What it is bound to, as its fields hold it.
#[derive(Clone, Debug, PartialEq)]
pub struct Bind {
    /// The actor (none: not bound, or gone).
    pub actor: Option<u64>,
    /// The bone (empty: the model itself).
    pub bone: String,
    pub bind_type: u32,
    pub entity: bool,
    pub offset: [f32; 12],
}

pub fn read(component: u64) -> Option<Bind> {
    let a = AT.get()?;
    let bone = read_u64(component + a.bone).filter(|&p| p != 0).and_then(|p| crate::guest::memory::read_cstr(p, 128)).unwrap_or_default();
    Some(Bind {
        actor: ActorLink(component + a.bound).actor(),
        bone,
        bind_type: read_u32(component + a.bind_type)?,
        entity: read_u32(component + a.flags)? & 1 != 0,
        offset: crate::profile::libs::sead::transform::read34(component + a.offset)?,
    })
}

/// Why the editor does not bind it, if it does not.
pub fn not_bindable() -> Option<&'static str> {
    match AT.get().map(|a| a.bind) {
        None => Some("not known in this version"),
        Some(Err(why)) => Some(why),
        Some(Ok(_)) => None,
    }
}

/// The bind request.
#[repr(C)]
struct Request {
    actor: u64,
    link: u64,
    bone: u64,
    set_bone: u8,
    _pad: [u8; 7],
    bind_type: i32,
    entity: u8,
    set_entity: u8,
    offset: [f32; 12],
    rotation: [f32; 3],
    translation: [f32; 3],
    dependency: u8,
    flags: [u8; 3],
}

/// Binds it as `to` says (to no actor: unbinds it), with the game's bind, which lets go of what it was bound to first,
/// and makes the new one what its update waits for, as its owners' binds do. On the game's main thread.
pub fn write(component: u64, to: &Bind) -> Result<(), String> {
    if let Some(why) = not_bindable() {
        return Err(why.to_string());
    }
    let Some(Ok((bind, unbind))) = AT.get().map(|a| a.bind) else { return Err("not known".to_string()) };
    let Some(actor) = to.actor else {
        // SAFETY: the game's unbind, of a live component, on its main thread.
        unsafe { crate::guest::call(in_main(unbind) as usize, &[component]) };
        return Ok(());
    };
    let bone = std::ffi::CString::new(to.bone.as_str()).map_err(|_| "a bone name has no zero bytes".to_string())?;
    let r = Request {
        actor,
        link: 0,
        bone: bone.as_ptr() as u64,
        set_bone: 1,
        _pad: [0; 7],
        bind_type: to.bind_type as i32,
        entity: to.entity as u8,
        set_entity: 1,
        offset: to.offset,
        rotation: [f32::NAN; 3],
        translation: [f32::NAN; 3],
        dependency: 1,
        flags: [0; 3],
    };
    // SAFETY: the game's bind, of a live component and a live actor, on its main thread; the request and the name outlive
    // the call.
    unsafe { crate::guest::call(in_main(bind) as usize, &[component, &raw const r as u64]) };
    match read(component) {
        Some(b) if b.actor == Some(actor) => Ok(()),
        _ => Err("the game did not bind it".to_string()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_request_is_laid_out_as_the_games() {
        assert_eq!(std::mem::offset_of!(super::Request, bind_type), 0x20);
        assert_eq!(std::mem::offset_of!(super::Request, entity), 0x24);
        assert_eq!(std::mem::offset_of!(super::Request, offset), 0x28);
        assert_eq!(std::mem::offset_of!(super::Request, rotation), 0x58);
        assert_eq!(std::mem::offset_of!(super::Request, translation), 0x64);
        assert_eq!(std::mem::offset_of!(super::Request, dependency), 0x70);
        assert!(std::mem::size_of::<super::Request>() >= 0x74);
    }
}
