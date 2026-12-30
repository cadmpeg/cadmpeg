// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::pmdc::PmDcReference;
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::reference_list::packed_list;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_test_support::ids::mint;

fn ellipse(ends: &[u32], state: u8) -> PmDcSketchEntityKind {
    PmDcSketchEntityKind::Ellipse {
        points: packed_list(2, ends),
        auxiliary: Vec::new(),
        center: PmDcReference::from_packed(1),
        major_direction: [FiniteReal::ONE, FiniteReal::ZERO],
        major_radius: PositiveReal::new(3.0).expect("major radius"),
        minor_radius: PositiveReal::new(2.0).expect("minor radius"),
        state,
    }
}

fn entity(kind: PmDcSketchEntityKind) -> PmDcSketchEntity {
    let mut payload: super::super::PmDcSketchEntityPayload =
        json::from_value(cadmpeg_core::json!({
            "save_version_major": 22,
            "header": {
                "header_value": 0, "header_id": 0, "next": PmDcReference::from_packed(0),
                "flags": 0, "context": PmDcReference::from_packed(0), "source_index": 0
            },
            "entity_flags": 0, "sketch": PmDcReference::from_packed(3),
            "kind": {"form": "point", "position": [0.0, 0.0],
                "endpoint_of": packed_list(2, &[]), "center_of": packed_list(2, &[]),
                "state": null, "associations": null}
        }))
        .expect("synthetic entity");
    let record_type = RecordTypeId::from_bytes(kind.record_type_id());
    payload.kind = kind;
    Located::new(
        payload,
        record_type,
        cadmpeg_ir::identity_key!("generated"),
        0,
    )
}

#[test]
fn closed_ellipse_requires_state_one_and_two_unqualified_null_ends() {
    assert!(closed_ellipse(&entity(ellipse(&[0, 0], 1))));
    assert!(closed_ellipse(&entity(ellipse(&[0, 0, 2], 1))));
    assert!(!closed_ellipse(&entity(ellipse(&[0x8000_0000, 0], 1))));
    for ends in [&[][..], &[0][..], &[1, 2][..], &[0, 1][..]] {
        assert!(!closed_ellipse(&entity(ellipse(ends, 1))));
    }
    for state in [0, 2, u8::MAX] {
        assert!(!closed_ellipse(&entity(ellipse(&[0, 0], state))));
    }
}

#[test]
fn a_bounded_ellipse_reads_its_parameter_range() {
    let point = |ordinal: u32, position: [f64; 2]| {
        let mut record = entity(PmDcSketchEntityKind::Point {
            position: position.map(|value| FiniteReal::new(value).expect("point position")),
            endpoint_of: packed_list(2, &[]),
            center_of: packed_list(2, &[]),
            tail: super::super::PointTail::Absent,
        });
        record.identity.record_ordinal = ordinal;
        record
    };
    let center = point(0, [0.0, 0.0]);
    let start = point(1, [3.0, 0.0]);
    let end = point(2, [0.0, 2.0]);
    let sources = std::collections::HashMap::from([
        (("generated", 0), Some(&center)),
        (("generated", 1), Some(&start)),
        (("generated", 2), Some(&end)),
    ]);
    let mut source = entity(ellipse(&[2, 3], 0));
    source.identity.record_ordinal = 4;
    assert_eq!(
        super::super::entity_endpoint_refs(&source, &sources),
        [start.id(), end.id()]
    );
    let curve = super::super::read_geometry(&source, &sources).expect("ellipse piece");
    let Some(PlanarCurve::Ellipse {
        radii,
        range: Some(bounds),
        ..
    }) = curve.planar
    else {
        panic!("a bounded ellipse: {:?}", curve.planar);
    };
    assert_eq!(
        radii.map(cadmpeg_ir::scalar::PositiveLength::get),
        [30.0, 20.0]
    );
    assert_eq!(
        bounds.map(cadmpeg_ir::scalar::Angle::get),
        [0.0, std::f64::consts::FRAC_PI_2]
    );
}

