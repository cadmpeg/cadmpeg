// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::swept::{
    HelicalSection, HelicalSweep, HelixLaw, HelixShape, HelixTaper, SectionPlacement, SectionShape,
};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Hand, Targets};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::Exactness;

use crate::design_v11::body::tests::{group, scope, state, Document, Stated};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::coil::{
    DesignCoilExtent, DesignCoilScope, DesignCoilSection, DesignCoilSectionPlacement,
    DesignCoilTransform,
};
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::identity::{MaybeRecordedValue, RecordedValue};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

fn stored() -> DesignCoilScope {
    DesignCoilScope {
        operation: Some(RecordedValue {
            value: DesignExtrudeOperation::NewBody,
            offset: 62,
        }),
        extent: Some(MaybeRecordedValue::Unlocated(
            DesignCoilExtent::RevolutionsHeight,
        )),
        section: Some(MaybeRecordedValue::Unlocated(DesignCoilSection::Circular)),
        section_placement: Some(MaybeRecordedValue::Unlocated(
            DesignCoilSectionPlacement::Inside,
        )),
        clockwise: Some(MaybeRecordedValue::Located(RecordedValue {
            value: true,
            offset: 25,
        })),
        placement: None,
        transform: Some(DesignCoilTransform {
            transform: [
                [1.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 2.0],
                [0.0, 0.0, 1.0, 3.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
            transform_offset: 77,
        }),
    }
}

const ROLES: [(&str, Quantity, f64); 6] = [
    ("Diameter", Quantity::LENGTH, 20.0),
    ("SectionSize", Quantity::LENGTH, 2.0),
    ("TaperAngle", Quantity::ANGLE, 0.0),
    ("Revolutions", Quantity::REAL, 3.0),
    ("Height", Quantity::LENGTH, 15.0),
    ("Pitch", Quantity::LENGTH, 5.0),
];

fn id(role: &str) -> ParameterId {
    let ordinal = ROLES.iter().position(|(name, ..)| *name == role).unwrap();
    ParameterId::mint(format!("f3d:model:parameter#{ordinal}")).unwrap()
}

fn dimension<T>(role: &str) -> Dimension<T> {
    Dimension::Parameter(id(role))
}

fn document(stored: DesignCoilScope, changed: Option<(&str, f64)>) -> Document {
    let mut scope = scope(DesignFeatureKind::CoilPrimitive);
    if let DesignScopePayloadMut::CoilPrimitive(slot) = scope.payload_mut() {
        *slot = Some(stored);
    }
    let mut document = Document::new([scope]);
    for (role, quantity, value) in ROLES {
        let value = changed
            .filter(|(name, _)| *name == role)
            .map_or(value, |(_, value)| value);
        document = document.parameter(
            role,
            ValueKind::Quantity(quantity),
            ParameterValue::Number(FiniteReal::new(value).unwrap()),
        );
    }
    document
}

fn swept(stated: &Stated) -> &HelicalSweep {
    let FeatureOperation::HelicalSweep(sweep) = &stated.operation else {
        panic!("expected a helical sweep")
    };
    sweep
}

#[test]
fn a_negative_driving_length_advances_the_helix_against_its_stored_axis() {
    for (extent, role, law) in [
        (
            DesignCoilExtent::RevolutionsHeight,
            "Height",
            HelixLaw::HeightTurns {
                height: Some(Dimension::Literal(PositiveLength::new(15.0).unwrap())),
                turns: Some(dimension("Revolutions")),
            },
        ),
        (
            DesignCoilExtent::RevolutionsPitch,
            "Pitch",
            HelixLaw::PitchTurns {
                pitch: Some(Dimension::Literal(PositiveLength::new(15.0).unwrap())),
                turns: Some(dimension("Revolutions")),
            },
        ),
    ] {
        let mut coil = stored();
        coil.extent = Some(MaybeRecordedValue::Unlocated(extent));
        let stated = document(coil, Some((role, -15.0))).stated();
        assert!(stated.losses.is_empty(), "{role}");
        let helix = &swept(&stated).helix;
        assert_eq!(
            helix.shape,
            HelixShape::Helix {
                law: Some(law),
                taper: Some(HelixTaper::Angle(dimension("TaperAngle"))),
            }
        );
        let frame = helix.placement.resolved.as_ref().unwrap();
        assert_eq!(frame.origin.get(), Point3::new(10.0, 20.0, 30.0));
        assert_eq!(*frame.x_axis.as_raw(), Vector3::new(1.0, 0.0, 0.0));
        assert_eq!(*frame.y_axis.as_raw(), Vector3::new(0.0, -1.0, 0.0));
        assert_eq!(*frame.z_axis.as_raw(), Vector3::new(0.0, 0.0, -1.0));
        assert_eq!(helix.hand, Some(Dimension::Literal(Hand::Right)));
        let inexact = stated.inexact();
        assert_eq!(inexact.len(), 2, "{role}");
        assert!(inexact
            .iter()
            .all(|(_, exactness)| *exactness == Exactness::Derived));
    }
}

#[test]
fn driving_lengths_that_advance_opposite_ways_are_not_bound() {
    let mut coil = stored();
    coil.extent = Some(MaybeRecordedValue::Unlocated(DesignCoilExtent::HeightPitch));
    let stated = document(coil, Some(("Height", -15.0))).stated();
    assert!(stated.marked);
    assert!(stated.lost("the pitch, the height"));
    let helix = &swept(&stated).helix;
    assert_eq!(
        helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::PitchHeight {
                pitch: None,
                height: None,
            }),
            taper: Some(HelixTaper::Angle(dimension("TaperAngle"))),
        }
    );
    let frame = helix.placement.resolved.as_ref().unwrap();
    assert_eq!(*frame.z_axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn a_zero_driving_height_is_not_bound() {
    let stated = document(stored(), Some(("Height", 0.0))).stated();
    assert!(stated.marked);
    assert!(stated.lost("the height"));
    assert_eq!(
        swept(&stated).helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::HeightTurns {
                height: None,
                turns: Some(dimension("Revolutions")),
            }),
            taper: Some(HelixTaper::Angle(dimension("TaperAngle"))),
        }
    );
}

