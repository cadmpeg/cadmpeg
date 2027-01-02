// SPDX-License-Identifier: Apache-2.0
//! Body states as evaluations, with full-snapshot ids (§5.4).

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::StateBase;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::geometry::curve_offsets::OffsetSide;
use cadmpeg_ir::geometry::curve_payloads::OffsetCurveConstruction;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{ProceduralCurve, ProceduralSurface};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use super::{Owners, Resolved, Restate, Rows, Snapshot};
use crate::FcstdCodec;

const ARENAS: [&str; 15] = [
    "bodies",
    "regions",
    "shells",
    "faces",
    "loops",
    "coedges",
    "edges",
    "vertices",
    "points",
    "surfaces",
    "curves",
    "subds",
    "pcurves",
    "procedural_surfaces",
    "procedural_curves",
];

fn topology(value: &serde_json::Value) -> Topology {
    let mut wire = serde_json::Map::new();
    for arena in ARENAS {
        wire.insert(arena.to_owned(), serde_json::Value::Array(Vec::new()));
    }
    for (arena, records) in value.as_object().unwrap() {
        wire.insert(arena.clone(), records.clone());
    }
    json::from_value(serde_json::Value::Object(wire)).unwrap()
}

fn snapshot(topology: Topology, base: Resolved) -> Snapshot {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    super::snapshot(&ctx, topology, base).unwrap()
}

fn state(key: &str, points: &[(&str, f64)]) -> Topology {
    let id = |kind: &str, child: &str| format!("fcstd:model:{kind}#{key}:{child}");
    topology(&cadmpeg_core::json!({
        "bodies": [{"id": id("body", "1"), "kind": "solid"}],
        "regions": [{"id": id("region", "1"), "body": id("body", "1"), "shells": [id("shell", "1")]}],
        "shells": [{"id": id("shell", "1"), "region": id("region", "1"), "members": []}],
        "points": points
            .iter()
            .map(|(child, x)| cadmpeg_core::json!({"id": id("point", child), "position": {"x": x, "y": 0.0, "z": 0.0}}))
            .collect::<Vec<_>>(),
    }))
}

#[test]
fn a_state_keeps_its_base_body_by_position_and_shares_equal_records() {
    let first = snapshot(
        state("Pad:Shape:A.brp", &[("1", 0.0), ("2", 1.0)]),
        Resolved::default(),
    );
    assert_eq!(first.records.bodies.len(), 1);
    assert_eq!(first.records.points.len(), 2);
    assert!(first.removed.is_empty());
    let base = first.resolved;
    let second = snapshot(state("Pocket:Shape:B.brp", &[("1", 1.0), ("2", 2.0)]), base);
    assert!(second.records.bodies.is_empty());
    assert!(second.records.regions.is_empty());
    assert!(second.records.shells.is_empty());
    let [new] = second.records.points.as_slice() else {
        panic!("{:?}", second.records.points)
    };
    assert_eq!(new.id.as_str(), "fcstd:model:point#Pocket:Shape:B.brp:2");
    let points = second
        .resolved
        .records
        .points
        .iter()
        .map(|point| point.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        points,
        [
            "fcstd:model:point#Pad:Shape:A.brp:2",
            "fcstd:model:point#Pocket:Shape:B.brp:2"
        ]
    );
    assert_eq!(
        second.renamed,
        [(
            "fcstd:model:body#Pocket:Shape:B.brp:1".to_owned(),
            "fcstd:model:body#Pad:Shape:A.brp:1".to_owned()
        )]
    );
    let [RecordRef::Point(removed)] = second.removed.as_slice() else {
        panic!("{:?}", second.removed)
    };
    assert_eq!(removed.as_str(), "fcstd:model:point#Pad:Shape:A.brp:1");
}

/// A record equal to a base record but for `source_object` is shared and
/// keeps the base's `source_object` (§5.4, Full snapshots).
#[test]
fn a_record_that_differs_only_in_its_source_object_is_shared() {
    let with_source = |key: &str, object: &str| {
        let mut topology = state(key, &[("1", 3.0)]);
        let mut wire = json::to_value(&topology).unwrap();
        wire["points"][0]["source_object"] = cadmpeg_core::json!({
            "format": "fcstd",
            "object_id": format!("fcstd:native:object#{object}"),
            "instance_path": [],
        });
        topology = json::from_value(wire).unwrap();
        topology
    };
    let first = snapshot(with_source("Pad:Shape:A.brp", "Pad"), Resolved::default());
    let base = first.resolved;
    let second = snapshot(with_source("Pocket:Shape:B.brp", "Pocket"), base);
    assert!(
        second.records.points.is_empty(),
        "{:?}",
        second.records.points
    );
    assert!(second.removed.is_empty());
    let [kept] = second.resolved.records.points.as_slice() else {
        panic!("{:?}", second.resolved.records.points)
    };
    assert_eq!(kept.id.as_str(), "fcstd:model:point#Pad:Shape:A.brp:1");
    assert_eq!(
        json::to_value(&kept.source_object).unwrap()["object_id"],
        "fcstd:native:object#Pad"
    );
}

