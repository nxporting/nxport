// What bodies are for, and how each kind is drawn.

use super::*;

/// What a body is for.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Kind {
    /// The map sections' static compounds.
    Scenery,
    Static,
    Dynamic,
    Keyframed,
    Character,
    Helper,
    Target,
    Attack,
    Area,
    Chemical,
    Perception,
    /// A sensor in a layer the version gives no role.
    Sensor,
}

/// How a kind's lines are drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Style {
    Solid,
    Dashed,
    Dotted,
    /// Solid, without the edges between triangles of one plane.
    Outline,
}

impl Kind {
    pub const ALL: [Kind; 12] = [
        Kind::Scenery,
        Kind::Static,
        Kind::Dynamic,
        Kind::Keyframed,
        Kind::Character,
        Kind::Helper,
        Kind::Target,
        Kind::Attack,
        Kind::Area,
        Kind::Chemical,
        Kind::Perception,
        Kind::Sensor,
    ];

    /// Its world: the entities' or the sensors'.
    pub fn world(self) -> usize {
        usize::from(self >= Kind::Target)
    }

    /// Its colour, for layers the config gives none.
    pub fn color(self) -> [f32; 4] {
        let [r, g, b] = match self {
            Kind::Scenery => [0.55, 0.55, 0.55],
            Kind::Static => [0.85, 0.85, 0.85],
            Kind::Dynamic => [1.0, 0.8, 0.2],
            Kind::Keyframed => [0.4, 0.9, 0.4],
            Kind::Character => [1.0, 0.45, 0.8],
            Kind::Helper => [0.45, 0.55, 0.7],
            Kind::Target => [0.3, 0.7, 1.0],
            Kind::Attack => [1.0, 0.35, 0.15],
            Kind::Area => [0.7, 0.5, 1.0],
            Kind::Chemical => [0.2, 0.9, 0.8],
            Kind::Perception => [0.95, 0.95, 0.4],
            Kind::Sensor => [0.6, 0.7, 0.8],
        };
        [r, g, b, 1.0]
    }

    pub(super) fn style(self) -> Style {
        match self {
            Kind::Scenery | Kind::Static | Kind::Dynamic | Kind::Character => Style::Solid,
            Kind::Keyframed => Style::Dashed,
            Kind::Area => Style::Outline,
            Kind::Helper | Kind::Target | Kind::Attack | Kind::Chemical | Kind::Perception | Kind::Sensor => Style::Dotted,
        }
    }

    pub(super) fn bit(self) -> usize {
        1 << self as usize
    }
}

/// The version's roles by layer index, looked up by the config's names.
pub(super) struct Roles {
    pub(super) sub_entity: Vec<Option<Kind>>,
    pub(super) entity: Vec<Option<Kind>>,
    pub(super) sensor: Vec<Option<Kind>>,
}

impl Roles {
    pub(super) fn new(at: &At, config: Option<PhiveConfig>) -> Self {
        let of = |which: Layers| -> Vec<Option<Kind>> {
            let role = |name: &str| at.roles.iter().find(|(_, w, names)| *w == which && names.contains(&name)).map(|r| r.0);
            layer_table(config, which).iter().map(|l| role(&l.name)).collect()
        };
        Self { sub_entity: of(Layers::SubEntity), entity: of(Layers::Entity), sensor: of(Layers::Sensor) }
    }

    /// What `body` of world `world` is for: by its sublayer's or layer's role, else what it is made of and how it moves.
    pub(super) fn kind(&self, body: HknpBody, world: usize, layer: u32, scenery: &FxHashSet<u64>) -> Kind {
        let role = |table: &[Option<Kind>], i: u32| table.get(i as usize).copied().flatten();
        if world != 0 {
            return role(&self.sensor, layer).unwrap_or(Kind::Sensor);
        }
        let sub_layer = body.rigid_body().and_then(|r| r.sub_layer(world));
        if let Some(k) = sub_layer.and_then(|s| role(&self.sub_entity, s)).or_else(|| role(&self.entity, layer)) {
            return k;
        }
        if body.shape().is_some_and(|s| scenery.contains(&s.0)) {
            return Kind::Scenery;
        }
        match body.motion_type() {
            Some(MotionType::Dynamic) => Kind::Dynamic,
            Some(MotionType::Keyframed) => Kind::Keyframed,
            _ => Kind::Static,
        }
    }
}

/// A layer's colour, or its kind's where the config gives the layer none (black).
pub(super) fn color_of(layers: &[Vec<(Layer, usize)>; WORLDS], kind: Kind, layer: u32) -> [f32; 4] {
    layers[kind.world()].get(layer as usize).map(|l| l.0.color).filter(|c| c[..3] != [0.0; 3]).unwrap_or(kind.color())
}
