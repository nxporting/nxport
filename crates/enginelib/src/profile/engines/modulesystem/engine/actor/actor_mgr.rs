// engine::actor::ActorMgr: the live actors: its registry of every actor (by type, each type's in the order they came),
// and its lists of those about to change state.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::guest::memory::{load, read_u32, read_u64};
use crate::profile::given::{in_main, Given};

use super::actor::Actor;

/// The game's ActorMgr.
#[derive(Clone, Copy)]
pub struct ActorMgr(u64);

/// More than there ever are.
const MAX: usize = 4096;

impl ActorMgr {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.instance)).and_then(read_u64).filter(|&m| m != 0).map(Self)
    }

    // Members.

    /// How many actors its registry holds.
    pub fn count(&self) -> Option<u32> {
        read_u32(self.0 + AT.get()?.registry_count)
    }

    /// Every actor its registry holds (not the systems' processes in it), under the registry's lock, as the game's own code takes it.
    /// # Safety
    /// On one of the game's threads.
    pub unsafe fn each(&self, mut f: impl FnMut(Actor)) {
        let Some(at) = AT.get() else { return };
        let base = crate::guest::loader::main_base();
        let lock = self.0 + at.registry_mutex;
        crate::guest::call(base + at.registry_lock, &[lock]);
        // A tree with a node per type; each node is its first actor's, and that actor's chain holds the type's others.
        let count = load::<u32>(self.0 + at.registry_count) as usize;
        let (mut seen, mut nodes) = (0, vec![load::<u64>(self.0 + at.registry_root)]);
        while let Some(node) = nodes.pop() {
            if node == 0 || seen >= count {
                continue;
            }
            nodes.extend([load::<u64>(node + at.node_left), load::<u64>(node + at.node_right)]);
            let mut chain = node - at.actor_type_node + at.actor_chain;
            while chain != 0 && seen < count {
                let actor = Actor(chain - at.actor_chain);
                if actor.is_actor() {
                    f(actor);
                }
                seen += 1;
                chain = load::<u64>(chain + at.chain_next);
            }
        }
        crate::guest::call(base + at.registry_unlock, &[lock]);
    }

    /// Whether its registry holds `actor`: the registry is walked once for each change of it (`changes`), not at each ask.
    /// # Safety
    /// On one of the game's threads.
    pub unsafe fn holds(&self, actor: u64) -> bool {
        self.listed(|l| l.actors.contains(&actor))
    }

    /// The live actor whose word at `link` is `target`: where an older form of PreActor has no pointer to its actor, the
    /// actor that points at it. Read once for each change of the registry.
    /// # Safety
    /// On one of the game's threads.
    pub unsafe fn pointing_at(&self, link: u64, target: u64) -> Option<u64> {
        {
            let mut links = LINKS.lock().unwrap();
            if !links.contains(&link) {
                links.push(link);
                *LISTED.lock().unwrap() = None;
            }
        }
        self.listed(|l| l.pointing.get(&(link, target)).copied())
    }

    /// `f` over the actors of the registry as of its last change, listed again when it changed.
    unsafe fn listed<R>(&self, f: impl FnOnce(&Listed) -> R) -> R {
        let mut listed = LISTED.lock().unwrap();
        let now = CHANGES.load(Ordering::Relaxed);
        if listed.as_ref().is_none_or(|l| l.at != now || l.mgr != self.0) {
            // Read before the walk: a change during it lists again at the next ask.
            let mut made = Listed { at: now, mgr: self.0, actors: Default::default(), pointing: Default::default() };
            let links: Vec<u64> = LINKS.lock().unwrap().clone();
            self.each(|a| {
                made.actors.insert(a.0);
                for &link in &links {
                    if let Some(to) = read_u64(a.0 + link) {
                        made.pointing.entry((link, to)).or_insert(a.0);
                    }
                }
            });
            *listed = Some(made);
        }
        f(listed.as_ref().unwrap())
    }

    /// The map entities of the live actors made from one: their PreActors with the actors' places, or, where the
    /// PlacementMgr keeps records, the records with the entities' places.
    /// # Safety
    /// On one of the game's threads.
    pub unsafe fn placed(&self) -> Vec<crate::profile::engines::modulesystem::engine::banc::pre_actor::Spawned> {
        use crate::profile::engines::modulesystem::engine::banc::{placement_mgr, placement_mgr::PlacementMgr, pre_actor::{PreActor, Spawned}};
        let mut out = Vec::new();
        if let Some(slots) = PlacementMgr::instance().map(|m| m.slots()) {
            self.each(|a| out.extend(PreActor::of_live_actor(a.0, &slots)));
        } else if placement_mgr::RECORD_AT.get().is_some() {
            // Versions whose PlacementMgr keeps records: the record stands for the entity.
            self.each(|a| {
                out.extend(placement_mgr::entity_of_actor(a.0).map(|e| Spawned {
                    pre_actor: e.record,
                    hash: e.hash,
                    type_name: e.type_name,
                    position: e.translate,
                }))
            });
        }
        out.sort_by(|a, b| a.type_name.cmp(&b.type_name));
        out
    }

    /// The actors about to change state (its three lists).
    pub fn changing(&self) -> Vec<Actor> {
        let mut found = Vec::new();
        let Some(at) = AT.get() else { return found };
        for list in at.lists.iter().map(|o| self.0 + o) {
            // Each list keeps the offset of its node in an actor.
            let Some(node_at) = read_u32(list + at.list_node) else { continue };
            let mut node = read_u64(list);
            while let Some(n) = node.filter(|&n| n != 0 && n != list && found.len() < MAX) {
                found.push(Actor(n.wrapping_sub(node_at as i32 as i64 as u64)));
                node = read_u64(n);
            }
        }
        found
    }
}

