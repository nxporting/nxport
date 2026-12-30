// Lines other viewers keep as meshes: the navmesh.

use super::*;

/// Lines other viewers keep: their points relative to `origin` (a place in the world) and the edges between them.
pub struct LineSet {
    pub origin: Vec3,
    pub vertices: Vec<Vec3>,
    pub edges: Vec<[u32; 2]>,
}

/// Makes the line sets of `owner` given (id, lines, colour) into meshes, replacing those with the same id, and frees the
/// owner's meshes whose id is neither given nor in `keep`. Run between frames.
pub fn retain_line_sets(owner: u8, sets: Vec<(u64, LineSet, [f32; 4])>, keep: &std::collections::HashSet<u64>) {
    let mut guard = MESHES.lock().unwrap();
    let meshes = guard.get_or_insert_with(Meshes::default);
    let mut gone = Vec::new();
    let ids: Vec<(u8, u64)> = meshes
        .extras
        .keys()
        .filter(|(o, id)| *o == owner && !keep.contains(id) && !sets.iter().any(|s| s.0 == *id))
        .copied()
        .collect();
    gone.extend(ids.iter().filter_map(|k| meshes.extras.remove(k)).map(|e| e.0));
    let mut new = Vec::new();
    for (id, set, color) in sets {
        gone.extend(meshes.extras.remove(&(owner, id)).map(|e| e.0));
        let (center, radius) = sphere(set.vertices.iter().copied());
        let groups = vec![Group { first: 0, count: set.edges.len(), center, radius }];
        let surface = Arc::new(Surface { vertices: set.vertices, triangles: Vec::new(), edges: set.edges });
        meshes.extras.insert((owner, id), (Mesh { surface, buffers: None, groups, heap: 0, asked: true }, set.origin, color));
        new.push(MeshKey::Extra(owner, id));
    }
    if !new.is_empty() {
        give_buffers(meshes, new);
    }
    meshes.retire_unused(gone);
    meshes.free_retired();
}

/// Draws the retained line sets of `owner` whose id `wanted` takes that are in the view, in the line state on top of the
/// scene or not.
pub unsafe fn draw_line_sets(ctx: u64, owner: u8, wanted: impl Fn(u64) -> bool, on_top: bool, view: *const [f32; 12], projection: *const [f32; 16]) {
    let mut guard = MESHES.lock().unwrap();
    let Some(meshes) = guard.as_mut() else { return };
    let planes = frustum(&*view, &*projection);
    let mut visible: Vec<((u8, u64), [f32; 12], [f32; 4])> = Vec::new();
    for (key, (mesh, origin, color)) in &meshes.extras {
        let Some(g) = mesh.groups.first().filter(|_| key.0 == owner && wanted(key.1) && mesh.buffers.is_some()) else { continue };
        let center = std::array::from_fn(|k| origin[k] + g.center[k]);
        if in_view(&planes, center, g.radius) {
            visible.push((*key, affine([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], *origin), *color));
        }
    }
    if visible.is_empty() || !DevTools::apply_line_state(ctx, on_top) || !DevTools::begin_draw_mesh(ctx, line_width()) {
        return;
    }
    for (key, matrix, color) in visible {
        if let Some((vertex_buffer, index_stream, _)) =
            meshes.extras.get_mut(&key).and_then(|e| e.0.buffers.as_mut()).and_then(|(v, i, b)| Some((v, i.get_mut(0)?, b)))
        {
            if !DevTools::draw_mesh(ctx, vertex_buffer, index_stream, &matrix, view, projection, &color) {
                return;
            }
        }
    }
}
