// SPDX-License-Identifier: Apache-2.0
//! A display mesh with one triangle group for each stored packet.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::tessellation::{
    Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
};

/// The triangles of one packet over the rows of a point table.
pub(crate) struct MeshPacket<'a> {
    /// The position of the packet in its source, which names the group.
    pub(crate) ordinal: usize,
    pub(crate) face: Option<FaceId>,
    pub(crate) triangles: &'a [[u32; 3]],
}

/// A mesh and the vertex that each used row of the point table became.
pub(crate) struct GroupedMesh {
    pub(crate) tessellation: Tessellation,
    pub(crate) vertex_of: BTreeMap<u32, u32>,
}

/// Whether the triangles use each directed side at most once.
pub(crate) fn oriented(triangles: &[[u32; 3]]) -> bool {
    let mut sides = HashSet::new();
    triangles
        .iter()
        .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
        .all(|side| sides.insert(side))
}

fn has_three_corners([a, b, c]: &[u32; 3]) -> bool {
    a != b && b != c && a != c
}

/// The unresolved mesh of `packets`. Its vertices are the rows that a triangle
/// uses and those of `kept`, in row order. A triangle that repeats a row is
/// left out, and so is the group of a packet without triangles.
///
/// `None` where no triangle remains or `point` gives a row no finite position.
pub(crate) fn grouped_mesh(
    id: String,
    packets: &[MeshPacket<'_>],
    kept: impl FnOnce(&BTreeSet<u32>) -> Vec<u32>,
    point: impl Fn(u32) -> Option<[f64; 3]>,
    sag: Option<f32>,
) -> Option<GroupedMesh> {
    let corners = packets.iter().flat_map(|packet| packet.triangles);
    let mut rows: BTreeSet<u32> = corners
        .filter(|triangle| has_three_corners(triangle))
        .flatten()
        .copied()
        .collect();
    let kept = kept(&rows);
    rows.extend(kept);
    let mut vertex_of = BTreeMap::new();
    let mut positions = Vec::new();
    for row in rows {
        vertex_of.insert(row, u32::try_from(positions.len()).ok()?);
        let [x, y, z] = point(row)?;
        positions.push(Point3::new(x, y, z));
    }
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    for packet in packets {
        let start = u32::try_from(triangles.len()).ok()?;
        for triangle in packet.triangles {
            if has_three_corners(triangle) {
                triangles.push(triangle.map(|row| vertex_of[&row]));
            }
        }
        let end = u32::try_from(triangles.len()).ok()?;
        if start == end {
            continue;
        }
        let name = Some(packet.ordinal.to_string());
        let mut group = TessellationTriangleGroup::new(name, (start..end).collect());
        group.face.clone_from(&packet.face);
        groups.push(group);
    }
    if triangles.is_empty() {
        return None;
    }
    let mesh = TessellationMesh::from_list_lanes(positions, triangles, None).ok()?;
    let tessellation = Tessellation::new(TessellationId::mint(id).ok()?, mesh, Vec::new())
        .ok()?
        .with_triangle_groups(groups)
        .ok()?
        .with_chordal_deflection(sag.map(f64::from))
        .ok()?;
    Some(GroupedMesh {
        tessellation,
        vertex_of,
    })
}

#[cfg(test)]
mod tests {
    use super::{grouped_mesh, oriented, MeshPacket};

    #[test]
    fn a_group_has_the_ordinal_of_its_packet_and_only_used_rows_become_vertices() {
        let packets = [
            (0, vec![[4, 2, 6]]),
            (1, vec![[2, 2, 4]]),
            (3, vec![[2, 4, 9]]),
        ];
        let packets: Vec<_> = packets
            .iter()
            .map(|(ordinal, triangles)| MeshPacket {
                ordinal: *ordinal,
                face: None,
                triangles,
            })
            .collect();
        let point = |row: u32| (row < 10).then(|| [f64::from(row), 0.0, 1.0]);
        let mesh = |kept: Vec<u32>| {
            grouped_mesh(
                "catia:test:tessellation#0".to_owned(),
                &packets,
                |_| kept,
                point,
                None,
            )
        };
        let found = mesh(vec![7]).expect("two groups");
        let positions: Vec<f64> = found
            .tessellation
            .vertices()
            .into_iter()
            .map(|vertex| vertex.get().x)
            .collect();
        assert_eq!(positions, [2.0, 4.0, 6.0, 7.0, 9.0]);
        assert_eq!(found.tessellation.triangles(), [[1, 0, 2], [0, 1, 4]]);
        let names: Vec<_> = found
            .tessellation
            .triangle_groups()
            .iter()
            .map(|group| group.source_id.as_deref())
            .collect();
        assert_eq!(names, [Some("0"), Some("3")]);
        assert!(mesh(vec![10]).is_none(), "a kept row needs a position");
    }

    #[test]
    fn a_directed_side_that_occurs_twice_is_not_oriented() {
        assert!(oriented(&[[0, 1, 2], [1, 0, 3]]));
        assert!(!oriented(&[[0, 1, 2], [0, 1, 3]]));
    }
}