#[test]
fn an_ellipse_stored_smaller_radius_first_keeps_its_curve() {
    let center = entity(PmDcSketchEntityKind::Point {
        position: [FiniteReal::ZERO; 2],
        endpoint_of: packed_list(2, &[]),
        center_of: packed_list(2, &[]),
        tail: super::super::PointTail::Absent,
    });
    let sources = std::collections::HashMap::from([(("generated", 0), Some(&center))]);
    let mut kind = ellipse(&[0, 0], 1);
    let PmDcSketchEntityKind::Ellipse {
        major_radius,
        minor_radius,
        ..
    } = &mut kind
    else {
        panic!("ellipse record");
    };
    std::mem::swap(major_radius, minor_radius);
    let mut source = entity(kind);
    source.identity.record_ordinal = 4;
    let curve = super::super::read_geometry(&source, &sources).expect("ellipse entity");
    let Some(cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
        major,
        radii,
        range: None,
        ..
    }) = curve.planar
    else {
        panic!("a whole ellipse: {:?}", curve.planar);
    };
    assert_eq!(
        radii.map(cadmpeg_ir::scalar::PositiveLength::get),
        [30.0, 20.0]
    );
    let [u, v] = major.get();
    assert!(u.abs() < 1e-15 && v == 1.0, "{u} {v}");
}

#[test]
fn midpoint_controls_require_no_parameter_and_a_zero_suffix() {
    let sources = crate::test_support::sketch_curves::line_midpoint_entities();
    let index = crate::record_identity::record_index(&sources);
    let sketch = mint::<cadmpeg_ir::design::ids::SketchId>("inventor:design:sketch#generated-2");
    let reads = sources
        .iter()
        .map(|source| crate::sketch::read::ReadEntity {
            id: super::super::entity_id(source).expect("entity identity"),
            sketch: sketch.clone(),
            curve: super::super::read_geometry(source, &index).expect("source geometry"),
            construction: Some(false),
            native_ref: Some(source.id()),
            endpoint_refs: Vec::new(),
        })
        .collect::<Vec<_>>();
    let by_record = sources
        .iter()
        .zip(&reads)
        .map(|(source, read)| {
            (
                (
                    source.identity.segment_token.as_str(),
                    source.identity.record_ordinal,
                ),
                read,
            )
        })
        .collect();
    let curve_read = &reads[2].curve;
    for (version, parameter, value, admitted) in [
        (19, 0, None, true),
        (19, 0, Some(0), false),
        (20, 0, Some(0), true),
        (20, 16, Some(0), true),
        (23, 0, Some(0), true),
        (29, 0, Some(0), true),
        (31, 0, Some(0), true),
        (27, 16, Some(0), true),
        (31, 16, Some(0), true),
        (31, 0x8000_0010, Some(0), false),
        (31, 4, Some(0), false),
        (31, 16, Some(1), false),
        (31, 0, Some(1), false),
        (31, 0, None, false),
    ] {
        let mut wire = json::to_value(crate::test_support::sketch_curves::spline_midpoint())
            .expect("constraint wire");
        wire["save_version_major"] = cadmpeg_core::json!(version);
        wire["header"]["parameter"] = cadmpeg_core::json!(PmDcReference::from_packed(parameter));
        wire["kind"]["value"] = cadmpeg_core::json!(value);
        let constraint: super::super::PmDcSketchConstraint =
            json::from_value(wire).expect("synthetic constraint");
        let planar = curve_read.planar.as_ref();
        assert_eq!(midpoint_supported(&constraint, planar), admitted);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let projected = super::super::project_constraint(
            &ctx,
            &constraint,
            &by_record,
            &std::collections::HashMap::new(),
            &std::collections::HashSet::new(),
        )
        .unwrap()
        .unwrap();
        let design = super::super::read::design_constraint(
            &projected.relation,
            &reads,
            &std::collections::BTreeMap::new(),
            &std::collections::BTreeMap::new(),
        );
        assert_eq!(
            matches!(design.design.relation, SketchRelation::Midpoint { .. }),
            admitted
        );
        let loss = midpoint_loss(usize::from(!admitted));
        assert_eq!(loss.is_some(), !admitted);
        if let Some(loss) = loss {
            assert_eq!(
                loss.code.local_code(),
                InventorLossCode::SketchMidpointCurveNative.code()
            );
            assert!(loss.message.contains("control values"));
        }
    }
}

