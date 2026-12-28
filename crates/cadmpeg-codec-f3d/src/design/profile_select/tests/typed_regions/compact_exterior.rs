// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_members::Operands;

const COMPACT_UNION_LINEAR_TOLERANCE: f64 = 1.0e-7;
const COMPACT_UNION_ANGULAR_TOLERANCE: f64 = 1.0e-9;

#[test]
fn compact_exteriors_bind_for_a_join_from_a_face_without_cap_assumptions() {
    use crate::design::extrude_travel::TravelStart;
    use crate::design::profile_select::{
        bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
        SketchCurveSelectionResolution,
    };
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
    };
    use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;

    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let ends = [
        ((0.0, 0.0), (4.0, 0.0)),
        ((4.0, 0.0), (4.0, 3.0)),
        ((4.0, 3.0), (0.0, 3.0)),
        ((0.0, 3.0), (0.0, 0.0)),
        ((2.0, 0.0), (2.0, 3.0)),
    ];
    let entities = ends
        .iter()
        .zip(1u64..)
        .map(|((a, b), id)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, id, 0),
                sketch_id.clone(),
                SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let curves = (1u32..=5)
        .map(|id| stream_sketch_curve(id + 30, u64::from(id), 0))
        .collect::<Vec<_>>();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let mut group = group();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    group
        .try_set_members(group.members()[..1].to_vec())
        .unwrap();
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id.clone()));
    let groups = [group];
    let mut selections = [loop_selection(10, 0, &[1], true)];
    for value in &mut selections {
        value.groups[0].region[0].entries = (1u64..=4)
            .map(|primary| DesignProfileCurveEntry {
                primary_id: primary,
                primary_id_offset: 548 + 40 * (primary - 1),
                secondary_id: 0,
                entry_fields: [0, 1, 1],
                assumed_kind: None,
            })
            .collect();
        value.identity_end_offset = value.lists_end().unwrap();
    }
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
        "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
        "compact_tail_flags": [false, false]
    }))
    .unwrap();
    let scope = DesignParameterScope::try_empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..Default::default()
        })),
        7,
    )
    .unwrap();
    let mut extrusion = crate::test_support::extrusion::new_body(&scope, profile);
    extrusion.travel.operation = DesignExtrudeOperation::Join;
    extrusion.travel.start = TravelStart::Faces {
        group: "stream:start".to_owned(),
        offset: 0.0,
    };
    let work = ProfileGeometryWork::new();
    let scope_histories = HashMap::new();
    crate::test_support::with_decode_context(|ctx| {
        let losses = bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &groups,
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &selections,
                        placements: &placements,
                        curve_identities: &curves,
                        sketches: &sketches,
                        sketch_entities: &entities,
                        spatial_sketches: &[],
                        spatial_sketch_entities: &[],
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &[],
                    scope_histories: &scope_histories,
                    linear_tolerance: COMPACT_UNION_LINEAR_TOLERANCE,
                    angular_tolerance: COMPACT_UNION_ANGULAR_TOLERANCE,
                    profile_work: &work,
                    ctx,
                },
            },
        )
        .unwrap();
        assert!(losses.is_empty());
    });
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { sketch, regions }) = extrusion.profile
    else {
        panic!("compact exterior regions");
    };
    assert_eq!(sketch, sketch_id);
    assert_eq!(regions.len(), 2);
    assert!(regions
        .iter()
        .all(|region| matches!(region, SketchProfileRegion::Trimmed { .. })));
    assert!(!extrusion.inferred);
    assert!(work.losses().is_empty());
}