#[test]
fn a_join_with_an_empty_state_makes_a_new_body_and_misses_no_target() {
    let mut coil = stored();
    coil.operation = Some(RecordedValue {
        value: DesignExtrudeOperation::Join,
        offset: 62,
    });
    let mut document = document(coil, None);
    assert!(document.stated().lost("the target bodies"));
    document.records.design_parameter_scopes[0].input_states = vec![state(4, Vec::new())];
    let stated = document.stated();
    assert!(stated.complete());
    assert_eq!(swept(&stated).output.boolean, Some(Boolean::NewBody));
}

#[test]
fn a_coil_support_names_its_one_registered_origin_plane() {
    use crate::test_support::origin_types::{component_row, origin_design_types};
    use cadmpeg_f3d_native::records::feature::coil::{DesignCoilPlacement, DesignCoilSelection};
    use cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm;
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};

    let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let down = [0.0, 0.0, -1.0];
    let on_xy = ([x, y, z], [1.0, 2.0, 0.0]);
    let above_xy = ([x, y, z], [1.0, 2.0, 3.0]);
    let on_xz = ([x, down, y], [1.0, 0.0, 3.0]);
    let under_xy = ([y, x, down], [1.0, 2.0, 0.0]);
    let on_yz = ([y, z, x], [0.0, 2.0, 3.0]);
    let (xy, xz, yz) = (
        PrincipalEntity::XyPlane,
        PrincipalEntity::XzPlane,
        PrincipalEntity::YzPlane,
    );
    for (identity, secondary, second_origin, (axes, origin), expected) in [
        (43, false, false, on_xy, Some((xy, true))),
        (43, false, false, under_xy, Some((xy, true))),
        (44, false, false, on_xz, Some((xz, true))),
        (45, false, false, on_yz, Some((yz, true))),
        (43, false, false, above_xy, Some((xy, false))),
        (43, false, false, on_xz, Some((xy, false))),
        (44, false, false, on_xy, Some((xz, false))),
        (45, false, false, on_xz, Some((yz, false))),
        (40, false, false, on_xy, None),
        (99, false, false, on_xy, None),
        (43, true, false, on_xy, None),
        (43, false, true, on_xy, None),
    ] {
        let mut stored = stored();
        let row = |row: usize| [axes[0][row], axes[1][row], axes[2][row], origin[row]];
        stored.transform.as_mut().unwrap().transform =
            [row(0), row(1), row(2), [0.0, 0.0, 0.0, 1.0]]
                .try_into()
                .unwrap();
        stored.placement = Some(DesignCoilPlacement {
            selection_record_index: 100,
            selection_record_byte_offset: 0,
            selection_class_tag: "300".to_owned().try_into().unwrap(),
            selection: DesignCoilSelection::Persistent {
                asset_id: "00112233-4455-4677-8899-aabbccddeeff"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                context_id: "11223344-5566-4788-99aa-bbccddeeff00"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                serialization_form: SelectionSerializationForm::Zero,
                identity_record_index: 103,
                primary_identity: identity,
                secondary: secondary.then_some(
                    cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                        identity: 1,
                        curve_identity: None,
                    },
                ),
            },
            transform_record_index: 104,
            transform_record_byte_offset: 0,
            transform_class_tag: "301".to_owned().try_into().unwrap(),
            explicit_transform: stored.transform.as_ref().map(|frame| {
                cadmpeg_f3d_native::records::identity::Located {
                    value: frame.transform,
                    offset: frame.transform_offset,
                }
            }),
        });
        let mut document = document(stored, None);
        document.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
        document
            .records
            .design_types
            .push(component_row("f3d:Design/MetaStream.dat", [1]));
        if second_origin {
            document
                .records
                .design_types
                .extend(origin_design_types("f3d:Design/MetaStream.dat", 50));
        }
        let stated = document.stated();
        let placement = &swept(&stated).helix.placement;
        assert_eq!(
            placement.resolved.as_ref().unwrap().origin.get(),
            Point3::new(origin[0] * 10.0, origin[1] * 10.0, origin[2] * 10.0)
        );
        let [input] = placement.inputs.as_slice() else {
            panic!("expected one support")
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("expected support picks")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected named support")
        };
        let [pick] = picks.as_slice() else {
            panic!("expected one support pick")
        };
        assert!(pick.native.is_some());
        match expected {
            Some((entity, _)) => assert_eq!(
                pick.target,
                PickTarget::Principal {
                    entity,
                    container: None
                }
            ),
            None => assert!(
                matches!(pick.target, PickTarget::Native { .. }),
                "identity={identity} secondary={secondary} second_origin={second_origin}"
            ),
        }
        assert_eq!(
            stated
                .losses
                .iter()
                .any(|loss| loss.code == F3dLossCode::CoilSupportSelectionAssumed.kind()),
            expected.is_some_and(|(_, agrees)| !agrees)
        );
    }
}

