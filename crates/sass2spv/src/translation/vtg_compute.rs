// Vertex / geometry stages run as Metal compute (Metal has no geometry or tessellation stage). Ported from Ryujinx's
// ResourceReservations + the VertexToCompute / GeometryToCompute transforms, with nxnative's host execution (a VS-capture
// pass writes each vertex's outputs to a storage buffer; the geometry stage then runs as a compute kernel reading those
// records and writing an output vertex buffer + index buffer; a reader vertex shader rasterizes the result). This module
// is the binding layout + the per-vertex I/O offset map both sides agree on.
//
// See work/notes/geometry_replay_plan.md for the full design and the nxnative/Ryujinx sources.

use crate::ir::{IoVariable, StorageKind};
use crate::translation::definitions::IoUsage;
use std::collections::HashMap;

/// One capture record word, keyed as Ryujinx's IoDefinition (storage kind + variable + location + component).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct IoKey {
    storage: StorageKind,
    var: IoVariable,
    location: i32,
    component: i32,
}

/// The reserved bindings and the per-vertex record layout for a vertex/geometry stage lowered to compute.
pub struct GeoReservations {
    /// Buffer indices 0..reserved_buffers are the support buffer + these reserved buffers; the game's own buffers start
    /// at reserved_buffers (the accessor numbers them compactly past this, as for a compute kernel).
    pub reserved_buffers: i32,

    /// buffer: vertex-related state the kernels read (counts, base vertex/instance).
    pub vertex_info_cb_binding: i32,
    /// buffer: the VS-capture output (one record per input vertex).
    pub vertex_output_sb_binding: i32,
    /// buffer: the geometry stage's output vertex data.
    pub geometry_vertex_output_sb_binding: i32,
    /// buffer: the geometry stage's output index data (restart-separated runs).
    pub geometry_index_output_sb_binding: i32,

    /// Record words per input vertex (the VS-capture output stride) and per geometry output vertex.
    pub input_size_per_invocation: i32,
    pub output_size_per_invocation: i32,

    offsets: HashMap<IoKey, i32>,
}

impl GeoReservations {
    /// `vac_input` is the capture record layout (None for a vertex stage, Some for geometry reading the VS output);
    /// `vac_output` the stage's own output layout. `host_viewport_index` / `host_viewport_mask`: whether the host keeps
    /// those builtins (they take a record word only when written and supported).
    pub fn new(vac_input: Option<IoUsage>, vac_output: IoUsage, host_viewport_index: bool, host_viewport_mask: bool) -> GeoReservations {
        // A GS runs as a Metal kernel, so constant and storage buffers share one compact buffer-index space (as a
        // compute kernel does): buffer 0 is the support buffer, then these reserved buffers, then the game's own.
        let mut next = 1; // 0 = support buffer
        let mut take = || { let b = next; next += 1; b };
        let vertex_info_cb_binding = take();
        let vertex_output_sb_binding = take();
        let geometry_vertex_output_sb_binding = take();
        let geometry_index_output_sb_binding = take();
        let reserved_buffers = next;

        let mut offsets = HashMap::new();
        let input_size_per_invocation = match vac_input {
            Some(u) => fill_io_offset_map(&mut offsets, StorageKind::Input, u, host_viewport_index, host_viewport_mask),
            None => 0,
        };
        let output_size_per_invocation =
            fill_io_offset_map(&mut offsets, StorageKind::Output, vac_output, host_viewport_index, host_viewport_mask);

        GeoReservations {
            reserved_buffers,
            vertex_info_cb_binding,
            vertex_output_sb_binding,
            geometry_vertex_output_sb_binding,
            geometry_index_output_sb_binding,
            input_size_per_invocation,
            output_size_per_invocation,
            offsets,
        }
    }

    /// The record word for a user-defined attribute (location, component).
    pub fn user_offset(&self, storage: StorageKind, location: i32, component: i32) -> Option<i32> {
        self.offsets.get(&IoKey { storage, var: IoVariable::UserDefined, location, component }).copied()
    }
    /// The record word for a builtin (component 0 unless it is a vector, e.g. Position).
    pub fn builtin_offset(&self, storage: StorageKind, var: IoVariable, component: i32) -> Option<i32> {
        self.offsets.get(&IoKey { storage, var, location: 0, component }).copied()
    }
}

