// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::array::{dot, sub};

use super::{coincident_partners, domain_normal, resolve, work_limit, Topology};
use crate::brep::model::{Conic, CurveGeometry, EdgeCurve, ExactModel, Precision, SurfaceGeometry};
use crate::brep::resolve::{domain_point, PcurveSlot};
use crate::layout::token::EXACT_SINGULAR_USE;
use crate::test_support::exact::{cube_stream, split_shared_edges, Stream, CUBE_SIZE};

fn parse(stream: Stream) -> ExactModel {
    let id = stream.id();
    let bytes = stream.finish();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    crate::brep::parse(&ctx, id, root).unwrap()
}

fn assert_outward(model: &ExactModel, topology: &Topology) {
    for (index, face) in topology.faces.iter().enumerate() {
        assert!(face.side_derived, "face {index}");
    }
    assert_normals_outward(model, topology);
}

fn assert_normals_outward(model: &ExactModel, topology: &Topology) {
    let centre = [CUBE_SIZE / 2.0; 3];
    for (index, face) in topology.faces.iter().enumerate() {
        let record = &model.faces[index];
        let point = domain_point(record, PcurveSlot::Native, [0.5, 0.5]).unwrap();
        let normal = domain_normal(model, index, PcurveSlot::Native, [0.5, 0.5]).unwrap();
        let side = if face.reversed { -1.0 } else { 1.0 } * face.winding;
        assert!(dot(normal, sub(point, centre)) * side > 0.0, "face {index}");
    }
}

#[test]
fn closed_cube_turns_every_face_outward() {
    for inward in [[false; 6], [true, false, true, false, false, true]] {
        for reversed in [[false; 6], [false, true, true, false, true, false]] {
            let model = parse(cube_stream(true, inward, reversed));
            let topology = resolve(&model, work_limit(&model)).unwrap();
            assert_eq!(topology.side_conflicts, 0);
            assert_outward(&model, &topology);
            for face in &topology.faces {
                assert!(face.loops.iter().all(|loop_| loop_.gap == Some(0.0)));
                assert_eq!(face.regions.len(), 1);
            }
        }
    }
}

#[test]
fn coincident_single_use_edges_carry_the_side() {
    let mut stream = cube_stream(true, [false, true, false, false, true, false], [false; 6]);
    let duplicate = stream
        .payload()
        .u8(5)
        .u8(0)
        .scalars(&[0.0, 0.0, 0.0, 0.0, CUBE_SIZE, 0.0])
        .u8(0)
        .bytes();
    stream.record(crate::layout::token::EXACT_EDGE_CURVE, &duplicate);
    let model = parse(stream);
    let mut model = model;
    let (loop_index, position) = model
        .loops
        .iter()
        .enumerate()
        .find_map(|(index, record)| {
            let position = record
                .coedges
                .iter()
                .position(|coedge| coedge.edge == Some(0))?;
            Some((index, position))
        })
        .unwrap();
    model.loops[loop_index].coedges[position].edge = Some(12);
    let topology = resolve(&model, work_limit(&model)).unwrap();
    assert_outward(&model, &topology);
}

#[test]
fn collapsed_singular_edge_joins_its_ends() {
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let singular = stream.payload().u32(0).scalar(0.0).scalar(1.0).bytes();
    stream.record(EXACT_SINGULAR_USE, &singular).terminator();
    stream.line_edge([0.5, 0.5, 0.0], [0.0; 3]);
    let model = parse(stream);
    let topology = resolve(&model, work_limit(&model)).unwrap();
    assert!(topology.singular_edges.contains(&0));
    assert_eq!(topology.slot_vertex[0], topology.slot_vertex[1]);
}

#[test]
fn extended_singular_edge_keeps_its_ends() {
    let mut stream = Stream::new(true);
    stream.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let singular = stream.payload().u32(0).scalar(0.0).scalar(1.0).bytes();
    stream.record(EXACT_SINGULAR_USE, &singular).terminator();
    stream.line_edge([0.0; 3], [0.01, 0.0, 0.0]);
    let model = parse(stream);
    let topology = resolve(&model, work_limit(&model)).unwrap();
    assert!(topology.singular_edges.is_empty());
    assert_ne!(topology.slot_vertex[0], topology.slot_vertex[1]);
}

#[test]
fn one_unpaired_edge_keeps_the_outward_test() {
    let mut model = parse(cube_stream(true, [false; 6], [false; 6]));
    let copies = split_shared_edges(&mut model, false);
    let moved = copies[&0];
    let CurveGeometry::Line { origin, .. } = &mut model.edges[moved].geometry else {
        panic!("line");
    };
    origin[2] += 1.0e-3;
    let topology = resolve(&model, work_limit(&model)).unwrap();
    assert_eq!(topology.partners.len(), 11);
    assert_outward(&model, &topology);
}