fn cylinder(key: &str, subset: bool) -> Topology {
    let surface = |child: &str| format!("fcstd:model:surface#{key}:{child}");
    let geometry = cadmpeg_core::json!({"kind": "solved", "value": {"kind": "cylinder",
        "origin": {"x": 0.0, "y": 0.0, "z": 0.0}, "axis": {"x": 0.0, "y": 0.0, "z": 1.0},
        "ref_direction": {"x": 1.0, "y": 0.0, "z": 0.0}, "radius": 2.0}});
    let constructions = if subset {
        vec![
            cadmpeg_core::json!({"id": surface("1:construction"), "surface": surface("1"),
            "definition": {"kind": "subset", "support": surface("1:basis"),
                "parameter_ranges": [[0.0, 3.0], [0.0, 5.0]]}}),
        ]
    } else {
        Vec::new()
    };
    topology(&cadmpeg_core::json!({
        "surfaces": [{"id": surface("1"), "geometry": geometry},
                     {"id": surface("1:basis"), "geometry": geometry}],
        "procedural_surfaces": constructions,
    }))
}

#[test]
fn a_carrier_is_shared_with_the_constructions_that_produce_it() {
    let base = || snapshot(cylinder("Pad:Shape:A.brp", true), Resolved::default()).resolved;
    let bounded = snapshot(cylinder("Mirrored:Shape:B.brp", true), base());
    assert!(bounded.records.surfaces.is_empty());
    assert!(bounded.records.procedural_surfaces.is_empty());
    assert!(bounded.removed.is_empty());
    let plain = snapshot(cylinder("Mirrored:Shape:B.brp", false), base());
    let construction = "fcstd:model:surface#Pad:Shape:A.brp:1:construction";
    assert!(plain.removed.iter().any(|removed| matches!(
        removed,
        RecordRef::ProceduralSurface(id) if id.as_str() == construction
    )));
    let surfaces = plain
        .resolved
        .records
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect::<Vec<_>>();
    assert!(!surfaces.contains(&"fcstd:model:surface#Pad:Shape:A.brp:1"));
    assert!(surfaces.contains(&"fcstd:model:surface#Pad:Shape:A.brp:1:basis"));
}

