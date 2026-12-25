// evfl: EventFlow files (.bfevfl). A file holds flowcharts (and timelines); a flowchart has actors (each with the actions
// and queries it offers), events (actions, switches on a query, forks with their join, joins and subflows into another
// flowchart) and entry points (each naming its first event). Offsets in the file are from its start, strings are a
// length (u16) and the characters, dictionaries ("DIC ") name the entries of an array in order.

type R<T> = Result<T, String>;

const NONE: u16 = 0xffff;

#[derive(Clone, Debug)]
pub struct Actor {
    pub name: String,
    pub secondary: String,
    pub actions: Vec<String>,
    pub queries: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Action { actor: u16, action: u16, next: Option<u16> },
    Switch { actor: u16, query: u16, cases: Vec<(u32, u16)> },
    Fork { forks: Vec<u16>, join: u16 },
    Join { next: Option<u16> },
    SubFlow { flowchart: String, entry_point: String, next: Option<u16> },
}

#[derive(Clone, Debug)]
pub struct Event {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub struct EntryPoint {
    pub name: String,
    pub main: Option<u16>,
}

#[derive(Clone, Debug)]
pub struct Flowchart {
    pub name: String,
    pub actors: Vec<Actor>,
    pub events: Vec<Event>,
    pub entry_points: Vec<EntryPoint>,
}

struct File<'a>(&'a [u8], u64);

impl File<'_> {
    fn bytes<const N: usize>(&self, at: u64) -> R<[u8; N]> {
        let at = at as usize;
        self.0.get(at..at + N).map(|b| b.try_into().unwrap()).ok_or_else(|| format!("offset {at:#x} past the file"))
    }
    fn u16(&self, at: u64) -> R<u16> {
        Ok(u16::from_le_bytes(self.bytes(at)?))
    }
    fn u32(&self, at: u64) -> R<u32> {
        Ok(u32::from_le_bytes(self.bytes(at)?))
    }
    fn u64(&self, at: u64) -> R<u64> {
        Ok(u64::from_le_bytes(self.bytes(at)?))
    }
    /// An offset, or an address the loaded file was relocated to.
    fn ptr(&self, at: u64) -> R<u64> {
        let v = self.u64(at)?;
        Ok(if v >= self.1 && self.1 != 0 { v - self.1 } else { v })
    }
    fn string(&self, at: u64) -> R<String> {
        if at == 0 {
            return Ok(String::new());
        }
        let n = self.u16(at)? as usize;
        let s = self.0.get(at as usize + 2..at as usize + 2 + n).ok_or("a string past the file")?;
        Ok(String::from_utf8_lossy(s).into_owned())
    }
    fn string_at(&self, at: u64) -> R<String> {
        self.string(self.ptr(at)?)
    }
    fn names(&self, dict: u64) -> R<Vec<String>> {
        if dict == 0 {
            return Ok(Vec::new());
        }
        if &self.bytes::<4>(dict)? != b"DIC " {
            return Err(format!("no dictionary at {dict:#x}"));
        }
        let n = self.u32(dict + 4)? as u64;
        (1..=n).map(|i| self.string_at(dict + 8 + 0x10 * i + 8)).collect()
    }
}

fn index(v: u16) -> Option<u16> {
    (v != NONE).then_some(v)
}

/// The flowcharts of a .bfevfl file, as read or where the game loaded it.
pub fn flowcharts(data: &[u8]) -> R<Vec<Flowchart>> {
    let f = File(data, data.as_ptr() as u64);
    if data.get(..6) != Some(b"BFEVFL") {
        return Err("not an EventFlow file".into());
    }
    let (count, array) = (f.u16(0x20)? as u64, f.ptr(0x28)?);
    (0..count).map(|i| flowchart(&f, f.ptr(array + 8 * i)?)).collect()
}

