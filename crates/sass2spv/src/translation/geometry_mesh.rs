// A geometry stage on Metal, which has no geometry stage: its body runs inside a mesh function (one input primitive per
// threadgroup; metalshaderlib's geometry_mesh writes that function). The stage reads its input vertices from, and appends
// its output vertices to, two arrays of words in thread memory; this is their layout.

use crate::ir::{IoVariable, StorageKind};
use crate::translation::definitions::IoUsage;
use crate::types::OutputTopology;

/// Storage buffer bindings that stand for the two arrays (no Metal buffer index is this high).
pub const INPUT_BINDING: i32 = 100;
pub const OUTPUT_BINDING: i32 = 101;

/// Words before the first output record: the number of vertices emitted, then whether the next one starts a strip.
pub const OUTPUT_HEADER: i32 = 2;

/// One word of a vertex record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordWord {
    pub io: IoVariable,
    pub location: i32,
    pub component: i32,
}

#[derive(Clone, Debug)]
pub struct GeometryMesh {
    /// Vertices of an input primitive (adjacency included).
    pub input_vertices: i32,
    /// The words of an input vertex; vertex v's word w is at v * input.len() + w.
    pub input: Vec<RecordWord>,
    /// The words of an output vertex. Vertex n is at OUTPUT_HEADER + n * (output.len() + 1): whether it starts a strip,
    /// then these words. Vertices past max_output_vertices are dropped by the GPU: they all land in one spare record.
    pub output: Vec<RecordWord>,
    pub max_output_vertices: i32,
    pub invocations: i32,
    pub output_topology: OutputTopology,
}

impl GeometryMesh {
    pub fn new(input: IoUsage, output: IoUsage, input_vertices: i32, max_output_vertices: i32, invocations: i32, output_topology: OutputTopology) -> GeometryMesh {
        GeometryMesh {
            input_vertices,
            input: record(input),
            output: record(output),
            max_output_vertices,
            invocations: invocations.max(1),
            output_topology,
        }
    }

    pub fn input_words(&self) -> i32 {
        self.input_vertices * self.input.len() as i32
    }

    pub fn output_record_words(&self) -> i32 {
        self.output.len() as i32 + 1
    }

    pub fn output_words(&self) -> i32 {
        OUTPUT_HEADER + (self.max_output_vertices + 1) * self.output_record_words()
    }

    pub fn word(&self, storage: StorageKind, io: IoVariable, location: i32, component: i32) -> Option<i32> {
        let words = if storage == StorageKind::Input { &self.input } else { &self.output };
        words.iter().position(|w| *w == RecordWord { io, location, component }).map(|i| i as i32)
    }
}

/// Position, point size, the written clip distances, layer and viewport index, then four words per user attribute.
fn record(usage: IoUsage) -> Vec<RecordWord> {
    let mut words = Vec::new();
    let mut add = |io, location, component| words.push(RecordWord { io, location, component });
    for c in 0..4 {
        add(IoVariable::Position, 0, c);
    }
    add(IoVariable::PointSize, 0, 0);
    for c in (0..8).filter(|c| usage.clip_distances_written as u32 & (1 << c) != 0) {
        add(IoVariable::ClipDistance, 0, c);
    }
    if usage.uses_rt_layer() {
        add(IoVariable::Layer, 0, 0);
    }
    if usage.uses_viewport_index() {
        add(IoVariable::ViewportIndex, 0, 0);
    }
    for location in (0..32).filter(|l| usage.user_defined_map as u32 & (1 << l) != 0) {
        for c in 0..4 {
            add(IoVariable::UserDefined, location, c);
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translation::definitions::FeatureFlags;

    #[test]
    fn records_hold_builtins_then_attributes() {
        let input = IoUsage::new(FeatureFlags::NONE, 0, 0b101);
        let output = IoUsage::new(FeatureFlags::RT_LAYER, 0b11, 0b1);
        let g = GeometryMesh::new(input, output, 3, 4, 1, OutputTopology::TriangleStrip);
        assert_eq!(g.word(StorageKind::Input, IoVariable::Position, 0, 3), Some(3));
        assert_eq!(g.word(StorageKind::Input, IoVariable::UserDefined, 0, 0), Some(5));
        assert_eq!(g.word(StorageKind::Input, IoVariable::UserDefined, 1, 0), None);
        assert_eq!(g.word(StorageKind::Input, IoVariable::UserDefined, 2, 1), Some(10));
        assert_eq!(g.input_words(), 39);
        assert_eq!(g.word(StorageKind::Output, IoVariable::ClipDistance, 0, 1), Some(6));
        assert_eq!(g.word(StorageKind::Output, IoVariable::Layer, 0, 0), Some(7));
        assert_eq!(g.word(StorageKind::Output, IoVariable::UserDefined, 0, 0), Some(8));
        assert_eq!(g.output_words(), 2 + 5 * 13);
    }
}
