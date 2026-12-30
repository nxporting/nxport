// The engine's ModelBind as the editor shows it: what it is bound to and how, by ModelBindParam's names, changed through
// the game's bind and unbind (a bind starts from the param's defaults and takes the request's values over them).

use crate::profile::engines::modulesystem::engine::component::component_view::{Field, Value, View, Viewer};
use crate::profile::engines::modulesystem::engine::component::model_bind::{self, Bind, BIND_TYPES};

pub static VIEWER: Viewer = Viewer { view, set };

const ACTOR: &str = "Actor";
const BONE: &str = "TargetBoneName";
const BIND_TYPE: &str = "BindType";
const ENTITY: &str = "IsEntityBind";
const OFFSET: &str = "Offset";

fn view(actor: u64) -> Option<View> {
    let b = model_bind::read(model_bind::of(actor)?)?;
    let edit = model_bind::not_bindable().map_or(Ok(()), |why| Err(why.to_string()));
    let bound = b.actor.is_some();
    // Bone, type, flag and offset are the bind's: changed with it bound.
    let of_bind = if bound { edit.clone() } else { Err("not bound".to_string()) };
    let bind_type = (b.bind_type as usize).min(BIND_TYPES.len() - 1);
    Some(View {
        component: "ModelBind",
        fields: vec![
            Field { name: ACTOR.to_string(), value: Value::Actor(b.actor), edit },
            Field { name: BONE.to_string(), value: Value::Text(b.bone), edit: of_bind.clone() },
            Field { name: BIND_TYPE.to_string(), value: Value::Choice(bind_type, &BIND_TYPES), edit: of_bind.clone() },
            Field { name: ENTITY.to_string(), value: Value::Bool(b.entity), edit: of_bind.clone() },
            Field { name: OFFSET.to_string(), value: Value::Matrix(b.offset), edit: of_bind },
        ],
        holds: Vec::new(),
        held_by: b.actor,
    })
}

fn set(actor: u64, field: &str, to: &Value) -> Result<(), String> {
    let c = model_bind::of(actor).ok_or("it has no ModelBind")?;
    let mut b: Bind = model_bind::read(c).ok_or("its ModelBind cannot be read")?;
    match (field, to) {
        (ACTOR, Value::Actor(a)) => b.actor = *a,
        (BONE, Value::Text(t)) => b.bone = t.clone(),
        (BIND_TYPE, Value::Choice(k, _)) if *k < BIND_TYPES.len() => b.bind_type = *k as u32,
        (ENTITY, Value::Bool(v)) => b.entity = *v,
        (OFFSET, Value::Matrix(m)) => b.offset = *m,
        _ => return Err(format!("{field} does not take that")),
    }
    model_bind::write(c, &b)
}
