// What the collision viewer shows of itself to the tools: the entities (what collides) and the sensors (volumes that only
// overlap), each by what its bodies are for and by layer, with how many bodies there are.

use super::*;
use crate::profile::engines::modulesystem::engine::banc::pre_actor::PreActor;
use crate::profile::libs::sead::hostio::{Context, PropertyEvent, Reflexible};

pub struct PhysicsDraw;

pub enum Property {
    Picking,
    HitsOf(Option<HitsOf>),
    World(usize),
    Kind(Kind),
    Layer(usize, u32),
}

/// The worlds, what is in them, and what that means.
const WORLD_NAMES: [(&str, &str); WORLDS] = [
    ("Entities", "What collides and is simulated (world 0)"),
    ("Sensors", "Volumes that overlap others and never push (world 1)"),
];

impl Reflexible for PhysicsDraw {
    type Property = Property;

    fn gen_message(&self, ctx: &mut Context<Property>) {
        if !shown() {
            ctx.note("Collision is hidden (View > Draw collision).");
            return;
        }
        ctx.check_box(Property::Picking, "Click picks collision", "", picking());
        if let Some(hit) = last_hit() {
            ctx.text(&describe(&hit));
        }
        let all_layers: [_; WORLDS] = std::array::from_fn(layers);
        let name = |of: Option<HitsOf>| match of {
            None => "Everything".to_string(),
            Some(HitsOf::Picked) => "What the clicked body hits".to_string(),
            Some(HitsOf::Layer(w, l)) => {
                let layer = all_layers[w].get(l as usize).map_or("", |l| l.0.as_str());
                format!("What {layer} hits{}", if w == 0 { "" } else { " (sensor)" })
            }
        };
        let picked = last_hit().map(|_| HitsOf::Picked);
        let of_layers = (0..WORLDS).flat_map(|w| (0..all_layers[w].len() as u32).map(move |l| HitsOf::Layer(w, l)));
        let all = std::iter::once(None).chain(picked.map(Some)).chain(of_layers.map(Some));
        let about = "Only the bodies the game's collision filter lets it hit.";
        ctx.combo_box("Show", about, &name(hits_of()), all.map(|of| (Property::HitsOf(of), name(of))));
        ctx.separator();
        ctx.scrolled(|ctx| {
            for (world, (name, about)) in WORLD_NAMES.into_iter().enumerate() {
                ctx.check_box(Property::World(world), name, about, world_shown(world));
                ctx.under(world_shown(world), |ctx| {
                    for kind in Kind::ALL.into_iter().filter(|k| k.world() == world) {
                        let (label, about) = kind_label(kind);
                        ctx.colors(&kind_colors(kind));
                        ctx.check_box(Property::Kind(kind), &format!("{label}  ({})", kind_count(kind)), about, kind_shown(kind));
                    }
                    ctx.group(&format!("Layers ({})", all_layers[world].len()), |ctx| {
                        for (i, (layer, color, count, hidden)) in all_layers[world].iter().enumerate() {
                            // Black is no colour: the body's kind gives it.
                            ctx.colors(if color[..3] == [0.0; 3] { &[] } else { std::slice::from_ref(color) });
                            ctx.check_box(Property::Layer(world, i as u32), &format!("{layer}  ({count})"), "", !hidden);
                        }
                    });
                });
            }
        });
    }

    fn listen_property_event(&mut self, event: PropertyEvent<Property>) {
        match event {
            PropertyEvent::Checked(Property::Picking, on) => set_picking(on),
            PropertyEvent::Checked(Property::World(world), on) => show_world(world, on),
            PropertyEvent::Checked(Property::Kind(kind), on) => show_kind(kind, on),
            PropertyEvent::Checked(Property::Layer(world, layer), on) => set_layer_hidden(world, layer, !on),
            PropertyEvent::Chosen(Property::HitsOf(of)) => set_hits_of(of),
            _ => {}
        }
    }
}

/// What a click met.
fn describe(hit: &Hit) -> String {
    let owner = hit.owner.and_then(|o| PreActor(o).type_name());
    let kind = hit.kind.map_or(String::new(), |k| format!("{}, ", kind_label(k).0));
    let layer = hit.sub_layer.as_ref().map_or(hit.layer.clone(), |s| format!("{} / {s}", hit.layer));
    let of = match (owner, &hit.actor) {
        (Some(n), _) => format!("entry {n}"),
        (None, Some((_, n))) => format!("{n} (made while playing)"),
        (None, None) => "no known owner".to_string(),
    };
    let rest = if hit.at_rest { ", at rest" } else { "" };
    format!("{kind}{layer} at {:.1} m{rest}, {of}", hit.distance)
}

/// A kind of collision body's name, and what it is and how it is drawn.
fn kind_label(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Scenery => ("Static scenery", "The map sections' collision, baked into compounds (solid)"),
        Kind::Static => ("Static bodies", "Objects' own bodies that stay in place (solid)"),
        Kind::Dynamic => ("Dynamic bodies", "Moved by the simulation (solid)"),
        Kind::Keyframed => ("Kinematic bodies", "Moved by the game, pushing what they meet (dashed)"),
        Kind::Character => ("Characters", "Bodies in the character layers (solid)"),
        Kind::Helper => ("Air walls", "Invisible walls (dotted)"),
        Kind::Target => ("Targets", "What attacks can hit (dotted)"),
        Kind::Attack => ("Attacks", "What hits targets (dotted)"),
        Kind::Area => ("Areas", "Zones: indoors, water, gloom and others (outlines)"),
        Kind::Chemical => ("Chemistry", "Fire, water, electricity and what they affect (dotted)"),
        Kind::Perception => ("Perception", "What sees and hears, and what can be noticed (dotted)"),
        Kind::Sensor => ("Other sensors", "Sensors in any other layer (dotted)"),
    }
}
