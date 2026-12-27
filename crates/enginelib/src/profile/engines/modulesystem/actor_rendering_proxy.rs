// The actor rendering proxy manager: far-seen objects (the lightroots) are drawn through it. It keeps one group for each
// actor name and, in each, one record for each placed actor it draws: the record names that actor's PreActor and holds the
// model it is drawn with (the placed actor itself does not draw while it has one).
// The binary does not name the classes involved.

use crate::guest::memory::{read_u32, read_u64};
use crate::profile::given::{in_main, Given};

/// Where a version keeps it: the static holding the manager; its groups and their count; a group's records and their
/// count; a record's PreActor and model.
pub struct At {
    pub instance: usize,
    pub group_count: u64,
    pub groups: u64,
    pub group_records_count: u64,
    pub group_records: u64,
    pub record_pre_actor: u64,
    pub record_model: u64,
}

pub static AT: Given<At> = Given::new();

/// The game's manager.
#[derive(Clone, Copy)]
pub struct ActorRenderingProxy(u64);

impl ActorRenderingProxy {
    /// The game's, from the static it keeps it in.
    pub fn instance() -> Option<Self> {
        read_u64(in_main(AT.get()?.instance)).filter(|&m| m != 0).map(Self)
    }

    fn groups(&self) -> impl Iterator<Item = u64> {
        let (count, first) = AT.get().and_then(|a| Some((read_u32(self.0 + a.group_count)? as u64, read_u64(self.0 + a.groups)?))).unwrap_or((0, 0));
        (0..count).filter_map(move |i| read_u64(first + i * 8).filter(|&g| g != 0))
    }

    /// Each placed actor the manager draws: its PreActor and the model its record draws it with.
    pub fn drawn(&self) -> Vec<(u64, u64)> {
        let Some(a) = AT.get() else { return Vec::new() };
        let mut out = Vec::new();
        for group in self.groups() {
            let (Some(count), Some(first)) = (read_u32(group + a.group_records_count), read_u64(group + a.group_records)) else { continue };
            out.extend((0..count as u64).filter_map(|i| {
                let record = read_u64(first + i * 8).filter(|&r| r != 0)?;
                Some((read_u64(record + a.record_pre_actor).filter(|&p| p != 0)?, read_u64(record + a.record_model).filter(|&m| m != 0)?))
            }));
        }
        out
    }
}