/// The registry's actors as listed at one of its changes.
struct Listed {
    at: u64,
    mgr: u64,
    actors: std::collections::HashSet<u64>,
    /// The actors by what one of the words asked for (`pointing_at`) points at.
    pointing: std::collections::HashMap<(u64, u64), u64>,
}

static LISTED: std::sync::Mutex<Option<Listed>> = std::sync::Mutex::new(None);
/// The words `pointing_at` has been asked about.
static LINKS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// How many times the game has registered or unregistered an actor so far: what was listed of the registry is current
/// while this is unchanged.
pub fn changes() -> u64 {
    CHANGES.load(Ordering::Relaxed)
}

static CHANGES: AtomicU64 = AtomicU64::new(0);
static REGISTER: AtomicUsize = AtomicUsize::new(0);
static UNREGISTER: AtomicUsize = AtomicUsize::new(0);

// Hooks: the registry's one call that registers an actor (as it is made) and its one call that unregisters it (as it is
// freed) now go through registered / unregistered, which count them.

/// Sets this up for the game, before its code runs.
#[cfg(nx_runtime)]
pub unsafe fn install(base: usize, mem_space: &mut crate::guest::loader::GuestMemorySpace) {
    let Some(at) = AT.get() else { return };
    // Each site keeps the game's own form of the call: a call (BL), or a tail call (B).
    const BL: u32 = 0x9400_0000;
    const B: u32 = 0x1400_0000;
    let call = |from: usize, to: usize| {
        let kind = if std::ptr::read((base + from) as *const u32) & 0xfc00_0000 == B { B } else { BL };
        (kind, kind | ((to as i64 - from as i64) >> 2) as u32 & 0x03ff_ffff)
    };
    REGISTER.store(base + at.register, Ordering::Relaxed);
    UNREGISTER.store(base + at.unregister, Ordering::Relaxed);
    for (site, to, hook) in [
        (at.register_call, at.register, crate::hle!(registered(_, _)) as *const ()),
        (at.unregister_call, at.unregister, crate::hle!(unregistered(_, _)) as *const ()),
    ] {
        let (kind, expected) = call(site, to);
        if let Err(e) = crate::guest::hook::replace_with_call(base, mem_space, site, &[expected], vec![kind], 0, hook) {
            println!("[!] Actors: main+{site:#x}: {e}");
        }
    }
}

#[cfg(nx_runtime)]
unsafe extern "C" fn registered(registry: u64, actor: u64) -> u64 {
    let r = crate::guest::call(REGISTER.load(Ordering::Relaxed), &[registry, actor]);
    CHANGES.fetch_add(1, Ordering::Relaxed);
    r
}

#[cfg(nx_runtime)]
unsafe extern "C" fn unregistered(registry: u64, actor: u64) -> u64 {
    let r = crate::guest::call(UNREGISTER.load(Ordering::Relaxed), &[registry, actor]);
    CHANGES.fetch_add(1, Ordering::Relaxed);
    r
}

/// Where a version keeps it (main + offset) and its members.
pub struct At {
    /// Points at the static pointer to it.
    pub instance: usize,
    pub lists: &'static [u64],
    pub list_node: u64,
    /// Its registry's one call to register an actor, and that function; its one call to unregister one, and that
    /// function; the registry's lock and unlock (imported functions) and where its mutex is in it.
    pub register_call: usize,
    pub register: usize,
    pub unregister_call: usize,
    pub unregister: usize,
    pub registry_lock: usize,
    pub registry_unlock: usize,
    pub registry_mutex: u64,
    /// The registry's actor count and the root of its tree of types (a key per type); a tree node's children; in an actor,
    /// its node of the tree (for the first of its type), its place in its type's chain, and that place's link to the next.
    pub registry_count: u64,
    pub registry_root: u64,
    pub node_left: u64,
    pub node_right: u64,
    pub actor_type_node: u64,
    pub actor_chain: u64,
    pub chain_next: u64,
}

pub static AT: Given<At> = Given::new();
