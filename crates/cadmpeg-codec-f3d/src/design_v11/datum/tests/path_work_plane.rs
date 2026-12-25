// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn a_path_work_plane_without_extra_offset_resolves_sketch_curve_selections() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use cadmpeg_f3d_native::records::feature::path_features::pipe::SELECTION_BASE;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignWorkPlaneInput, DesignWorkPlaneSketchCurveInput,
    };
    use cadmpeg_f3d_native::records::placement_construction::PlacementReference;
    use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::construction::InputRole;
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

    const OWNER: u32 = 471;
    const CURVE1: u32 = 476;
    const CURVE2: u32 = 480;
    const SKETCH_PLACE: u64 = 100;
    const SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";

    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let real = ValueKind::Quantity(Quantity::REAL);

    for (label, count, dup, unresolved, expect_ok) in [
        ("single curve", 1, false, false, true),
        ("two curves", 2, false, false, false),
        ("duplicate curve", 2, true, false, false),
        ("unresolved curve", 1, false, true, false),
    ] {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = 13;
        placement.fields.values.count.value = 1;
        placement.fields.values.members = vec![local(OWNER)];
        placement.fields.extra_offset = None;
        placement.fields.plane_references.count.value = 0;
        placement
            .fields
            .edge_references
            .as_mut()
            .unwrap()
            .count
            .value = 0;
        let members = if count == 1 {
            vec![u64::from(OWNER), placement.record_index, u64::from(CURVE1)]
        } else {
            vec![
                u64::from(OWNER),
                placement.record_index,
                u64::from(CURVE1),
                u64::from(if dup { CURVE1 } else { CURVE2 }),
            ]
        };
        let mut scope = crate::test_support::work_plane::scope_referencing(&members);
        assert!(bind(
            std::slice::from_mut(&mut scope),
            std::slice::from_ref(&placement)
        )
        .is_empty());
        let mut inputs = vec![DesignWorkPlaneInput::SketchCurve(
            DesignWorkPlaneSketchCurveInput {
                record_index: CURVE1,
                sketch_placement_record: SKETCH_PLACE,
                curve_identity: 11,
                sketch_placement_offset: 29,
            },
        )];
        if count == 2 && !dup {
            inputs.push(DesignWorkPlaneInput::SketchCurve(
                DesignWorkPlaneSketchCurveInput {
                    record_index: CURVE2,
                    sketch_placement_record: SKETCH_PLACE,
                    curve_identity: 12,
                    sketch_placement_offset: 29,
                },
            ));
        }
        scope.work_plane_frame_mut().unwrap().input_selections = Some(inputs);
        let list = (
            cadmpeg_f3d_native::ids::native_stream(&scope.id)
                .unwrap()
                .to_owned(),
            scope.record_index,
        );
        let mut document = Document::new([scope]);
        document
            .records
            .design_placement_constructions
            .push(placement);
        let entities = if count == 1 {
            vec![u64::from(CURVE1)]
        } else {
            vec![u64::from(CURVE1), u64::from(CURVE2)]
        };
        document.records.design_types.push(
            SegmentType::try_new(
                "f3d:Design/MetaStream.dat:design-type#0".to_string(),
                SegmentTypeData {
                    byte_offset: 0,
                    type_guid: SELECTION_GUID.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: BaseTypeGuid::Guid {
                        value: SELECTION_BASE.to_owned().try_into().unwrap(),
                        offset: 0,
                    },
                    version: 1,
                    version_offset: 0,
                    module: "Fusion".into(),
                    entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        entities,
                    ),
                },
            )
            .unwrap(),
        );
        let sp = DesignSketchPlacement {
            id: "f3d:Design/BulkStream.dat:design-sketch-placement#100".to_owned(),
            scope_record_index: None,
            entity_id: format!("Sketch_{SKETCH_PLACE}").try_into().unwrap(),
            display_name: None,
            visibility: None,
            class_tag: "400".to_owned().try_into().unwrap(),
            record_index: u32::try_from(SKETCH_PLACE).unwrap(),
            paired_class_tag: "400".to_owned().try_into().unwrap(),
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        };
        let sketch_id = crate::record_ids::neutral_sketch_id(&sp);
        document.records.design_sketch_placements.push(sp);
        if !unresolved {
            for (idx, pid, px) in [(1_u32, 11_u64, 1.0_f64), (2, 12, 2.0)] {
                let native_id = format!("f3d:Design/BulkStream.dat:sketch-curve-identity#{idx}");
                document
                    .records
                    .sketch_curve_identities
                    .push(SketchCurveIdentity {
                        id: native_id.clone(),
                        record_index: idx,
                        owner_reference: Some(u32::try_from(SKETCH_PLACE).unwrap()),
                        geometry_group: None,
                        class_tag: "289".to_owned().try_into().unwrap(),
                        byte_offset: u64::from(idx),
                        geometry_offset: 0,
                        entity_genesis: None,
                        primary_id: std::num::NonZeroU64::new(pid).unwrap(),
                        secondary_id: 0,
                        geometry: Some(SketchCurveGeometry::Line {
                            start: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                            end: FinitePoint3::new(Point3::new(10.0, 0.0, 0.0)).unwrap(),
                            direction: UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0))
                                .unwrap(),
                            normal: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
                        }),
                        planar_z_noise: None,
                        tail_marker: Some(0),
                        construction: Some(false),
                        fixed: Some(false),
                    });
                document.sketches.entities.push(SketchEntity {
                    id: SketchEntityId::mint(format!("f3d:model:sketch-entity#{pid}")).unwrap(),
                    sketch: sketch_id.clone(),
                    definition: EntityDefinition::Free(PlanarCurve::Point(
                        cadmpeg_ir::units::FinitePoint2::new(Point2::new(px, 0.0)).unwrap(),
                    )),
                    roles: Vec::new(),
                    construction: Some(false),
                    centerline: None,
                    native: None,
                    native_options: BTreeMap::default(),
                    source_settings: BTreeMap::default(),
                    native_ref: cadmpeg_ir::native::native_record_id(native_id),
                });
            }
        }
        document = document.parameter(
            "PathDistance",
            real.clone(),
            ParameterValue::Number(FiniteReal::new(0.5).unwrap()),
        );
        let native = format!("f3d:Design/BulkStream.dat:design-parameter#{OWNER}");
        document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list,
                ordinal: 0,
                owner_index: OWNER,
                evaluated: FiniteReal::new(0.5).unwrap(),
            },
        );
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("{label}: expected datum")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("{label}: expected plane")
        };
        let unread = stated
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::WorkPlaneConstructionUnread.kind());
        let unchecked = stated
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::WorkPlaneInputRolesUnchecked.kind());
        if expect_ok {
            assert!(!unread && unchecked, "{label}: {:?}", stated.losses);
            assert_eq!(
                plane.inputs[0].role,
                Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::AtParameter,
                })
            );
            assert_eq!(
                plane.inputs[1].role,
                Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Perpendicular,
                })
            );
            let Some(InputReference::Picks(sel)) = &plane.inputs[0].reference else {
                panic!("{label}: expected picks")
            };
            let Picks::Named(members) = &sel.picks else {
                panic!("{label}: expected named")
            };
            assert_eq!(members.as_slice().len(), count, "{label}");
            assert!(members
                .as_slice()
                .iter()
                .all(|pick| matches!(pick.target, PickTarget::SketchEntity(_))));
        } else {
            assert!(unread && !unchecked, "{label}: {:?}", stated.losses);
        }
    }
}