fn flowchart(f: &File, at: u64) -> R<Flowchart> {
    if &f.bytes::<4>(at)? != b"EVFL" {
        return Err(format!("no flowchart at {at:#x}"));
    }
    let (actor_count, event_count, entry_count) = (f.u16(at + 0x10)? as u64, f.u16(at + 0x16)? as u64, f.u16(at + 0x18)? as u64);
    let (actors_at, events_at, entry_names, entries_at) = (f.ptr(at + 0x28)?, f.ptr(at + 0x30)?, f.ptr(at + 0x38)?, f.ptr(at + 0x40)?);
    let mut actors = Vec::new();
    for i in 0..actor_count {
        let a = actors_at + 0x38 * i;
        let (actions, queries) = (f.ptr(a + 0x18)?, f.ptr(a + 0x20)?);
        let (na, nq) = (f.u16(a + 0x30)? as u64, f.u16(a + 0x32)? as u64);
        actors.push(Actor {
            name: f.string_at(a)?,
            secondary: f.string_at(a + 8)?,
            actions: (0..na).map(|k| f.string_at(actions + 8 * k)).collect::<R<_>>()?,
            queries: (0..nq).map(|k| f.string_at(queries + 8 * k)).collect::<R<_>>()?,
        });
    }
    let mut events = Vec::new();
    for i in 0..event_count {
        let e = events_at + 0x28 * i;
        let kind = match f.bytes::<1>(e + 8)?[0] {
            0 => Kind::Action { next: index(f.u16(e + 0xa)?), actor: f.u16(e + 0xc)?, action: f.u16(e + 0xe)? },
            1 => {
                let (n, cases) = (f.u16(e + 0xa)? as u64, f.ptr(e + 0x18)?);
                let cases = (0..n).map(|c| Ok((f.u32(cases + 8 * c)?, f.u16(cases + 8 * c + 4)?))).collect::<R<_>>()?;
                Kind::Switch { actor: f.u16(e + 0xc)?, query: f.u16(e + 0xe)?, cases }
            }
            2 => {
                let (n, forks) = (f.u16(e + 0xa)? as u64, f.ptr(e + 0x10)?);
                Kind::Fork { join: f.u16(e + 0xc)?, forks: (0..n).map(|k| f.u16(forks + 2 * k)).collect::<R<_>>()? }
            }
            3 => Kind::Join { next: index(f.u16(e + 0xa)?) },
            4 => Kind::SubFlow { next: index(f.u16(e + 0xa)?), flowchart: f.string_at(e + 0x18)?, entry_point: f.string_at(e + 0x20)? },
            t => return Err(format!("event {i}: type {t}")),
        };
        events.push(Event { name: f.string_at(e)?, kind });
    }
    let names = f.names(entry_names)?;
    let entry_points = (0..entry_count)
        .map(|i| Ok(EntryPoint { name: names.get(i as usize).cloned().unwrap_or_default(), main: index(f.u16(entries_at + 0x20 * i + 0x1c)?) }))
        .collect::<R<_>>()?;
    Ok(Flowchart { name: f.string_at(at + 0x20)?, actors, events, entry_points })
}

impl Flowchart {
    /// What an event does, as a line: the actor's action or query, the fork, the subflow.
    pub fn describe(&self, event: &Event) -> String {
        let actor = |a: u16| self.actors.get(a as usize);
        match &event.kind {
            Kind::Action { actor: a, action, .. } => {
                let a = actor(*a);
                format!("{}: {}", a.map_or("?", |a| &a.name), a.and_then(|a| a.actions.get(*action as usize)).map_or("?", |s| s))
            }
            Kind::Switch { actor: a, query, .. } => {
                let a = actor(*a);
                format!("{}: {}?", a.map_or("?", |a| &a.name), a.and_then(|a| a.queries.get(*query as usize)).map_or("?", |s| s))
            }
            Kind::Fork { forks, .. } => format!("fork into {}", forks.len()),
            Kind::Join { .. } => "join".into(),
            Kind::SubFlow { flowchart, entry_point, .. } => {
                if flowchart.is_empty() {
                    format!("run {entry_point}")
                } else {
                    format!("run {flowchart} / {entry_point}")
                }
            }
        }
    }

    /// The events an event leads to, with what each is for (a case's value, a branch).
    pub fn next(&self, event: &Event) -> Vec<(String, u16)> {
        match &event.kind {
            Kind::Action { next, .. } | Kind::Join { next } | Kind::SubFlow { next, .. } => next.map(|n| (String::new(), n)).into_iter().collect(),
            Kind::Switch { cases, .. } => cases.iter().map(|(v, e)| (format!("= {v}"), *e)).collect(),
            Kind::Fork { forks, join } => forks.iter().map(|e| ("branch".to_string(), *e)).chain([("then".to_string(), *join)]).collect(),
        }
    }
}