fn cacheless(key: &str) -> Topology {
    let id = |kind: &str, child: &str| format!("fcstd:model:{kind}#{key}:{child}");
    let unknown = cadmpeg_core::json!({"kind": "solved", "value": {"kind": "unknown"}});
    let mut state = topology(&cadmpeg_core::json!({
        "curves": [{"id": id("curve", "1"), "geometry": {"kind": "solved", "value": {"kind": "line",
                       "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                       "direction": {"x": 1.0, "y": 0.0, "z": 0.0}}}},
                   {"id": id("curve", "2"), "geometry": unknown}],
        "surfaces": [{"id": id("surface", "1"), "geometry": unknown}],
    }));
    let line = CurveId::mint(id("curve", "1")).unwrap();
    let up = Vector3::new(0.0, 0.0, 1.0);
    let offset = OffsetCurveConstruction::try_new(
        line.clone(),
        2.0,
        OffsetSide::PlaneNormal { normal: up },
        None,
    )
    .unwrap();
    state
        .add_procedural_curve(
            &CurveId::mint(id("curve", "2")).unwrap(),
            ProceduralCurve::new(
                ProceduralCurveId::mint(id("curve", "2:construction")).unwrap(),
                ProceduralCurveDefinition::Offset(offset),
            ),
        )
        .unwrap();
    let extrusion = ExtrusionSurfaceConstruction::legacy(
        line,
        None,
        FiniteVector3::new(up).unwrap(),
        None,
        None,
    );
    state
        .add_procedural_surface(
            &SurfaceId::mint(id("surface", "1")).unwrap(),
            ProceduralSurface::new(
                ProceduralSurfaceId::mint(id("surface", "1:construction")).unwrap(),
                ProceduralSurfaceDefinition::Extrusion(extrusion),
                None,
            ),
        )
        .unwrap();
    state
}

#[test]
fn a_carrier_without_a_cache_is_shared_with_its_construction() {
    let first = snapshot(cacheless("Pad:Shape:A.brp"), Resolved::default());
    assert_eq!(first.resolved.records.curves[1].geometry.solved(), None);
    assert_eq!(first.resolved.records.surfaces[0].geometry.solved(), None);
    let second = snapshot(cacheless("Pocket:Shape:B.brp"), first.resolved);
    let records = &second.records;
    assert!(records.curves.is_empty(), "{:?}", records.curves);
    assert!(records.surfaces.is_empty(), "{:?}", records.surfaces);
    assert!(records.procedural_curves.is_empty());
    assert!(records.procedural_surfaces.is_empty());
    assert!(second.removed.is_empty(), "{:?}", second.removed);
}

#[test]
fn only_shared_content_keys_survive_a_delta() {
    let first = snapshot(state("A", &[("1", 1.0), ("2", 2.0)]), Resolved::default());
    let second = snapshot(state("B", &[("1", 2.0), ("2", 3.0)]), first.resolved);
    let keys = &second.resolved.keys.0;
    assert!(!keys.contains_key("fcstd:model:point#A:1"));
    assert!(keys.contains_key("fcstd:model:point#A:2"));
    assert!(!keys.contains_key("fcstd:model:point#B:2"));
    let third = snapshot(state("C", &[("1", 3.0), ("2", 2.0)]), second.resolved);
    assert!(third.records.points.is_empty());
    assert!(third.removed.is_empty());
    assert_eq!(
        third.id_map["fcstd:model:point#C:1"],
        "fcstd:model:point#B:2"
    );
    assert_eq!(
        third.id_map["fcstd:model:point#C:2"],
        "fcstd:model:point#A:2"
    );
}

#[test]
fn equal_points_take_distinct_base_ids_in_order_and_leave_the_excess_new() {
    let base = snapshot(state("A", &[("2", 1.0), ("1", 1.0)]), Resolved::default());
    let next = snapshot(
        state("B", &[("3", 1.0), ("1", 1.0), ("2", 1.0)]),
        base.resolved,
    );
    assert_eq!(
        next.id_map["fcstd:model:point#B:1"],
        "fcstd:model:point#A:1"
    );
    assert_eq!(
        next.id_map["fcstd:model:point#B:2"],
        "fcstd:model:point#A:2"
    );
    assert_eq!(next.records.points.len(), 1);
    assert_eq!(next.records.points[0].id.as_str(), "fcstd:model:point#B:3");
    assert!(next.removed.is_empty());
}

fn faces(
    prefix: &str,
    surfaces: [&str; 2],
    radial: [usize; 2],
) -> Vec<(&'static str, Vec<(String, serde_json::Value)>)> {
    let id = |kind: &str, index: usize| format!("{prefix}:{kind}{index}");
    let row = |kind: &str, index: usize, value: serde_json::Value| (id(kind, index), value);
    vec![
        (
            "faces",
            (0..2)
                .map(|index| row("face", index, cadmpeg_core::json!({"surface": surfaces[index], "loops": [id("loop", index)]})))
                .collect(),
        ),
        (
            "loops",
            (0..2)
                .map(|index| row("loop", index, cadmpeg_core::json!({"face": id("face", index), "coedges": [id("coedge", index)]})))
                .collect(),
        ),
        (
            "coedges",
            (0..2)
                .map(|index| row("coedge", index, cadmpeg_core::json!({"owner_loop": id("loop", index), "edge": "edge", "radial_next": id("coedge", radial[index])})))
                .collect(),
        ),
    ]
}

fn rows<'a>(arenas: &'a [(&'static str, Vec<(String, serde_json::Value)>)]) -> Vec<Rows<'a>> {
    arenas
        .iter()
        .map(|(arena, rows)| {
            let rows = rows
                .iter()
                .map(|(id, value)| {
                    let value: &(dyn super::Coupled + Sync) = value;
                    (id.as_str(), value)
                })
                .collect();
            (*arena, rows)
        })
        .collect()
}

fn couple(
    new: &[(&'static str, Vec<(String, serde_json::Value)>)],
    base: &[(&'static str, Vec<(String, serde_json::Value)>)],
) -> Vec<(String, String)> {
    let map = [("S0", "s0"), ("S1", "s1")]
        .into_iter()
        .map(|(new, old)| (new.to_owned(), old.to_owned()))
        .collect();
    super::couple(&rows(new), &rows(base), &map, &super::RecordIds::default())
        .unwrap()
        .into_iter()
        .map(|(new, old)| (new.to_owned(), old.to_owned()))
        .collect()
}

#[test]
fn coupled_records_pair_through_the_records_they_name() {
    let pairs = couple(
        &faces("new", ["S1", "S0"], [1, 0]),
        &faces("base", ["s0", "s1"], [1, 0]),
    );
    let expected = [
        ("coedge0", "coedge1"),
        ("coedge1", "coedge0"),
        ("face0", "face1"),
        ("face1", "face0"),
        ("loop0", "loop1"),
        ("loop1", "loop0"),
    ]
    .map(|(new, old)| (format!("new:{new}"), format!("base:{old}")));
    assert_eq!(pairs, expected);
}

#[test]
fn a_changed_reference_leaves_every_connected_record_unpaired() {
    let pairs = couple(
        &faces("new", ["S0", "S1"], [1, 1]),
        &faces("base", ["s0", "s1"], [1, 0]),
    );
    assert_eq!(pairs, Vec::new());
}

#[test]
fn a_reference_present_only_on_the_opposite_side_cannot_pair() {
    let base = faces("base", ["s0", "s1"], [1, 0]);
    let mut new = faces("new", ["S0", "S1"], [1, 0]);
    new[1].1[0].1["face"] = cadmpeg_core::json!("base:face0");
    assert!(couple(&new, &base).is_empty());
}

fn decode(name: &str) -> CadIr {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures")
            .join(name),
    )
    .unwrap();
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone()
}

fn feature(name: &str) -> FeatureId {
    FeatureId::mint(format!("fcstd:design:feature#{name}")).unwrap()
}

#[test]
fn every_stored_body_state_but_the_tip_is_an_evaluation_on_its_nearest_earlier_state() {
    let ir = decode("core_operations.FCStd");
    let after = |name: &str| Evaluated::State(Position::After(Member::Feature(feature(name))));
    let evaluation = |of: &Evaluated| {
        ir.design
            .evaluations
            .iter()
            .find(|evaluation| &evaluation.of == of)
    };
    let draft_base = evaluation(&after("DraftBase")).expect("DraftBase state");
    assert_eq!(draft_base.content.as_ref().unwrap().base, StateBase::Empty);
    assert!(evaluation(&after("Draft")).is_none());
    assert!(evaluation(&after("Hole")).is_none());
    let pattern = evaluation(&after("LinearPattern")).expect("LinearPattern state");
    assert_eq!(
        pattern.content.as_ref().unwrap().base,
        StateBase::Current(Position::After(Member::Feature(feature("PatternBase"))))
    );
    let tool = evaluation(&Evaluated::Tool(feature("Hole"))).expect("Hole tool body");
    assert_eq!(tool.content.as_ref().unwrap().base, StateBase::Empty);
    for evaluation in &ir.design.evaluations {
        let state = ir
            .resolved_evaluation_state(
                &evaluation.id,
                &cadmpeg_core::decode::ResourceLimits::default(),
            )
            .unwrap();
        assert!(
            !state.records().bodies.is_empty(),
            "{}",
            evaluation.id.as_str()
        );
    }
    for body in &ir.geometry.bodies {
        for member in [
            "DraftBase:",
            "Draft:",
            "HoleBase:",
            "Hole:",
            "PatternBase:",
            "LinearPattern:",
        ] {
            assert!(
                !body.id.as_str().contains(&format!("#{member}")),
                "{}",
                body.id.as_str()
            );
        }
    }
}

#[test]
fn the_appearance_of_a_shape_outside_the_current_geometry_is_a_loss() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/named_constraint_0.21.2_P12a.FCStd"),
    )
    .unwrap();
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let code = crate::loss::FreecadLossCode::AppearanceStateNotTransferred
        .note("")
        .code;
    let ir = decoded.ir();
    assert!(
        decoded.report().losses.iter().any(|loss| loss.code == code)
            || ir
                .model
                .appearance_bindings
                .iter()
                .any(|binding| binding.target.state.is_some())
    );
    let records = super::record_ids(&ir.geometry);
    for binding in &ir.model.appearance_bindings {
        if binding.target.state.is_some() {
            continue;
        }
        let value = json::to_value(&binding.target.entity).unwrap();
        if let Some(id) = value["value"].as_str() {
            if id.starts_with("fcstd:model:") && !id.contains(":product_definition#") {
                assert!(records.contains(id), "{id}");
            }
        }
    }
}

#[test]
fn a_binding_on_a_state_shape_names_its_state_and_resolves_there() {
    for name in [
        "core_operations.FCStd",
        "design_history.FCStd",
        "gui_appearance.FCStd",
        "named_constraint_0.21.2_P12a.FCStd",
    ] {
        let ir = decode(name);
        crate::test_support::test_archive::assert_valid_document(&ir);
        for binding in &ir.model.appearance_bindings {
            let Some(state) = &binding.target.state else {
                continue;
            };
            assert!(
                ir.design
                    .evaluations
                    .iter()
                    .any(|evaluation| evaluation.of == state.of),
                "{name}: {}",
                binding.id.as_str()
            );
        }
    }
}

/// The triangulation that an earlier shape stores displays the body and the
/// face that its state holds. The first face of the pad gets one triangle.
#[test]
fn the_triangulation_of_a_state_shape_names_its_state_and_resolves_there() {
    use crate::test_support::test_archive::{assert_valid_document, rewrite_entry};
    use cadmpeg_core::decode::ResourceLimits;

    let source = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/design_history.FCStd"),
    )
    .unwrap();
    let bytes = rewrite_entry(&source, "Pad.Shape.brp", |shape| {
        let shape = std::str::from_utf8(shape).unwrap();
        let (table, face) = ("\nTriangulations 0\n", "Fa\n0  0.000000100000000 1 0\n");
        assert!(shape.contains(table) && shape.contains(face));
        let triangle = "\nTriangulations 1\n3 1 0 0.1\n0 0 0 24 0 0 24 0 10\n1 2 3\n";
        let shape = shape.replacen(table, triangle, 1);
        shape
            .replacen(face, &format!("{face}2 1\n"), 1)
            .into_bytes()
    });
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let [mesh] = ir.model.tessellations.as_slice() else {
        panic!("one mesh: {:#?}", ir.model.tessellations);
    };
    let state = mesh.state.as_ref().unwrap();
    let after = Evaluated::State(Position::After(Member::Feature(feature("Pad"))));
    assert_eq!(state.of, after);
    let mut evaluations = ir.design.evaluations.iter();
    let evaluation = evaluations.find(|held| held.of == after).unwrap();
    let resolved = ir
        .resolved_evaluation_state(&evaluation.id, &ResourceLimits::default())
        .unwrap();
    let records = resolved.records();
    let body = mesh.of.body().unwrap();
    assert!(records.bodies.iter().any(|held| held.id == *body));
    let [face] = mesh.of.faces() else {
        panic!("one face: {:#?}", mesh.of);
    };
    assert!(records.faces.iter().any(|held| held.id == *face));
}

#[test]
fn a_geometry_decode_builds_no_shape_that_no_definition_lists() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/freecad_fcstd/fixtures/named_constraint_0.21.2_P12a.FCStd"),
    )
    .unwrap();
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    crate::test_support::test_archive::assert_valid_document(ir);
    let listed = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .collect::<std::collections::HashSet<_>>();
    assert!(!listed.is_empty());
    assert!(ir
        .geometry
        .bodies
        .iter()
        .all(|body| listed.contains(&body.id)));
    let code = crate::loss::FreecadLossCode::AppearanceStateNotTransferred
        .note("")
        .code;
    assert!(decoded.report().losses.iter().any(|loss| loss.code == code
        && loss
            .message
            .contains("are not transferred below the design depth")));
    let records = super::record_ids(&ir.geometry);
    for binding in &ir.model.appearance_bindings {
        let value = json::to_value(&binding.target.entity).unwrap();
        if let Some(id) = value["value"].as_str() {
            if id.starts_with("fcstd:model:") && !id.contains(":product_definition#") {
                assert!(records.contains(id), "{id}");
            }
        }
    }
}

#[test]
fn current_and_drained_states_close_over_a_shared_point() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let key = "Body:Shape:Body.brp";
    let mut geometry = state(key, &[("1", 3.0)]);
    let shared = geometry.points[0].id.clone();
    let member = topology(&cadmpeg_core::json!({
        "bodies": [{"id": "fcstd:model:body#Member:Shape:Member.brp:1", "kind": "general"}],
        "vertices": [{"id": "fcstd:model:vertex#Member:Shape:Member.brp:1", "point": shared}]
    }));
    geometry.bodies.extend(member.bodies);
    geometry.vertices.extend(member.vertices);
    let mut drained = super::drain(&mut geometry, &[key].into_iter().collect());
    super::close_carriers(&ctx, &mut geometry, &mut drained).unwrap();
    assert_eq!(geometry.points[0].id, shared);
    assert_eq!(drained[key].points[0].id, shared);
}

#[test]
fn a_member_snapshot_keeps_carriers_outside_the_current_extent() {
    use cadmpeg_ir::design::evaluation::CurrentState;
    use cadmpeg_ir::design::scope::DesignScope;
    let mut ir = CadIr::empty();
    ir.geometry = state("Body:Shape:Body.brp", &[("1", 3.0)]);
    let at = Position::After(Member::Feature(feature("Tip")));
    ir.design.scopes.push(DesignScope {
        definition: cadmpeg_ir::ids::ProductDefinitionId::mint("fcstd:model:definition#Document")
            .unwrap(),
        current: vec![CurrentState {
            bodies: vec![ir.geometry.bodies[0].id.clone()],
            ..CurrentState::new(
                at.clone(),
                cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
            )
        }],
        roots: Vec::default(),
        active_configuration: None,
        active_arrangements: std::collections::BTreeSet::default(),
        occurrences: BTreeMap::default(),
        unproduced: std::collections::BTreeSet::default(),
        unstated: None,
    });
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let base = super::Base::current(
        &ctx,
        &cadmpeg_ir::queries::ExtentIndex::new(&ir.geometry).unwrap(),
        at,
        &ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let shared = ir.geometry.points[0].id.clone();
    let mut member = state("Member:Shape:Member.brp", &[]);
    member.vertices = topology(&cadmpeg_core::json!({
        "vertices": [{"id": "fcstd:model:vertex#Member:Shape:Member.brp:1%40location1", "point": shared}]
    })).vertices;
    let mut drained = [("member", member)].into_iter().collect();
    super::close_carriers(&ctx, &mut ir.geometry, &mut drained).unwrap();
    let member = drained.remove("member").unwrap();
    let snapshot = snapshot(member, base.resolved);
    assert_eq!(snapshot.records.points.len(), 1);
    for vertex in &snapshot.records.vertices {
        assert!(snapshot
            .resolved
            .records
            .points
            .iter()
            .any(|point| point.id == vertex.point));
    }
}

fn points(ids: impl Iterator<Item = usize>, x: f64) -> Vec<cadmpeg_ir::topology::Point> {
    let mut points = topology(&cadmpeg_core::json!({
        "points": ids
            .map(|n| cadmpeg_core::json!({"id": format!("fcstd:model:point#{n:05}"), "position": {"x": x, "y": 0.0, "z": 0.0}}))
            .collect::<Vec<_>>(),
    }))
    .points;
    points.sort_by(|a, b| a.id.cmp(&b.id));
    points
}

type Restated = (
    Vec<cadmpeg_ir::topology::Point>,
    Vec<cadmpeg_ir::topology::Point>,
    Vec<RecordRef>,
);

fn restate(
    workers: usize,
    rows: Vec<cadmpeg_ir::topology::Point>,
    base: &[cadmpeg_ir::topology::Point],
    in_state: &(dyn Fn(&str) -> String + Sync),
) -> Result<Restated, cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let owners = [
        Owners::of(&Topology::default(), &str::to_owned),
        Owners::of(&Topology::default(), &str::to_owned),
    ];
    let mut restate = Restate {
        ctx: &ctx,
        workers,
        identities: cadmpeg_ir::schema::rewrite::typed::IdentityMap::new(|id: &str| {
            Ok(in_state(id))
        }),
        in_state,
        owners: &owners,
        removed: Vec::new(),
    };
    let (state, stated) = restate.arena(rows, base)?;
    let removed = restate.finish()?;
    Ok((state, stated, removed))
}

#[test]
fn parallel_restate_matches_serial_restate_and_its_refusals() {
    let mut rows = points(0..2500, 1.0);
    rows.extend(points(2500..5000, 2.0));
    let base = points((0..5000).step_by(2).chain(6000..6100), 1.0);
    let renamed = |id: &str| match id.strip_prefix("fcstd:model:point#") {
        Some(n) if n.ends_with('7') => format!("fcstd:model:point#{n}-renamed"),
        _ => id.to_owned(),
    };
    let serial = restate(1, rows.clone(), &base, &renamed).unwrap();
    assert_eq!(restate(4, rows.clone(), &base, &renamed).unwrap(), serial);
    assert!(!serial.1.is_empty() && serial.1.len() < serial.0.len());
    assert!(!serial.2.is_empty());

    let colliding = |id: &str| match id {
        "fcstd:model:point#04000" => "fcstd:model:point#00010".to_owned(),
        _ => id.to_owned(),
    };
    let serial = restate(1, rows.clone(), &base, &colliding).unwrap_err();
    let parallel = restate(4, rows, &base, &colliding).unwrap_err();
    assert_eq!(format!("{parallel:?}"), format!("{serial:?}"));
    assert!(format!("{serial:?}").contains("collides"));
}

#[test]
fn matching_uniform_tip_bindings_are_not_counted_outside_current_geometry() {
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::design::evaluation::CurrentState;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::refs::{Member, Position};
    use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId};
    use cadmpeg_ir::topology::Color;

    let body_key = "Body:Shape:Body.brp";
    let tip_key = "Tip:Shape:Tip.brp";
    let red = Color::from_rgba8(0xcc, 0x00, 0x00, 0xff);
    let blue = Color::from_rgba8(0x00, 0x00, 0xcc, 0xff);
    let body_id = BodyId::mint(format!("fcstd:model:body#{body_key}:1")).unwrap();
    let tip_id = BodyId::mint(format!("fcstd:model:body#{tip_key}:1")).unwrap();
    let body_face1 = FaceId::mint(format!("fcstd:model:face#{body_key}:1")).unwrap();
    let body_face2 = FaceId::mint(format!("fcstd:model:face#{body_key}:2")).unwrap();
    let tip_face = FaceId::mint(format!("fcstd:model:face#{tip_key}:1")).unwrap();
    let tip_feature = FeatureId::mint("fcstd:design:feature#Tip").unwrap();
    let red_app = AppearanceId::mint("fcstd:appearance:object#red").unwrap();
    let tip_red_app = AppearanceId::mint("fcstd:appearance:object#tip-red").unwrap();
    let blue_app = AppearanceId::mint("fcstd:appearance:object#blue").unwrap();

    let scope_id =
        cadmpeg_ir::ids::ProductDefinitionId::mint("fcstd:model:product_definition#doc").unwrap();
    let payload_meta = crate::brep::ShapePayloadMeta {
        id: "fcstd:native:shape-payload#Tip:Shape:Tip.brp".to_owned(),
        property: "fcstd:native:property#Tip:Shape".to_owned(),
        entry: "Tip.brp".to_owned(),
        root_count: Some(1),
    };
    let run = |tip_face_color: &AppearanceId, second_body_face_color: &AppearanceId| {
        let mut ir = CadIr::empty();
        ir.model.appearances = vec![
            Appearance::of_color(red_app.clone(), "FCStd ShapeColor", red),
            Appearance::of_color(tip_red_app.clone(), "FCStd ShapeColor", red),
            Appearance::of_color(blue_app.clone(), "FCStd ShapeColor", blue),
        ];
        ir.model.appearance_bindings = vec![
            AppearanceBinding::new(
                AppearanceBindingId::mint("fcstd:appearance:binding#b-body").unwrap(),
                AppearanceTarget::Body(body_id.clone()),
                red_app.clone(),
            ),
            AppearanceBinding::new(
                AppearanceBindingId::mint("fcstd:appearance:binding#b-f1").unwrap(),
                AppearanceTarget::Face(body_face1.clone()),
                red_app.clone(),
            ),
            AppearanceBinding::new(
                AppearanceBindingId::mint("fcstd:appearance:binding#b-f2").unwrap(),
                AppearanceTarget::Face(body_face2.clone()),
                second_body_face_color.clone(),
            ),
            AppearanceBinding::new(
                AppearanceBindingId::mint("fcstd:appearance:binding#t-body").unwrap(),
                AppearanceTarget::Body(tip_id.clone()),
                tip_red_app.clone(),
            ),
            AppearanceBinding::new(
                AppearanceBindingId::mint("fcstd:appearance:binding#t-face").unwrap(),
                AppearanceTarget::Face(tip_face.clone()),
                tip_face_color.clone(),
            ),
        ];
        ir.design
            .scopes
            .push(cadmpeg_ir::design::scope::DesignScope::new(
                scope_id.clone(),
            ));
        ir.design.scopes[0].current.push(CurrentState {
            bodies: vec![body_id.clone()],
            ..CurrentState::new(
                Position::After(Member::Feature(tip_feature.clone())),
                cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
            )
        });
        let design = super::Design {
            scope: scope_id.clone(),
            bodies: vec![super::BodyStates {
                members: vec![tip_feature.clone()],
                current: Some(0),
                tip: Some(0),
            }],
            member_of: [(tip_feature.clone(), (0, 0))].into_iter().collect(),
            no_tool_body: super::HashSet::default(),
            feature_of: [("fcstd:native:object#Tip".to_owned(), tip_feature.clone())]
                .into_iter()
                .collect(),
        };
        let payload = super::IntermediatePayload {
            payload: &payload_meta,
            owner: "fcstd:native:object#Tip",
            property: "Shape",
        };
        let homes = [(tip_key.to_owned(), (super::Home::Native, &payload))]
            .into_iter()
            .collect();
        let native = [tip_key.to_owned()].into_iter().collect();
        let mut losses = Vec::new();
        super::restate_references(
            &mut ir,
            &super::HashMap::default(),
            &super::HashSet::default(),
            &native,
            Some(&design),
            &homes,
            &mut losses,
        )
        .unwrap();
        assert_eq!(ir.model.appearance_bindings.len(), 3);
        losses
    };

    // Matching uniform Body + Tip bindings produce no outside-geometry loss.
    assert!(run(&tip_red_app, &red_app).is_empty());

    // Differing Tip face color is still reported.
    let differing = run(&blue_app, &red_app);
    assert_eq!(differing.len(), 1);
    assert!(differing[0].message.starts_with("1 appearance binding(s)"));

    // Non-uniform Body face colors keep the Tip face binding reported.
    let nonuniform = run(&tip_red_app, &blue_app);
    assert_eq!(nonuniform.len(), 1);
    assert!(nonuniform[0].message.starts_with("1 appearance binding(s)"));
}

#[test]
fn tip_stored_feature_with_two_bodies_does_not_repeat_them() {
    use cadmpeg_ir::design::evaluation::CurrentState;
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
    use cadmpeg_ir::ids::BodyId;

    let body_key = "Body:Shape:Body.brp";
    let tip_key = "Tip:Shape:Tip.brp";
    let c1 = BodyId::mint(format!("fcstd:model:body#{body_key}:1")).unwrap();
    let c2 = BodyId::mint(format!("fcstd:model:body#{body_key}:2")).unwrap();
    let tip1 = BodyId::mint(format!("fcstd:model:body#{tip_key}:1")).unwrap();
    let tip2 = BodyId::mint(format!("fcstd:model:body#{tip_key}:2")).unwrap();
    let tip_feature = FeatureId::mint("fcstd:design:feature#Tip").unwrap();
    let scope_id =
        cadmpeg_ir::ids::ProductDefinitionId::mint("fcstd:model:product_definition#doc").unwrap();
    let payload_meta = crate::brep::ShapePayloadMeta {
        id: "fcstd:native:shape-payload#Tip:Shape:Tip.brp".to_owned(),
        property: "fcstd:native:property#Tip:Shape".to_owned(),
        entry: "Tip.brp".to_owned(),
        root_count: Some(2),
    };
    let mut ir = CadIr::empty();
    ir.design.features.push(Feature::new(
        tip_feature.clone(),
        FeatureDefinition::new(FeatureOperation::Stored {
            bodies: Some(vec![tip1, tip2]),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        }),
    ));
    ir.design
        .scopes
        .push(cadmpeg_ir::design::scope::DesignScope::new(
            scope_id.clone(),
        ));
    ir.design.scopes[0].current.push(CurrentState {
        bodies: vec![c1.clone(), c2.clone()],
        ..CurrentState::new(
            Position::After(Member::Feature(tip_feature.clone())),
            cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
        )
    });
    let design = super::Design {
        scope: scope_id,
        bodies: vec![super::BodyStates {
            members: vec![tip_feature.clone()],
            current: Some(0),
            tip: Some(0),
        }],
        member_of: [(tip_feature.clone(), (0, 0))].into_iter().collect(),
        no_tool_body: super::HashSet::default(),
        feature_of: [("fcstd:native:object#Tip".to_owned(), tip_feature)]
            .into_iter()
            .collect(),
    };
    let payload = super::IntermediatePayload {
        payload: &payload_meta,
        owner: "fcstd:native:object#Tip",
        property: "Shape",
    };
    let homes = [(tip_key.to_owned(), (super::Home::Native, &payload))]
        .into_iter()
        .collect();
    let native = [tip_key.to_owned()].into_iter().collect();
    let mut losses = Vec::new();
    super::restate_references(
        &mut ir,
        &super::HashMap::default(),
        &super::HashSet::default(),
        &native,
        Some(&design),
        &homes,
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        ..
    } = &ir.design.features[0].definition.operation
    else {
        panic!("expected Stored");
    };
    assert_eq!(bodies, &[c1, c2], "Tip bodies must not duplicate");
}

#[test]
fn touched_member_with_empty_shape_emits_stale_empty_evaluation() {
    use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let pocket_feature = FeatureId::mint("fcstd:design:feature#Pocket").unwrap();
    let fillet_feature = FeatureId::mint("fcstd:design:feature#Fillet").unwrap();
    let body_container =
        cadmpeg_ir::design::ids::ContainerId::mint("fcstd:design:container#Body").unwrap();
    let scope_id =
        cadmpeg_ir::ids::ProductDefinitionId::mint("fcstd:model:product_definition#doc").unwrap();
    let mut ir = CadIr::empty();
    ir.design
        .containers
        .push(cadmpeg_ir::design::container::Container::Ordered {
            id: body_container.clone(),
            name: None,
            kind: cadmpeg_ir::design::container::OrderedKind::Body,
            members: vec![
                Member::Feature(pocket_feature.clone()),
                Member::Feature(fillet_feature.clone()),
            ],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
    for (id, obj) in [
        (&pocket_feature, "fcstd:native:object#Pocket"),
        (&fillet_feature, "fcstd:native:object#Fillet"),
    ] {
        let mut f = cadmpeg_ir::design::feature::Feature::new(
            id.clone(),
            cadmpeg_ir::design::feature::FeatureDefinition::new(
                cadmpeg_ir::design::feature::FeatureOperation::native(cadmpeg_ir::codec_name!(
                    "fcstd:PartDesign::Feature"
                )),
            ),
        );
        f.native_ref = cadmpeg_ir::native::native_record_id(obj.to_owned());
        ir.design.features.push(f);
    }
    ir.design
        .scopes
        .push(cadmpeg_ir::design::scope::DesignScope::new(
            scope_id.clone(),
        ));
    ir.design.scopes[0].current.push(CurrentState::new(
        Position::After(Member::Feature(fillet_feature)),
        EvaluationStatus::Current,
    ));
    let mut pocket_attrs = BTreeMap::new();
    pocket_attrs.insert("Touched".to_owned(), "1".to_owned());
    let objects = vec![crate::native::ObjectRecord {
        identity: crate::native::object_identity::ObjectIdentity::from_name("Pocket".to_owned()),
        type_name: "PartDesign::Pocket".to_owned(),
        persistent_id: None,
        view_type: None,
        attributes: pocket_attrs,
        dependencies: Vec::new(),
        dependency_allow_partial: None,
        order: 0,
        data: None,
    }];
    let base_prop = crate::native::PropertyRecord {
        id: "fcstd:native:property#Pocket:BaseFeature".to_owned(),
        owner: "fcstd:native:object#Pocket".to_owned(),
        name: "BaseFeature".to_owned(),
        type_name: "App::PropertyLink".to_owned(),
        family: crate::property_type::PropertyFamily::Unknown,
        status: None,
        order: 0,
        body: crate::native::PropertyBody::Persisted {
            values: Vec::new(),
            links: Vec::new(),
            side_entries: Vec::new(),
            dynamic: None,
        },
        xml: crate::native::RetainedXml::from_text("<Property/>".to_owned(), 0).unwrap(),
    };
    let shape_meta = crate::brep::ShapePayloadMeta {
        id: "fcstd:native:shape-payload#Pocket:Shape:Pocket.brp".to_owned(),
        property: "fcstd:native:property#Pocket:Shape".to_owned(),
        entry: "Pocket.brp".to_owned(),
        root_count: None,
    };
    let intermediate = [super::IntermediatePayload {
        payload: &shape_meta,
        owner: "fcstd:native:object#Pocket",
        property: "Shape",
    }];
    let properties = vec![base_prop];
    let mut losses = Vec::new();
    let mut state_ids = std::collections::HashMap::new();
    super::state(
        &ctx,
        &mut ir,
        &intermediate,
        &super::NameSources {
            schema: crate::persistence::Vocabulary::Objects,
            objects: &objects,
            properties: &properties,
            element_maps: &[],
            occurrences: &[],
        },
        &mut losses,
        &mut state_ids,
    )
    .unwrap();
    let found = ir.design.evaluations.iter().find(|eval| {
        eval.of == Evaluated::State(Position::After(Member::Feature(pocket_feature.clone())))
    });
    let eval = found.expect("touched empty shape must emit evaluation");
    assert!(eval.content.is_none());
    assert_eq!(eval.status, EvaluationStatus::Stale);
}
