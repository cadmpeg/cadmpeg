// SPDX-License-Identifier: Apache-2.0
//! Connected face components of sheet shells.

use std::collections::HashSet;

use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::topology::shell_components::{Join, ShellArenas};
use cadmpeg_ir::topology::{BodyKind, FaceBoundary};

use super::annotations::AnnotationRecord;
use super::AsmBrep;
use crate::ids::{brep_id, IdFormat};

pub(super) fn split_sheet_shells(out: &mut AsmBrep, format: IdFormat) {
    let sheets: HashSet<_> = out
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Sheet && body.unstated.is_none())
        .map(|body| &body.id)
        .collect();
    if sheets.is_empty() {
        return;
    }
    let regions: HashSet<RegionId> = out
        .regions
        .iter()
        .filter(|region| region.unstated.is_none() && sheets.contains(&region.body))
        .map(|region| region.id.clone())
        .collect();
    let without_loops: HashSet<ShellId> = out
        .faces
        .iter()
        .filter(|face| face.loops.boundary().is_none_or(FaceBoundary::is_empty))
        .map(|face| face.shell.clone())
        .collect();
    ShellArenas {
        faces: &mut out.faces,
        loops: &out.loops,
        coedges: &out.coedges,
        edges: &out.edges,
        shells: &mut out.shells,
        regions: &mut out.regions,
    }
    .split_shells(
        Join::EdgeOrVertex,
        |shell| {
            shell.unstated.is_none()
                && shell.members.is_empty()
                && regions.contains(&shell.region)
                && !without_loops.contains(&shell.id)
        },
        |_, _, first| {
            let component = brep_id!(format, ShellId, "sheet-component", first);
            out.annotation_records
                .push(AnnotationRecord::built(&component));
            component
        },
    );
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
        let rows = out.annotation_records.iter();
        assert!(rows
            .map(|row| (row.id.as_str(), row.source.is_none()))
            .eq([(out.shells[1].id.as_str(), true)]));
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