fn single_use_edges(curves: Vec<CurveGeometry<3>>) -> (ExactModel, Vec<Vec<(usize, bool)>>) {
    let uses = (0..curves.len()).map(|edge| vec![(edge, true)]).collect();
    let model = ExactModel {
        precision: Precision::Double,
        faces: Vec::new(),
        loops: Vec::new(),
        edges: curves
            .into_iter()
            .map(|geometry| EdgeCurve {
                geometry,
                offset: 0,
            })
            .collect(),
        pcurves: Vec::new(),
        opaque: Vec::new(),
        unknown_bits: Vec::new(),
        unread: Vec::new(),
    };
    (model, uses)
}

fn partners_of(curves: Vec<CurveGeometry<3>>) -> std::collections::BTreeMap<usize, (usize, bool)> {
    let (model, uses) = single_use_edges(curves);
    coincident_partners(
        &model,
        &uses,
        &std::collections::BTreeSet::new(),
        &WorkBudget::new(usize::MAX),
    )
    .0
}

fn line(start: [f64; 3], end: [f64; 3]) -> CurveGeometry<3> {
    CurveGeometry::Line {
        origin: start,
        direction: sub(end, start),
    }
}

#[test]
fn partner_ends_meet_across_grid_cells() {
    let cell = crate::tolerance::ENDPOINT_TOLERANCE;
    let start = [-408.0 * cell + 1.0e-12, 0.0, 0.0];
    let end = [0.0, 0.01, 0.0];
    let shifted = |point: [f64; 3]| [point[0] - 2.0e-12, point[1], point[2]];
    let partners = partners_of(vec![line(start, end), line(shifted(end), shifted(start))]);
    assert_eq!(partners.get(&1), Some(&(0, false)));
}

#[test]
fn partners_lie_on_each_other_between_their_ends() {
    let (start, end) = ([0.0; 3], [0.01, 0.0, 0.0]);
    let uneven = CurveGeometry::Polyline(vec![end, [0.008, 0.0, 0.0], start]);
    assert_eq!(
        partners_of(vec![line(start, end), uneven]).get(&1),
        Some(&(0, false))
    );
    let arc = CurveGeometry::Circle(Conic {
        center: [0.005, 0.0, 0.0],
        x: [-0.005, 0.0, 0.0],
        y: [0.0, 0.005, 0.0],
        range: Some([0.0, std::f64::consts::PI]),
    });
    assert!(partners_of(vec![line(start, end), arc]).is_empty());
}

#[test]
fn an_edge_pairs_with_the_nearest_coincident_edge() {
    let (start, end) = ([0.0; 3], [0.01, 0.0, 0.0]);
    let offset = |point: [f64; 3]| [point[0], point[1], point[2] + 1.0e-6];
    let partners = partners_of(vec![
        line(start, end),
        line(offset(start), offset(end)),
        line(offset(end), offset(start)),
        line(end, start),
    ]);
    assert_eq!(partners.get(&3), Some(&(0, false)));
    assert_eq!(partners.get(&2), Some(&(1, false)));
}

#[test]
fn a_pair_with_a_further_coincident_edge_is_counted_as_contested() {
    let (start, end) = ([0.0; 3], [0.01, 0.0, 0.0]);
    let contested = |edges: usize| {
        let curves = [line(start, end), line(end, start), line(start, end)];
        let (model, uses) = single_use_edges(curves[..edges].to_vec());
        coincident_partners(
            &model,
            &uses,
            &std::collections::BTreeSet::new(),
            &WorkBudget::new(usize::MAX),
        )
        .1
    };
    assert_eq!([contested(2), contested(3)], [0, 2]);
}

/// Swaps the domain axes of plane face `face` of a cube model, so that its
/// stored loop runs clockwise in the domain.
fn mirror_domain(model: &mut ExactModel, face: usize) {
    let SurfaceGeometry::Plane {
        u_axis,
        v_axis,
        normal,
        ..
    } = &mut model.faces[face].surface.geometry
    else {
        panic!("plane");
    };
    std::mem::swap(u_axis, v_axis);
    *normal = normal.map(|value| -value);
    for pcurve in &mut model.pcurves[4 * face..4 * face + 4] {
        let CurveGeometry::Line { origin, direction } = &mut pcurve.geometry else {
            panic!("line");
        };
        origin.swap(0, 1);
        direction.swap(0, 1);
    }
}

#[test]
fn a_clockwise_face_with_an_unread_pcurve_keeps_its_side_as_a_gauge() {
    for mirrored in [false, true] {
        for position in 0..4 {
            let face = 2;
            let mut model = parse(cube_stream(true, [false; 6], [false; 6]));
            if mirrored {
                mirror_domain(&mut model, face);
            }
            let whole = resolve(&model, work_limit(&model)).unwrap();
            assert_outward(&model, &whole);
            assert_eq!(whole.faces[face].winding < 0.0, mirrored);

            model.pcurves[4 * face + position].geometry =
                CurveGeometry::Undefined { curve_type: 5 };
            let topology = resolve(&model, work_limit(&model)).unwrap();
            assert_normals_outward(&model, &topology);
            assert_eq!(topology.faces[face].winding, whole.faces[face].winding);
            for (index, resolved) in topology.faces.iter().enumerate() {
                assert_eq!(resolved.side_derived, index != face, "face {index}");
            }
        }
    }
}