#[test]
fn unsupported_midpoint_on_open_or_face_placed_sketch_emits_no_loss() {
    let mut wire = json::to_value(crate::test_support::sketch_curves::spline_midpoint())
        .expect("constraint wire");
    wire["save_version_major"] = cadmpeg_core::json!(31);
    wire["header"]["parameter"] = cadmpeg_core::json!(PmDcReference::from_packed(0));
    wire["kind"]["value"] = cadmpeg_core::json!(1);
    let constraint: super::super::PmDcSketchConstraint =
        json::from_value(wire).expect("synthetic constraint");
    let (mut inventory, sketch) = crate::sketch::tests::closed_square_inventory();
    let line_ord = inventory
        .entities
        .iter()
        .find(|e| matches!(e.kind, super::super::PmDcSketchEntityKind::Line { .. }))
        .expect("line")
        .identity
        .record_ordinal;
    let point_ord = inventory
        .entities
        .iter()
        .find(|e| matches!(e.kind, super::super::PmDcSketchEntityKind::Point { .. }))
        .expect("point")
        .identity
        .record_ordinal;
    let mut wire = json::to_value(&constraint).expect("wire");
    wire["segment_token"] = cadmpeg_core::json!("segment");
    wire["kind"]["entity"] = cadmpeg_core::json!(PmDcReference::from_packed(line_ord + 1));
    wire["kind"]["point"] = cadmpeg_core::json!(PmDcReference::from_packed(point_ord + 1));
    wire["record_ordinal"] = cadmpeg_core::json!(30);
    wire["id"] = cadmpeg_core::json!("inventor:pmdc:sketch-constraint#segment-30");
    let mut constraint: super::super::PmDcSketchConstraint =
        json::from_value(wire).expect("midpoint");
    constraint.edit(|payload| {
        payload.header.content.flags = 0;
    });
    inventory.constraints.push(constraint);
    // Open sketch (dangling member ref) must not report native midpoint loss.
    let base_refs = {
        let (_, _, refs) = inventory.sketches[0].entities.clone().into_parts();
        refs
    };
    let set_refs = |sketch: &mut super::super::PmDcSketch, refs: Vec<PmDcReference>| {
        sketch.edit(|payload| {
            let (marker, meta, _) = payload.entities.clone().into_parts();
            payload.entities =
                crate::pmdc::PmDcReferenceList::new(marker, meta, refs).expect("refs");
        });
    };
    let mut open_refs = base_refs.clone();
    open_refs.push(PmDcReference::from_packed(31));
    open_refs.push(PmDcReference::from_packed(999));
    set_refs(&mut inventory.sketches[0], open_refs);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("ctx");
    let projected_open = crate::sketch::project(&ctx, &inventory, &[]).expect("open projection");
    assert_eq!(projected_open.unresolved_sketches, 1);
    assert_eq!(projected_open.native_midpoints, 0);
    assert!(midpoint_loss(projected_open.native_midpoints).is_none());

    // Closed sketch counts the unsupported midpoint, then face exclusion drops it.
    let mut closed_refs = base_refs;
    closed_refs.push(PmDcReference::from_packed(31));
    set_refs(&mut inventory.sketches[0], closed_refs);
    let mut projected = crate::sketch::project(&ctx, &inventory, &[]).expect("closed projection");
    assert_eq!(projected.native_midpoints, 1);
    let face = crate::sketch::tests::face_placement(&sketch.header, 1, 40);
    crate::sketch::exclude_face_placed(&mut projected, &inventory, &[face])
        .expect("face exclusion");
    assert_eq!(projected.native_midpoints, 0);
    assert!(midpoint_loss(projected.native_midpoints).is_none());
}