#[test]
fn a_short_compact_coil_is_read_through_the_compact_lanes_with_a_loss() {
    use crate::layout::{
        coil_short_ten_reference_compact_scope as short, coil_ten_reference_compact_prologue as ten,
    };
    let coil = |length: Option<usize>| {
        let mut coil = stored();
        coil.operation = Some(RecordedValue {
            value: DesignExtrudeOperation::NewBody,
            offset: cadmpeg_core::decode::u64_from_index(ten::OPERATION),
        });
        let mut document = document(coil, None);
        document.records.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        (101..111).collect(),
                    );
                if let Some(length) = length {
                    draft.paired_byte_offset =
                        draft.byte_offset + cadmpeg_core::decode::u64_from_index(length);
                }
                draft.layout_fixture_frame();
            })
            .unwrap();
        document.stated()
    };
    for (length, assumed) in [(None, false), (Some(short::LEN), true)] {
        let stated = coil(length);
        assert_eq!(
            stated.noted(F3dLossCode::CoilShortControlsAssumed),
            assumed,
            "{length:?}"
        );
        assert!(stated.complete(), "{:?}", stated.losses);
        assert_eq!(
            section(&stated).0,
            &SectionShape::Circle {
                diameter: Some(dimension("SectionSize")),
                inner_diameter: None,
            }
        );
        assert_eq!(
            swept(&stated).helix.hand,
            Some(Dimension::Literal(Hand::Right))
        );
        assert_eq!(swept(&stated).output.boolean, Some(Boolean::NewBody));
    }
}

#[test]
fn a_long_coil_takes_its_target_group_before_or_after_the_other_references() {
    for (role, ordinal, read) in [
        (DesignOperandRole::BODIES_A, 0, true),
        (DesignOperandRole::BODIES_B, 8, true),
        (DesignOperandRole::BODIES_B, 0, false),
        (DesignOperandRole::BODIES_A, 8, false),
    ] {
        let mut coil = stored();
        coil.operation = Some(RecordedValue {
            value: DesignExtrudeOperation::Cut,
            offset: 22,
        });
        let mut document = document(coil, None);
        let group_record = 100 + 10 * ordinal;
        let members: Vec<u32> = (0..10)
            .map(|position| {
                if position == ordinal {
                    group_record
                } else {
                    200 + position
                }
            })
            .collect();
        document.records.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(members.clone());
                draft.layout_fixture_frame();
            })
            .unwrap();
        assert!(document.records.design_parameter_scopes[0].coil_has_ten_reference_target());
        let stated = document
            .groups([group(ordinal, group_record, &[301], role)])
            .stated();
        let Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(targets)),
        }) = &swept(&stated).output.boolean
        else {
            panic!("expected a cut")
        };
        assert_eq!(
            targets.picks != Picks::Unread,
            read,
            "{role:?} at {ordinal}"
        );
    }
}

fn section(stated: &Stated) -> (&SectionShape, Option<SectionPlacement>) {
    let HelicalSection::Generated { shape, placement } = &swept(stated).section else {
        panic!("expected a generated section")
    };
    (shape, *placement)
}