#[test]
fn an_unread_surface_or_pcurve_keeps_the_edge_directions() {
    let face = 3;
    let clean = parse(cube_stream(true, [false; 6], [false; 6]));
    let expected = resolve(&clean, work_limit(&clean)).unwrap();
    let mut no_surface = clean.clone();
    no_surface.faces[face].surface.geometry = SurfaceGeometry::Undefined { surface_type: 5 };
    let mut no_pcurve = clean.clone();
    no_pcurve.pcurves[4 * face + 1].geometry = CurveGeometry::Undefined { curve_type: 5 };
    for mut model in [no_surface, no_pcurve] {
        for coedge in &mut model.loops[face].coedges {
            coedge.orientation = 1 - coedge.orientation;
        }
        let topology = resolve(&model, work_limit(&model)).unwrap();
        assert_eq!(
            topology.faces[face].loops[0].along,
            expected.faces[face].loops[0].along
        );
        assert_eq!(topology.side_conflicts, 0);
        assert_eq!(topology.vertices.len(), 8);
    }
}

#[test]
fn an_edge_without_a_curve_keeps_its_two_vertices() {
    for edge in 0..12 {
        for flipped in [None, Some(0), Some(1)] {
            let mut model = parse(cube_stream(true, [false; 6], [false; 6]));
            model.edges[edge].geometry = CurveGeometry::Undefined { curve_type: 5 };
            let mut uses: Vec<_> = model
                .loops
                .iter_mut()
                .flat_map(|record| record.coedges.iter_mut())
                .filter(|coedge| coedge.edge == Some(edge))
                .collect();
            assert_eq!(uses.len(), 2);
            if let Some(use_) = flipped {
                uses[use_].orientation = 1 - uses[use_].orientation;
            }
            let topology = resolve(&model, work_limit(&model)).unwrap();
            assert_eq!(topology.vertices.len(), 8, "edge {edge}");
            assert_ne!(
                topology.slot_vertex[2 * edge],
                topology.slot_vertex[2 * edge + 1]
            );
            assert_eq!(topology.split_junctions, 0);
            assert_eq!(topology.side_conflicts, 0);
            assert_outward(&model, &topology);
        }
    }
}

#[test]
fn short_perpendicular_edges_do_not_pair_as_coincident() {
    let len = 1.5e-5;
    let partners = partners_of(vec![
        line([0.0, 0.0, 0.0], [len, 0.0, 0.0]),
        line([0.0, 0.0, 0.0], [0.0, len, 0.0]),
    ]);
    assert!(
        partners.is_empty(),
        "short perpendicular edges paired: {partners:?}"
    );
}

#[test]
fn skewed_closed_bspline_edges_pick_the_true_relative_direction() {
    use crate::brep::model::BsplineCurve;
    let forward = CurveGeometry::Bspline(BsplineCurve {
        rational: false,
        order: 2,
        knots: vec![0.0, 0.0, 0.1, 0.5, 0.9, 1.0, 1.0],
        weighted: vec![
            [0.0, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            [0.01, 0.01, 0.0],
            [0.0, 0.01, 0.0],
            [0.0, 0.0, 0.0],
        ],
        weights: vec![1.0; 5],
        range: None,
    });
    // Reverse of `forward` with a skewed knot vector so t=0.25 lands near
    // (0.01, 0.005, 0.0) while forward's t=0.25 is near (0.01, 0.00375, 0.0).
    // Forward t=0.25 is between knots 0.1 and 0.5 -> s = (0.25-0.1)/0.4 = 0.375 -> (0.01, 0.00375, 0.0).
    // Reverse knots [0,0,0.02,0.04,0.9,1,1]: t=0.25 is between 0.04 and 0.9 -> s=(0.25-0.04)/0.86=0.244 -> from (0.01,0.01) to (0.01,0) -> (0.01,0.00756).
    // Wait: make reverse knots [0,0,0.02,0.04,0.35,1,1] so t=0.25 is s=(0.25-0.04)/0.31=0.677 -> (0.01,0.00323) VERY close to forward's interior[0]=(0.01,0.00375),
    // while forward's interior[2] (t=0.75) is (0.00375,0.01)!
    let reversed = CurveGeometry::Bspline(BsplineCurve {
        rational: false,
        order: 2,
        knots: vec![0.0, 0.0, 0.02, 0.04, 0.35, 1.0, 1.0],
        weighted: vec![
            [0.0, 0.0, 0.0],
            [0.0, 0.01, 0.0],
            [0.01, 0.01, 0.0],
            [0.01, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
        weights: vec![1.0; 5],
        range: None,
    });
    let partners = partners_of(vec![forward, reversed]);
    assert_eq!(partners.get(&1), Some(&(0, false)));
}