/// Lay out a vertex's record: position (4), point size, each written clip distance, layer, viewport index/mask, then
/// four words per written user attribute. Returns the word count (the record stride). Mirrors Ryujinx FillIoOffsetMap.
fn fill_io_offset_map(
    offsets: &mut HashMap<IoKey, i32>,
    storage: StorageKind,
    usage: IoUsage,
    host_viewport_index: bool,
    host_viewport_mask: bool,
) -> i32 {
    let mut offset = 0;
    let mut add = |var, location, component, offsets: &mut HashMap<IoKey, i32>, offset: &mut i32| {
        offsets.insert(IoKey { storage, var, location, component }, *offset);
        *offset += 1;
    };
    for c in 0..4 {
        add(IoVariable::Position, 0, c, offsets, &mut offset);
    }
    add(IoVariable::PointSize, 0, 0, offsets, &mut offset);

    let mut clip = usage.clip_distances_written as u32;
    while clip != 0 {
        let index = clip.trailing_zeros() as i32;
        add(IoVariable::ClipDistance, 0, index, offsets, &mut offset);
        clip &= !(1 << index);
    }
    if usage.uses_rt_layer() {
        add(IoVariable::Layer, 0, 0, offsets, &mut offset);
    }
    if usage.uses_viewport_index() && host_viewport_index {
        add(IoVariable::ViewportIndex, 0, 0, offsets, &mut offset);
    }
    if usage.uses_viewport_mask() && host_viewport_mask {
        add(IoVariable::ViewportMask, 0, 0, offsets, &mut offset);
    }

    let mut user = usage.user_defined_map as u32;
    while user != 0 {
        let location = user.trailing_zeros() as i32;
        for c in 0..4 {
            add(IoVariable::UserDefined, location, c, offsets, &mut offset);
        }
        user &= !(1 << location);
    }
    offset
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translation::definitions::{FeatureFlags, IoUsage};

    // Position (4) and point size (1) are always first; then user attributes, four words each per written location.
    #[test]
    fn output_offset_map_user_attributes() {
        let out = IoUsage::new(FeatureFlags::NONE, 0, 0b11); // user locations 0 and 1 written
        let r = GeoReservations::new(None, out, true, true);
        assert_eq!(r.builtin_offset(StorageKind::Output, IoVariable::Position, 0), Some(0));
        assert_eq!(r.builtin_offset(StorageKind::Output, IoVariable::Position, 3), Some(3));
        assert_eq!(r.builtin_offset(StorageKind::Output, IoVariable::PointSize, 0), Some(4));
        assert_eq!(r.user_offset(StorageKind::Output, 0, 0), Some(5));
        assert_eq!(r.user_offset(StorageKind::Output, 0, 3), Some(8));
        assert_eq!(r.user_offset(StorageKind::Output, 1, 0), Some(9));
        assert_eq!(r.user_offset(StorageKind::Output, 1, 3), Some(12));
        assert_eq!(r.user_offset(StorageKind::Output, 2, 0), None); // location 2 not written
        assert_eq!(r.output_size_per_invocation, 13);
    }

    // Clip distances (one word each, by written bit) and the render-target layer come after position + point size.
    #[test]
    fn output_offset_map_clip_and_layer() {
        let out = IoUsage::new(FeatureFlags::RT_LAYER, 0b11, 0); // two clip distances, writes gl_Layer
        let r = GeoReservations::new(None, out, true, true);
        assert_eq!(r.builtin_offset(StorageKind::Output, IoVariable::ClipDistance, 0), Some(5));
        assert_eq!(r.builtin_offset(StorageKind::Output, IoVariable::ClipDistance, 1), Some(6));
        assert_eq!(r.builtin_offset(StorageKind::Output, IoVariable::Layer, 0), Some(7));
        assert_eq!(r.output_size_per_invocation, 8);
    }

    // Compute-style compact buffer numbering: support 0, then the four reserved buffers, then the game's own (from 5).
    #[test]
    fn reserved_bindings_compact() {
        let r = GeoReservations::new(Some(IoUsage::new(FeatureFlags::NONE, 0, 0)), IoUsage::new(FeatureFlags::NONE, 0, 0), true, true);
        assert_eq!(r.vertex_info_cb_binding, 1);
        assert_eq!(r.vertex_output_sb_binding, 2);
        assert_eq!(r.geometry_vertex_output_sb_binding, 3);
        assert_eq!(r.geometry_index_output_sb_binding, 4);
        assert_eq!(r.reserved_buffers, 5);
    }
}
