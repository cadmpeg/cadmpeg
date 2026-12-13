// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn a_path_work_plane_states_its_path_at_the_path_distance_and_normal_to_the_path() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::feature::path_features::pipe::{RECIPE_GUID, SELECTION_BASE};
    use crate::records::placement_construction::PlacementReference;
    use cadmpeg_ir::design::construction::InputRole;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    /// The one stored fact a case changes from the rule's form.
    #[derive(Clone, Copy, PartialEq)]
    enum Alter {
        Nothing,
        ExtraNamed,
        NoValue,
        ValueTarget,
        LengthDistance,
        OtherRole,
        NoExtraInTable,
        PlacementFirst,
        TwoInputs,
        ExtraOtherOwner,
        ExtraNonzero,
        PlaneReferences,
        EdgeReferences,
        NoEdgeReferences,
        OriginReference,
        ExtraNotOwner,
        Unevaluated,
        OutOfRange,
        FrameReference,
        Flip,
        EntitySelection,
        RecipeVersion,
        RecipeTwice,
    }

    const PATH: u32 = 476;
    const SECOND: u32 = 478;
    const OWNER: u32 = 471;
    const EXTRA: u32 = 485;
    const OTHER_EXTRA: u32 = 490;
    const SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
    const TABLE: &str = "its reference table is not the PathDistance owner, the placement, one input, and the ExtraOffset owner";
    const DISTANCE: &str =
        "its placement value names no dimensionless PathDistance parameter of the plane with an evaluated value from 0 to 1";
    const REFERENCES: &str = "its placement names references that the rule does not read";
    const NOT_RECIPE: &str = "its input is not a recipe selection with one registered type";

    let cases = [
        (Alter::Nothing, None),
        (Alter::ExtraNamed, None),
        (
            Alter::NoValue,
            Some("its placement names no single PathDistance owner"),
        ),
        (Alter::ValueTarget, Some(TABLE)),
        (Alter::LengthDistance, Some(DISTANCE)),
        (Alter::OtherRole, Some(DISTANCE)),
        (Alter::NoExtraInTable, Some(TABLE)),
        (Alter::PlacementFirst, Some(TABLE)),
        (Alter::TwoInputs, Some(TABLE)),
        (
            Alter::ExtraOtherOwner,
            Some("its extraOffset names no ExtraOffset owner of its reference table"),
        ),
        (
            Alter::ExtraNonzero,
            Some("an ExtraOffset parameter of the plane is not an evaluated zero"),
        ),
        (Alter::PlaneReferences, Some(REFERENCES)),
        (Alter::EdgeReferences, Some(REFERENCES)),
        (Alter::NoEdgeReferences, Some(REFERENCES)),
        (Alter::OriginReference, Some(REFERENCES)),
        (Alter::ExtraNotOwner, Some(TABLE)),
        (Alter::Unevaluated, Some(DISTANCE)),
        (Alter::OutOfRange, Some(DISTANCE)),
        (
            Alter::FrameReference,
            Some("its frame names a reference record"),
        ),
        (
            Alter::Flip,
            Some("its placement has no checked solved frame"),
        ),
        (Alter::EntitySelection, Some(NOT_RECIPE)),
        (Alter::RecipeVersion, Some(NOT_RECIPE)),
        (Alter::RecipeTwice, Some(NOT_RECIPE)),
    ];
    let length = ValueKind::Quantity(Quantity::LENGTH);
    let real = ValueKind::Quantity(Quantity::REAL);
    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    for (alter, reason) in cases {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = 13;
        let values = match alter {
            Alter::NoValue => Vec::new(),
            Alter::ValueTarget => vec![local(999)],
            _ => vec![local(OWNER)],
        };
        placement.fields.values.count.value = u32::try_from(values.len()).unwrap();
        placement.fields.values.members = values;
        placement.fields.extra_offset = match alter {
            Alter::ExtraNamed => Some(local(EXTRA)),
            Alter::ExtraOtherOwner => Some(local(OTHER_EXTRA)),
            _ => None,
        };
        placement.fields.plane_references.count.value = u32::from(alter == Alter::PlaneReferences);
        placement
            .fields
            .edge_references
            .as_mut()
            .expect("the fixture placement stores edge references")
            .count
            .value = u32::from(alter == Alter::EdgeReferences);
        if alter == Alter::NoEdgeReferences {
            placement.fields.edge_references = None;
        }
        if alter == Alter::OriginReference {
            placement.fields.origin = local(5);
        }
        let mut members = vec![u64::from(OWNER), placement.record_index, u64::from(PATH)];
        if alter == Alter::PlacementFirst {
            members.swap(0, 1);
        }
        if alter == Alter::TwoInputs {
            members.push(u64::from(SECOND));
        }
        match alter {
            Alter::NoExtraInTable => {}
            Alter::ExtraNotOwner => members.push(499),
            _ => members.push(u64::from(EXTRA)),
        }
        let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        if alter == Alter::FrameReference {
            scopes[0].work_plane_frame_mut().unwrap().reference =
                Some(crate::records::feature::scope::DesignWorkPlaneReference {
                    work_plane_reference: 99,
                    work_plane_reference_offset: 0,
                });
        }
        if alter == Alter::Flip {
            placement.fields.z_flip.value = 1;
        }
        let list = (
            crate::ids::native_stream(&scopes[0].id).unwrap().to_owned(),
            scopes[0].record_index,
        );
        let mut document = Document::new(scopes);
        document
            .records
            .design_placement_constructions
            .push(placement);
        let design_type = |offset: u64, guid: &str, version: u32| {
            SegmentType::try_new(
                format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
                SegmentTypeData {
                    byte_offset: offset,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: BaseTypeGuid::Guid {
                        value: SELECTION_BASE.to_owned().try_into().unwrap(),
                        offset: 0,
                    },
                    version,
                    version_offset: 0,
                    module: "Fusion".into(),
                    entities: crate::records::identity::ReferenceRun::unlocated(vec![u64::from(
                        PATH,
                    )]),
                },
            )
            .unwrap()
        };
        document.records.design_types = vec![match alter {
            Alter::EntitySelection => design_type(0, SELECTION_GUID, 1),
            Alter::RecipeVersion => design_type(0, RECIPE_GUID, 1),
            _ => design_type(0, RECIPE_GUID, 3),
        }];
        if alter == Alter::RecipeTwice {
            document
                .records
                .design_types
                .push(design_type(450, RECIPE_GUID, 2));
        }
        let distance = match alter {
            Alter::LengthDistance => ("PathDistance", length.clone()),
            Alter::OtherRole => ("AlongDistance", real.clone()),
            _ => ("PathDistance", real.clone()),
        };
        let extra = if alter == Alter::ExtraNonzero {
            1.0
        } else {
            0.0
        };
        let fraction = if alter == Alter::OutOfRange {
            1.7
        } else {
            0.25
        };
        let mut owners = vec![
            (EXTRA, "ExtraOffset", extra, length.clone()),
            (OWNER, distance.0, fraction, distance.1),
        ];
        if alter == Alter::ExtraOtherOwner {
            owners.push((OTHER_EXTRA, "ExtraOffset", 0.0, length.clone()));
        }
        for (ordinal, (owner, role, value, kind)) in owners.into_iter().enumerate() {
            document = document.parameter(
                role,
                kind,
                ParameterValue::Number(FiniteReal::new(value).unwrap()),
            );
            let native = format!("f3d:Design/BulkStream.dat:design-parameter#{owner}");
            document.parameters[ordinal].native_ref =
                cadmpeg_ir::native::native_record_id(native.clone());
            document.places.insert(
                native,
                OwnerPlace {
                    list: list.clone(),
                    ordinal: u32::try_from(ordinal).unwrap(),
                    owner_index: owner,
                    evaluated: FiniteReal::new(value).unwrap(),
                },
            );
        }
        if alter == Alter::Unevaluated {
            document.parameters[1].value = None;
        }
        let distance_id = document.parameters[1].id.clone();
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("a work plane")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("a plane")
        };
        let note = |code: F3dLossCode| {
            stated
                .losses
                .iter()
                .find(|loss| loss.code == code.kind())
                .map(|loss| loss.message.clone())
        };
        let unchecked = note(F3dLossCode::WorkPlaneInputRolesUnchecked);
        let unread = note(F3dLossCode::WorkPlaneConstructionUnread);
        match reason {
            None => {
                assert!(plane.resolved.is_some());
                let stated_inputs = plane
                    .inputs
                    .iter()
                    .map(|input| {
                        let records = match &input.reference {
                            Some(InputReference::Picks(selection)) => match &selection.picks {
                                Picks::Named(members) => members
                                    .as_slice()
                                    .iter()
                                    .filter_map(|pick| match &pick.native.as_ref()?.value {
                                        NativeNameValue::Integers(values) => {
                                            values.first().copied()
                                        }
                                        _ => None,
                                    })
                                    .collect::<Vec<_>>(),
                                _ => Vec::new(),
                            },
                            _ => Vec::new(),
                        };
                        (input.role.clone(), records, input.value.clone())
                    })
                    .collect::<Vec<_>>();
                let role = |relation: Relation| {
                    Some(InputRole {
                        subject: Subject::Whole,
                        relation,
                    })
                };
                assert_eq!(
                    stated_inputs,
                    vec![
                        (
                            role(Relation::AtParameter),
                            vec![i64::from(PATH)],
                            Some(ScalarDimension::Ratio(Dimension::Parameter(distance_id))),
                        ),
                        (role(Relation::Perpendicular), vec![i64::from(PATH)], None),
                    ]
                );
                assert!(
                    unchecked
                        .as_ref()
                        .is_some_and(|text| text.contains("refType 13"))
                        && unread.is_none(),
                    "{unchecked:?} {unread:?}"
                );
            }
            Some(reason) => {
                let [input] = plane.inputs.as_slice() else {
                    panic!("one unread input")
                };
                assert!(input.role.is_none() && unchecked.is_none());
                let unread = unread.expect("the unread construction is named");
                assert!(unread.contains(reason), "{unread}");
            }
        }
    }
}