#[test]
fn a_coil_support_whose_frame_origin_is_out_of_range_names_the_frame() {
    use cadmpeg_f3d_native::records::feature::coil::{DesignCoilPlacement, DesignCoilSelection};
    use cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm;

    // The origin is finite in centimetres and infinite in millimetres.
    let out_of_range = [
        [1.0, 0.0, 0.0, 1.0e308],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut stored = stored();
    stored.transform = None;
    stored.placement = Some(DesignCoilPlacement {
        selection_record_index: 100,
        selection_record_byte_offset: 0,
        selection_class_tag: "300".to_owned().try_into().unwrap(),
        selection: DesignCoilSelection::Persistent {
            asset_id: "00112233-4455-4677-8899-aabbccddeeff"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id: "11223344-5566-4788-99aa-bbccddeeff00"
                .to_owned()
                .try_into()
                .unwrap(),
            serialization_form: SelectionSerializationForm::Zero,
            identity_record_index: 103,
            primary_identity: 43,
            secondary: None,
        },
        transform_record_index: 104,
        transform_record_byte_offset: 0,
        transform_class_tag: "301".to_owned().try_into().unwrap(),
        explicit_transform: Some(cadmpeg_f3d_native::records::identity::Located {
            value: out_of_range.try_into().unwrap(),
            offset: 77,
        }),
    });
    let stated = document(stored, None).stated();
    let placement = &swept(&stated).helix.placement;
    assert!(placement.resolved.is_none());
    assert_eq!(placement.inputs.len(), 1);
    assert!(stated.marked && stated.lost("the placement frame"));
}

#[test]
fn a_coil_that_makes_a_new_body_names_the_target_bodies_that_it_holds() {
    let group = |members: &[u32]| [group(0, 100, members, DesignOperandRole::BODIES_B)];
    let stated = document(stored(), None).groups(group(&[101])).stated();
    assert!(stated.marked && stated.lost("the bodies of a new body"));
    assert!(document(stored(), None)
        .groups(group(&[]))
        .stated()
        .complete());
}

#[test]
fn coil_support_resolves_component_origin_in_multi_component_stream() {
    use crate::test_support::origin_types::{component_row, origin_design_types};
    use cadmpeg_f3d_native::records::feature::coil::{DesignCoilPlacement, DesignCoilSelection};
    use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
    use cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm;
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};

    const ROOT_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-000000000001";
    const PART_UUID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-000000000002";
    const STREAM: &str = "f3d:Design/BulkStream.dat";
    const META: &str = "f3d:Design/MetaStream.dat";

    let mut stored = stored();
    stored.transform.as_mut().unwrap().transform = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap();
    stored.placement = Some(DesignCoilPlacement {
        selection_record_index: 100,
        selection_record_byte_offset: 0,
        selection_class_tag: "300".to_owned().try_into().unwrap(),
        selection: DesignCoilSelection::Persistent {
            asset_id: "00112233-4455-4677-8899-aabbccddeeff"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id: "11223344-5566-4788-99aa-bbccddeeff00"
                .to_owned()
                .try_into()
                .unwrap(),
            serialization_form: SelectionSerializationForm::Zero,
            identity_record_index: 103,
            primary_identity: 63,
            secondary: None,
        },
        transform_record_index: 104,
        transform_record_byte_offset: 0,
        transform_class_tag: "301".to_owned().try_into().unwrap(),
        explicit_transform: stored.transform.as_ref().map(|frame| {
            cadmpeg_f3d_native::records::identity::Located {
                value: frame.transform,
                offset: frame.transform_offset,
            }
        }),
    });
    let mut document = document(stored, None);
    let part_id =
        cadmpeg_ir::ids::ProductDefinitionId::mint(format!("f3d:model:component#{PART_UUID}"))
            .unwrap();
    document.records.design_parameter_scopes[0].product_owner =
        Some(cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner::Component(part_id));
    let mut types = origin_design_types(META, 10);
    types.extend(origin_design_types(META, 60));
    types.push(component_row(META, [1, 50]));
    document.records.design_types = types;
    document.records.design_component_naming_spaces = [(1, ROOT_UUID), (50, PART_UUID)]
        .map(|(record, uuid)| DesignComponentNamingSpace {
            id: format!("{STREAM}:design-component-naming-space#{record}"),
            byte_offset: 0,
            component_record_index: record,
            context_uuid: uuid.to_owned().try_into().unwrap(),
            context_uuid_offset: 0,
            name: None,
            name_offset: None,
            body_context: None,
        })
        .into();
    let stated = document.stated();
    let [input] = swept(&stated).helix.placement.inputs.as_slice() else {
        panic!("expected one placement input");
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("expected pick reference");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks");
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Principal {
            entity: PrincipalEntity::XyPlane,
            container: None,
        },
        "coil_support should resolve component XY origin plane in multi-component stream"
    );
}
