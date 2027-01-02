// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::topology::{Coedge, Sense};

use super::{component_is_closed, orient_component, SewingWorkspace};

#[test]
fn a_face_glued_to_itself_in_one_direction_has_one_side() {
    for (second, orientable) in [(Sense::Reversed, true), (Sense::Forward, false)] {
        let edge = EdgeId::mint("test:model:edge#seam").expect("identity grammar");
        let uses = [("first", Sense::Forward), ("second", second)].map(|(key, sense)| {
            let id = CoedgeId::mint(format!("test:model:coedge#{key}")).expect("identity grammar");
            Coedge::new(
                id.clone(),
                LoopId::mint("test:model:loop#outer").expect("identity grammar"),
                edge.clone(),
                id,
                sense,
            )
        });
        let by_edge = BTreeMap::from([(
            edge.clone(),
            uses.iter().map(|coedge| (0, coedge.id.clone())).collect(),
        )]);
        let mut workspace = SewingWorkspace {
            points: BTreeMap::new(),
            vertices: BTreeMap::new(),
            edges: BTreeMap::new(),
            pcurves: BTreeMap::new(),
            coedges: uses.map(|coedge| (coedge.id.clone(), coedge)).into(),
            loops: BTreeMap::new(),
            faces: BTreeMap::new(),
            face_slots: Vec::new(),
            coedge_by_edge: HashMap::new(),
            face_by_loop: HashMap::new(),
        };
        assert_eq!(
            orient_component(&mut workspace, &[0], &by_edge),
            orientable,
            "{second:?}"
        );
    }
}

#[test]
fn same_face_seam_edges_match_each_other() {
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, FaceId, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Point, Vertex};
    use cadmpeg_ir::CadIr;

    crate::test_support::with_desktop_context(|ctx| {
        let mut ir = CadIr::empty();
        let p0 = PointId::mint("test:model:point#p0").unwrap();
        let p1 = PointId::mint("test:model:point#p1").unwrap();
        let v0 = VertexId::mint("test:model:vertex#v0").unwrap();
        let v1 = VertexId::mint("test:model:vertex#v1").unwrap();
        let c1 = CurveId::mint("test:model:curve#c1").unwrap();
        let c2 = CurveId::mint("test:model:curve#c2").unwrap();
        let e1 = EdgeId::mint("test:model:edge#seam1").unwrap();
        let e2 = EdgeId::mint("test:model:edge#seam2").unwrap();
        let l_id = LoopId::mint("test:model:loop#l").unwrap();
        let f_id = FaceId::mint("test:model:face#f").unwrap();
        let sh_id = cadmpeg_ir::ids::ShellId::mint("test:model:shell#sh").unwrap();
        let s_id = cadmpeg_ir::ids::SurfaceId::mint("test:model:surface#s").unwrap();
        let co1 = CoedgeId::mint("test:model:coedge#co1").unwrap();
        let co2 = CoedgeId::mint("test:model:coedge#co2").unwrap();

        ir.geometry.points.extend([
            Point::new(
                p0.clone(),
                FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                None,
            ),
            Point::new(
                p1.clone(),
                FinitePoint3::new(Point3::new(0.0, 0.0, 2.0)).unwrap(),
                None,
            ),
        ]);
        ir.geometry
            .vertices
            .extend([Vertex::new(v0.clone(), p0), Vertex::new(v1.clone(), p1)]);
        ir.geometry.curves.extend([
            Curve::new(
                c1.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .unwrap(),
                )),
            ),
            Curve::new(
                c2.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, 2.0),
                        Vector3::new(0.0, 0.0, -1.0),
                    )
                    .unwrap(),
                )),
            ),
        ]);
        let carrier_index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let tol = cadmpeg_ir::scalar::PositiveLength::new(1e-3).unwrap();
        let edge1 = Edge {
            ends: Some(EdgeEnds::new(v0.clone(), v1.clone())),
            tolerance: Some(tol),
            ..Edge::new(
                e1.clone(),
                EdgeCarrier::new(Some(c1), Some([0.0, 2.0])).unwrap(),
            )
        };
        let edge2 = Edge {
            ends: Some(EdgeEnds::new(v1, v0)),
            tolerance: Some(tol),
            ..Edge::new(
                e2.clone(),
                EdgeCarrier::new(Some(c2), Some([0.0, 2.0])).unwrap(),
            )
        };
        let face = Face::new(
            f_id.clone(),
            sh_id,
            s_id,
            Sense::Forward,
            FaceLoops::Unspecified {
                loops: vec![l_id.clone()],
            },
        );
        let source = crate::test_support::test_owned::owned_test_file(&[
            crate::test_support::test_owned::OwnedTestEntity::new(
                144,
                0,
                "FACE",
                "00000000",
                "144,1,0,0;",
            ),
        ]);
        let scan = crate::card::scan(&source).unwrap();
        let (global, _) = crate::global::parse(&scan).unwrap();
        let (directory, _) = crate::directory::parse(&scan, global.global_table(), ctx).unwrap();
        let mut workspace = SewingWorkspace {
            points: ir
                .geometry
                .points
                .iter()
                .map(|p| (p.id.clone(), p.clone()))
                .collect(),
            vertices: ir
                .geometry
                .vertices
                .iter()
                .map(|v| (v.id.clone(), v.clone()))
                .collect(),
            edges: BTreeMap::from([(e1.clone(), edge1), (e2.clone(), edge2)]),
            pcurves: BTreeMap::new(),
            coedges: BTreeMap::from([
                (
                    co1.clone(),
                    Coedge::new(
                        co1.clone(),
                        l_id.clone(),
                        e1.clone(),
                        co1.clone(),
                        Sense::Forward,
                    ),
                ),
                (
                    co2.clone(),
                    Coedge::new(
                        co2.clone(),
                        l_id.clone(),
                        e2.clone(),
                        co2.clone(),
                        Sense::Forward,
                    ),
                ),
            ]),
            loops: BTreeMap::new(),
            faces: BTreeMap::from([(f_id.clone(), face)]),
            face_slots: vec![super::FaceSlot {
                entry: &directory[0],
                face_id: f_id,
                loop_ids: vec![l_id.clone()],
                dependencies: Vec::new(),
                derivations: Vec::new(),
                extra_surfaces: BTreeMap::new(),
                extra_procedural_surfaces: BTreeMap::new(),
                tolerance: 1e-3,
            }],
            coedge_by_edge: HashMap::from([(e1, co1), (e2, co2)]),
            face_by_loop: HashMap::from([(l_id, 0)]),
        };
        let merges = super::match_and_merge_edges(&mut workspace, &carrier_index, ctx).unwrap();
        assert_eq!(
            merges.len(),
            1,
            "two coincident seam edges on one face should merge"
        );
    });
}

