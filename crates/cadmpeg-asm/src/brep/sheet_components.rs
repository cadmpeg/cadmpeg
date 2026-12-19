// SPDX-License-Identifier: Apache-2.0
//! Connected face components of sheet shells.

use cadmpeg_ir::ids::{FaceId, ShellId};
use cadmpeg_ir::topology::{BodyKind, LoopBoundary, Shell};

use super::{AsmBrep, FastMap};
use crate::ids::{brep_id, IdFormat};

fn root(parents: &mut [usize], mut node: usize) -> usize {
    while parents[node] != node {
        parents[node] = parents[parents[node]];
        node = parents[node];
    }
    node
}

pub(super) fn split_sheet_shells(out: &mut AsmBrep, format: IdFormat) {
    if !out
        .bodies
        .iter()
        .any(|b| b.kind == BodyKind::Sheet && b.unstated.is_none())
    {
        return;
    }
    let loop_faces: FastMap<_, _> = out.loops.iter().map(|l| (&l.id, &l.face)).collect();
    let edges: FastMap<_, _> = out.edges.iter().map(|e| (&e.id, e)).collect();
    let mut incidences: FastMap<&FaceId, Vec<(bool, &str)>> = FastMap::default();
    for coedge in &out.coedges {
        let Some(face) = loop_faces.get(&coedge.owner_loop) else {
            continue;
        };
        let entries = incidences.entry(face).or_default();
        entries.push((false, coedge.edge.as_str()));
        if let Some(edge) = edges.get(&coedge.edge) {
            entries.extend(edge.vertices().map(|v| (true, v.as_str())));
        }
    }
    for l in &out.loops {
        let entries = incidences.entry(&l.face).or_default();
        match &l.boundary {
            LoopBoundary::Vertex { vertex, .. } => entries.push((true, vertex.as_str())),
            LoopBoundary::Ring(ring) => {
                entries.extend(ring.vertex_uses().iter().map(|v| (true, v.vertex.as_str())));
            }
        }
    }
    let mut plans = Vec::new();
    for shell in &out.shells {
        if shell.unstated.is_some() || !shell.members.is_empty() {
            continue;
        }
        let Some(region) = out
            .regions
            .iter()
            .find(|r| r.id == shell.region && r.unstated.is_none())
        else {
            continue;
        };
        if !out
            .bodies
            .iter()
            .any(|b| b.id == region.body && b.kind == BodyKind::Sheet && b.unstated.is_none())
        {
            continue;
        }
        let faces: Vec<_> = out
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| f.shell == shell.id)
            .collect();
        if faces.len() < 2
            || faces.iter().any(|(_, f)| {
                f.loops
                    .boundary()
                    .is_none_or(cadmpeg_ir::topology::FaceBoundary::is_empty)
            })
        {
            continue;
        }
        let mut parents: Vec<_> = (0..faces.len()).collect();
        let mut first = FastMap::default();
        for (i, (_, face)) in faces.iter().enumerate() {
            for incidence in incidences.get(&face.id).into_iter().flatten() {
                let other = *first.entry(*incidence).or_insert(i);
                let a = root(&mut parents, other);
                let b = root(&mut parents, i);
                parents[b] = a;
            }
        }
        let mut components: Vec<Vec<usize>> = Vec::new();
        let mut groups = FastMap::default();
        for (i, (face_index, _)) in faces.iter().enumerate() {
            let next = components.len();
            let group = *groups.entry(root(&mut parents, i)).or_insert_with(|| {
                components.push(Vec::new());
                next
            });
            components[group].push(*face_index);
        }
        if components.len() > 1 {
            plans.push((shell.id.clone(), shell.region.clone(), components));
        }
    }
    for (original, region, components) in plans {
        let mut previous = original;
        for component in components.into_iter().skip(1) {
            let first = component[0];
            let shell_id = brep_id!(format, ShellId, "sheet-component", first);
            for index in component {
                out.faces[index].shell = shell_id.clone();
            }
            out.shells
                .push(Shell::new(shell_id.clone(), region.clone()));
            if let Some(owner) = out.regions.iter_mut().find(|r| r.id == region) {
                owner.insert_shell_after(&previous, shell_id.clone());
            }
            previous = shell_id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheets(rings: &[&[usize]]) -> AsmBrep {
        let ir = cadmpeg_test_support::polyhedron::polyhedron(
            &[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0],
            ],
            rings,
        )
        .expect("finite triangles");
        let g = ir.geometry;
        let mut out = AsmBrep {
            bodies: g.bodies,
            regions: g.regions,
            shells: g.shells,
            faces: g.faces,
            loops: g.loops,
            coedges: g.coedges,
            edges: g.edges,
            vertices: g.vertices,
            points: g.points,
            surfaces: g.surfaces,
            curves: g.curves,
            ..AsmBrep::default()
        };
        out.bodies[0].kind = BodyKind::Sheet;
        out
    }

    #[test]
    fn disconnected_sheets_keep_faces_region_and_topology() {
        let mut out = sheets(&[&[0, 1, 2], &[3, 4, 5]]);
        let faces = out.faces.clone();
        let edges = out.edges.clone();
        let vertices = out.vertices.clone();
        let region = out.regions[0].id.clone();
        let original = out.shells[0].id.clone();
        split_sheet_shells(&mut out, crate::asm_format!("inventor"));
        assert_eq!(out.shells.len(), 2);
        assert_eq!(out.faces.len(), faces.len());
        assert_eq!(out.faces[0], faces[0]);
        assert_eq!(out.faces[1].id, faces[1].id);
        assert_ne!(out.faces[1].shell, original);
        assert_eq!(out.faces[1].shell, out.shells[1].id);
        assert!(out.shells.iter().all(|shell| shell.region == region));
        assert_eq!(out.regions[0].stated_shells().count(), 2);
        assert_eq!(out.edges, edges);
        assert_eq!(out.vertices, vertices);
        let once = out.shells.clone();
        split_sheet_shells(&mut out, crate::asm_format!("inventor"));
        assert_eq!(out.shells, once);
    }

    #[test]
    fn shared_edge_or_vertex_keeps_shell_unchanged() {
        for rings in [
            vec![&[0, 1, 2][..], &[0, 4, 5]],
            vec![&[0, 1, 2][..], &[1, 0, 4]],
        ] {
            let mut out = sheets(&rings);
            let shells = out.shells.clone();
            let faces = out.faces.clone();
            split_sheet_shells(&mut out, crate::asm_format!("inventor"));
            assert_eq!(out.shells, shells);
            assert_eq!(out.faces, faces);
        }
    }

    #[test]
    fn solid_and_partial_shells_keep_ownership() {
        let mut out = sheets(&[&[0, 1, 2], &[3, 4, 5]]);
        out.bodies[0].kind = BodyKind::Solid;
        split_sheet_shells(&mut out, crate::asm_format!("inventor"));
        assert_eq!(out.shells.len(), 1);
        out.bodies[0].kind = BodyKind::Sheet;
        out.faces[1].loops =
            cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: Vec::new() };
        split_sheet_shells(&mut out, crate::asm_format!("inventor"));
        assert_eq!(out.shells.len(), 1);
    }
}
