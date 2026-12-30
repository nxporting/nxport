// spl::PlayerCustomPart: a piece of gear (hat, clothes, shoes) a player or an NPC player wears. Gear is not bound with
// the engine's ModelBind: a hat's model (PlayerCustomHead) sits at the wearer's head bone times the hat's bind matrix,
// which the part builds from its gear parameters (GearHeadParamSet ManualBindSRT / VariationSRT) when gear or hair
// changes, and an NPC player's every update. Splatoon 3 1.0.0.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::engines::modulesystem::engine::component::model_bind::Attached;
use crate::profile::libs::sead::transform::read34;
use crate::profile::given::{in_main, Given};

/// Where a version keeps it.
pub struct At {
    /// The actor's component table and its size, the gear component's slot (offset in the table) and, in it, the part.
    pub components: u64,
    pub component_count: u64,
    pub gear_component: u64,
    pub part: u64,
    /// PlayerCustomHead's vtable (main + offset), its bind matrix and model; a model's world matrix.
    pub head_vtable: usize,
    pub bind: u64,
    pub model: u64,
    pub model_world: u64,
}

pub static AT: Given<At> = Given::new();

/// A worn hat, attached by its bind matrix (its model's world matrix = the head bone's * it).
pub fn attached(actor: u64) -> Option<Attached> {
    let a = AT.get()?;
    if read_u32(actor + a.component_count)? as u64 <= a.gear_component / 8 {
        return None;
    }
    let component = read_u64(read_u64(actor + a.components)? + a.gear_component).filter(|&c| c != 0)?;
    let part = read_u64(component + a.part).filter(|&p| p != 0)?;
    if read_u64(part)? != in_main(a.head_vtable) as u64 || read_u64(part + 0x10)? != actor {
        return None;
    }
    let model = read_u64(part + a.model).filter(|&m| m != 0)?;
    Some(Attached { offset: part + a.bind, world: read34(model + a.model_world)? })
}