#[test]
fn four_use_edge_closes_only_when_balanced() {
    let edge = EdgeId::mint("test:model:edge#shared").expect("identity grammar");
    let loop_id = LoopId::mint("test:model:loop#outer").expect("identity grammar");
    for (senses, expected) in [
        (
            [
                Sense::Forward,
                Sense::Reversed,
                Sense::Forward,
                Sense::Reversed,
            ],
            true,
        ),
        (
            [
                Sense::Forward,
                Sense::Forward,
                Sense::Forward,
                Sense::Reversed,
            ],
            false,
        ),
    ] {
        let mut coedges = BTreeMap::new();
        let mut uses = Vec::new();
        for (i, sense) in senses.into_iter().enumerate() {
            let id = CoedgeId::mint(format!("test:model:coedge#u{i}")).expect("identity grammar");
            coedges.insert(
                id.clone(),
                Coedge::new(id.clone(), loop_id.clone(), edge.clone(), id.clone(), sense),
            );
            uses.push((i / 2, id));
        }
        let by_edge = BTreeMap::from([(edge.clone(), uses)]);
        assert_eq!(
            component_is_closed(&by_edge, &coedges, |_| false),
            expected,
            "{senses:?}"
        );
        // The same boundary with one more edge, a point used once.
        let pole = EdgeId::mint("test:model:edge#pole").expect("identity grammar");
        let id = CoedgeId::mint("test:model:coedge#pole").expect("identity grammar");
        coedges.insert(
            id.clone(),
            Coedge::new(
                id.clone(),
                loop_id.clone(),
                pole.clone(),
                id.clone(),
                Sense::Forward,
            ),
        );
        let mut by_edge = by_edge;
        by_edge.insert(pole.clone(), vec![(0, id)]);
        assert_eq!(
            component_is_closed(&by_edge, &coedges, |edge| *edge == pole),
            expected,
            "{senses:?}"
        );
    }
}
