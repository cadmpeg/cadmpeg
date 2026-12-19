// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
use crate::record_identity::{Located, RecordTypeId};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

fn list(indices: &[u32]) -> PmDcReferenceList {
    PmDcReferenceList::new(
        2,
        (!indices.is_empty()).then_some(PmDcListMetadata::U32([2, 0])),
        indices
            .iter()
            .copied()
            .map(PmDcReference::from_packed)
            .collect(),
    )
    .expect("synthetic reference list")
}

fn ellipse(ends: &[u32], state: u8) -> PmDcSketchEntityKind {
    PmDcSketchEntityKind::Ellipse {
        points: list(ends),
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
                "endpoint_of": list(&[]), "center_of": list(&[]),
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
fn native_curve_losses_name_each_retained_helper_and_trim_reason() {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .map(|row| row.map(|value| FiniteReal::new(value).expect("matrix value")));
    for (kind, reason) in [
        (
            PmDcSketchEntityKind::Polygon {
                reference: PmDcReference::from_packed(1),
                value: 0,
            },
            "polygon control value",
        ),
        (
            PmDcSketchEntityKind::BlockInstance {
                definition: PmDcReference::from_packed(1),
                group: PmDcReference::from_packed(2),
                masks: [0, 0],
                placement: identity,
                value: 1,
            },
            "block instance control value",
        ),
        (
            PmDcSketchEntityKind::BlockMember {
                instances: list(&[1]),
                member: PmDcReference::from_packed(2),
            },
            "block member link",
        ),
        (ellipse(&[0, 0], 2), "directed trim rule"),
    ] {
        let source = entity(kind);
        let geometry = super::super::read_geometry(&source, &std::collections::HashMap::new());
        if is_non_geometric(&source) {
            assert!(geometry.is_none());
        } else {
            let geometry = geometry.as_ref().unwrap();
            assert!(geometry.planar.is_none() && geometry.native_kind.is_some());
        }
        let expected_code = if matches!(source.kind, PmDcSketchEntityKind::Ellipse { .. }) {
            crate::loss::InventorLossCode::SketchEllipseCurveNative.code()
        } else {
            crate::loss::InventorLossCode::SketchCurveNative.code()
        };
        let losses = native_losses(&[source.clone(), source]);
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.namespace(), "inventor");
        assert_eq!(losses[0].code.local_code(), expected_code);
        assert!(losses[0].message.contains("Retained 2"));
        assert!(losses[0].message.contains(reason));
    }
    assert!(native_losses(&[entity(ellipse(&[0, 0], 1))]).is_empty());
}

#[test]
fn ellipse_projection_checks_the_stored_state() {
    let center = entity(PmDcSketchEntityKind::Point {
        position: [FiniteReal::ZERO; 2],
        endpoint_of: list(&[]),
        center_of: list(&[]),
        tail: super::super::PointTail::Absent,
    });
    let sources = std::collections::HashMap::from([(("generated", 0), Some(&center))]);
    for state in [0, 1, 2, u8::MAX] {
        let mut source = entity(ellipse(&[0, 0], state));
        source.identity.record_ordinal = 4;
        let projected = super::super::read_geometry(&source, &sources);
        let projected = projected.expect("ellipse entity");
        if state == 1 {
            assert!(matches!(&projected.planar,
                Some(PlanarCurve::Ellipse { range: None, radii, .. })
                if radii[0].get() == 30.0 && radii[1].get() == 20.0));
        } else {
            assert!(projected.planar.is_none() && projected.native_kind.is_some());
        }
    }
}

#[test]
fn a_bounded_ellipse_reads_its_parameter_range() {
    let point = |ordinal: u32, position: [f64; 2]| {
        let mut record = entity(PmDcSketchEntityKind::Point {
            position: position.map(|value| FiniteReal::new(value).expect("point position")),
            endpoint_of: list(&[]),
            center_of: list(&[]),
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
        endpoint_of: list(&[]),
        center_of: list(&[]),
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
fn untyped_and_absent_sketch_members_have_pinned_losses() {
    let unresolved = HashSet::from([("generated", 1), ("generated", 2), ("generated", 3)]);
    let losses = member_loss_counts(
        &unresolved,
        &HashSet::new(),
        [
            ("generated", 1, [7; 16]),
            ("generated", 2, [7; 16]),
            ("generated", 4, [8; 16]),
            ("other", 3, [9; 16]),
        ],
    );
    assert_eq!(losses.len(), 2);
    for loss in &losses {
        assert_eq!(loss.code.namespace(), "inventor");
        assert_eq!(
            loss.code.local_code(),
            crate::loss::InventorLossCode::SketchMemberNative.code()
        );
    }
    assert!(losses[0].message.contains("Retained 2"));
    assert!(losses[0]
        .message
        .contains("07070707070707070707070707070707"));
    assert!(losses[0]
        .message
        .contains("byte grammar and curve operands"));
    assert!(losses[1].message.contains("Retained 1"));
    assert!(losses[1].message.contains("source record is absent"));
    assert!(member_loss_counts(
        &HashSet::new(),
        &HashSet::new(),
        [("generated", 1, [7; 16])]
    )
    .is_empty());
}

#[test]
fn midpoint_controls_require_no_parameter_and_a_zero_suffix() {
    let sources = crate::test_support::sketch_curves::line_midpoint_entities();
    let index = cadmpeg_core::decode::unique_index(sources.iter().map(|source| {
        (
            (
                source.identity.segment_token.as_str(),
                source.identity.record_ordinal,
            ),
            source,
        )
    }));
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("inventor:design:sketch#generated-2")
        .expect("sketch");
    let reads = sources
        .iter()
        .map(|source| crate::sketch::read::ReadEntity {
            id: super::super::entity_id(source).expect("entity identity"),
            sketch: sketch.clone(),
            curve: super::super::read_geometry(source, &index).expect("source geometry"),
            construction: false,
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
        );
        assert_eq!(
            matches!(design.design.relation, SketchRelation::Midpoint { .. }),
            admitted
        );
        let mut inventory = SketchInventory {
            projection_links: Vec::new(),
            edge_items: Vec::new(),
            selector_sources: Vec::new(),
            sketches: Vec::new(),
            entities: sources.clone(),
            transforms: Vec::new(),
            directions: Vec::new(),
            constraints: vec![constraint],
            text_members: Vec::new(),
            issues: Vec::new(),
        };
        let losses = relation_losses(&inventory);
        let assumed = admitted && parameter == 16;
        assert_eq!(losses.len(), usize::from(!admitted || assumed));
        if assumed {
            assert_eq!(
                losses[0].code.local_code(),
                InventorLossCode::SketchMidpointParameterAssumed.code()
            );
            assert!(losses[0].message.contains(
                "unqualified midpoint constraint-header parameter word 16 as naming no parameter"
            ));
            let mut second = inventory.constraints[0].clone();
            second.identity.record_ordinal += 1;
            inventory.constraints.push(second);
            let losses = relation_losses(&inventory);
            assert_eq!(losses.len(), 2);
            assert!(losses.iter().all(|loss| {
                loss.code.local_code() == InventorLossCode::SketchMidpointParameterAssumed.code()
            }));
        } else if !admitted {
            let loss = &losses[0];
            assert_eq!(
                loss.code.local_code(),
                InventorLossCode::SketchMidpointCurveNative.code()
            );
            assert!(loss.message.contains("control values"));
        }
    }
}

#[test]
fn unknown_member_classes_keep_their_type_counts_and_pinned_loss() {
    let unresolved = HashSet::from([("generated", 0), ("generated", 1), ("generated", 2)]);
    let types = [
        [
            0x2b, 0x11, 0x7b, 0x31, 0xd3, 0x11, 0x7c, 0x7a, 0x60, 0x00, 0x1c, 0xb3, 0xd1, 0xc1,
            0xfb, 0xb0,
        ],
        [
            0x84, 0x5c, 0x3b, 0xbf, 0xd2, 0x11, 0x2a, 0xe9, 0x60, 0x00, 0x4b, 0xb3, 0x89, 0x32,
            0xed, 0xb0,
        ],
        [
            0x6d, 0x37, 0xc7, 0x43, 0xb5, 0x48, 0x53, 0xfb, 0x86, 0xf9, 0x13, 0x92, 0x00, 0x29,
            0xb0, 0xd0,
        ],
    ];
    let losses = member_loss_counts(
        &unresolved,
        &HashSet::new(),
        types.into_iter().enumerate().map(|(ordinal, id)| {
            (
                "generated",
                u32::try_from(ordinal).expect("synthetic ordinal"),
                id,
            )
        }),
    );
    assert_eq!(losses.len(), 3);
    for loss in losses {
        assert_eq!(loss.code.local_code(), "sketch.member-native");
        assert!(loss.message.contains("Retained 1"));
        assert!(loss
            .message
            .contains("byte grammar and curve operands remain unresolved"));
    }
}

#[test]
fn non_geometric_relation_gate_checks_each_entity_operand_slot() {
    for (source, operands) in crate::test_support::sketch_relations::entity_operand_cases() {
        for index in 0..=6 {
            assert_eq!(
                relation_stays_native(&source, |reference| reference.index() == index),
                operands.contains(&index),
                "{:?}: operand {index}",
                source.kind
            );
        }
    }
}
