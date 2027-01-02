// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn an_offset_work_plane_names_the_origin_plane_that_its_frame_lies_along() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use cadmpeg_f3d_native::records::feature::path_features::pipe::{RECIPE_GUID, SELECTION_BASE};
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignWorkPlaneInput, DesignWorkPlaneInputSelection,
    };
    use cadmpeg_f3d_native::records::placement_construction::PlacementReference;
    use cadmpeg_ir::design::construction::{InputRole, Relation, ScalarDimension, Subject};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::selection::PrincipalEntity;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    const ALONG: u32 = 408;
    const PATH: u32 = 410;
    const EXTRA: u32 = 422;
    const OUTSIDE: u32 = 777;
    const SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
    const ORIGIN: u64 = 500;
    const Y_AXIS: u64 = ORIGIN + 1;
    const XY_PLANE: u64 = ORIGIN + 3;
    const XZ_PLANE: u64 = ORIGIN + 4;
    const YZ_PLANE: u64 = ORIGIN + 5;
    const DISTANCE: f64 = 5.0;
    const ANGULAR: f64 = 1e-3;

    #[derive(Clone, Copy, PartialEq)]
    enum Stored {
        Offset,
        Reversed,
        Moved,
        TiltedWithin,
        TiltedBeyond,
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Alter {
        None,
        NegatedDistance,
        TwoSelections,
        OutsideRecord,
        RecipeType,
        FirstRecipeVersion,
        NoSelection,
        OffPath,
        FifthMember,
        PlacementThird,
        ValueOtherOwner,
        ExtraUnowned,
        ExtraOffsetElsewhere,
    }
    struct Case {
        identity: u64,
        plane: u64,
        stored: Stored,
        alter: Alter,
        parent: Option<PrincipalEntity>,
    }
    let case = |identity, plane, stored, alter, parent| Case {
        identity,
        plane,
        stored,
        alter,
        parent,
    };
    let cases = [
        case(
            XY_PLANE,
            XY_PLANE,
            Stored::Offset,
            Alter::None,
            Some(PrincipalEntity::XyPlane),
        ),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::None,
            Some(PrincipalEntity::XzPlane),
        ),
        case(
            YZ_PLANE,
            YZ_PLANE,
            Stored::Offset,
            Alter::None,
            Some(PrincipalEntity::YzPlane),
        ),
        case(XZ_PLANE, XZ_PLANE, Stored::Reversed, Alter::None, None),
        case(XZ_PLANE, XZ_PLANE, Stored::Moved, Alter::None, None),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::NegatedDistance,
            None,
        ),
        case(XY_PLANE, XZ_PLANE, Stored::Offset, Alter::None, None),
        case(Y_AXIS, XZ_PLANE, Stored::Offset, Alter::None, None),
        case(999, XZ_PLANE, Stored::Offset, Alter::None, None),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::TwoSelections,
            None,
        ),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::OutsideRecord,
            None,
        ),
        case(XZ_PLANE, XZ_PLANE, Stored::Offset, Alter::RecipeType, None),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::FirstRecipeVersion,
            None,
        ),
        case(XZ_PLANE, XZ_PLANE, Stored::Offset, Alter::NoSelection, None),
        case(XZ_PLANE, XZ_PLANE, Stored::Offset, Alter::OffPath, None),
        case(XZ_PLANE, XZ_PLANE, Stored::Offset, Alter::FifthMember, None),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::TiltedWithin,
            Alter::None,
            Some(PrincipalEntity::XzPlane),
        ),
        case(XZ_PLANE, XZ_PLANE, Stored::TiltedBeyond, Alter::None, None),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::PlacementThird,
            None,
        ),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::ValueOtherOwner,
            None,
        ),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::ExtraUnowned,
            None,
        ),
        case(
            XZ_PLANE,
            XZ_PLANE,
            Stored::Offset,
            Alter::ExtraOffsetElsewhere,
            None,
        ),
    ];
    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let length = ValueKind::Quantity(Quantity::LENGTH);
    for case in cases {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = 2;
        placement.fields.values.count.value = 1;
        placement.fields.values.members = vec![local(if case.alter == Alter::ValueOtherOwner {
            OUTSIDE
        } else {
            ALONG
        })];
        placement.fields.extra_offset = match case.alter {
            Alter::ExtraOffsetElsewhere => Some(local(OUTSIDE)),
            Alter::ExtraUnowned => None,
            _ => Some(local(EXTRA)),
        };
        let (u, v, normal) = match case.plane {
            XY_PLANE => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            XZ_PLANE => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            _ => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        };
        let reach = if case.stored == Stored::Moved {
            DISTANCE + 1.0
        } else {
            DISTANCE
        };
        let origin = normal.map(|component: f64| component * reach / 10.0);
        let tilt = match case.stored {
            Stored::TiltedWithin => ANGULAR / 2.0,
            Stored::TiltedBeyond => ANGULAR * 2.0,
            _ => 0.0,
        };
        let turn =
            |a: [f64; 3], b: [f64; 3]| [0, 1, 2].map(|k| a[k] * tilt.cos() + b[k] * tilt.sin());
        let (v, normal) = (
            turn(v, normal.map(|component: f64| -component)),
            turn(normal, v),
        );
        let (u, v, normal) = if case.stored == Stored::Reversed {
            (v, u, normal.map(|component: f64| -component))
        } else {
            (u, v, normal)
        };
        placement
            .fields
            .matrix
            .as_mut()
            .expect("the fixture placement stores a matrix")
            .value = [
            [u[0], v[0], normal[0], origin[0]],
            [u[1], v[1], normal[1], origin[1]],
            [u[2], v[2], normal[2], origin[2]],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap();
        let mut members = vec![
            u64::from(ALONG),
            u64::from(PATH),
            placement.record_index,
            u64::from(EXTRA),
        ];
        if case.alter == Alter::PlacementThird {
            members.swap(2, 3);
        }
        if case.alter == Alter::FifthMember {
            members.push(u64::from(OUTSIDE));
        }
        let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        let selection = |record_index| {
            DesignWorkPlaneInput::Entity(DesignWorkPlaneInputSelection {
                record_index,
                primary_identity: case.identity,
                primary_identity_offset: 0,
            })
        };
        let selections = match case.alter {
            Alter::TwoSelections => Some(vec![selection(PATH), selection(EXTRA)]),
            Alter::OutsideRecord => Some(vec![selection(OUTSIDE)]),
            Alter::OffPath => Some(vec![selection(EXTRA)]),
            Alter::NoSelection => None,
            _ => Some(vec![selection(PATH)]),
        };
        scopes[0].work_plane_frame_mut().unwrap().input_selections = selections;
        let list = (
            cadmpeg_f3d_native::ids::native_stream(&scopes[0].id)
                .unwrap()
                .to_owned(),
            scopes[0].record_index,
        );
        let mut document = Document::new(scopes);
        document.ir.tolerances =
            cadmpeg_ir::units::Tolerances::new(document.ir.tolerances.linear.get(), ANGULAR)
                .unwrap();
        document
            .records
            .design_placement_constructions
            .push(placement);
        let design_type = |offset: u64,
                           guid: &str,
                           base: Option<&str>,
                           module: &str,
                           version: u32,
                           entities: Vec<u64>| {
            SegmentType::try_new(
                format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
                SegmentTypeData {
                    byte_offset: offset,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: base.map_or(BaseTypeGuid::Absent, |base| BaseTypeGuid::Guid {
                        value: base.to_owned().try_into().unwrap(),
                        offset: 0,
                    }),
                    version,
                    version_offset: 0,
                    module: module.into(),
                    entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        entities,
                    ),
                },
            )
            .unwrap()
        };
        let (selection_guid, selection_version) = match case.alter {
            Alter::RecipeType => (RECIPE_GUID, 3),
            Alter::FirstRecipeVersion => (RECIPE_GUID, 1),
            _ => (SELECTION_GUID, 1),
        };
        document.records.design_types = vec![
            design_type(
                0,
                selection_guid,
                Some(SELECTION_BASE),
                "Fusion",
                selection_version,
                vec![u64::from(PATH), u64::from(EXTRA), u64::from(OUTSIDE)],
            ),
            design_type(
                100,
                "19031004-3AB6-4D13-ABBF-C51EE214688D",
                None,
                "Geometry",
                1,
                vec![ORIGIN, ORIGIN + 1, ORIGIN + 2],
            ),
            design_type(
                200,
                "8D424E29-DE23-4B1F-A3AD-84C52A497D1A",
                None,
                "Geometry",
                1,
                vec![ORIGIN + 3, ORIGIN + 4, ORIGIN + 5],
            ),
            design_type(
                300,
                "7D5CB2CD-0000-4000-8000-000000000001",
                Some("21F379C8-CAFD-4985-B461-767673A4C502"),
                "Component",
                1,
                vec![1],
            ),
        ];
        let along = if case.alter == Alter::NegatedDistance {
            -DISTANCE
        } else {
            DISTANCE
        };
        let mut owned = vec![(ALONG, "AlongDistance", along), (EXTRA, "ExtraOffset", 0.0)];
        if case.alter == Alter::ExtraOffsetElsewhere {
            owned.push((OUTSIDE, "ExtraOffset", 0.0));
        }
        for (ordinal, (owner, role, value)) in owned.into_iter().enumerate() {
            document = document.parameter(
                role,
                length.clone(),
                ParameterValue::Number(FiniteReal::new(value).unwrap()),
            );
            let owner = match (owner, case.alter) {
                (ALONG, Alter::ValueOtherOwner) | (EXTRA, Alter::ExtraUnowned) => OUTSIDE,
                _ => owner,
            };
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
        let distance = document.parameters[0].id.clone();
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("a work plane")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("a plane")
        };
        let [input] = plane.inputs.as_slice() else {
            panic!("one input")
        };
        assert_eq!(
            input.role,
            Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            })
        );
        assert!(matches!(
            &input.value,
            Some(ScalarDimension::Length(Dimension::Parameter(parameter))) if *parameter == distance
        ));
        let noted = |code: F3dLossCode| stated.losses.iter().any(|loss| loss.code == code.kind());
        let (unread, inferred) = (
            noted(F3dLossCode::WorkPlaneOffsetParentUnread),
            noted(F3dLossCode::WorkPlaneOffsetParentInferred),
        );
        let names_record = matches!(
            &input.reference,
            Some(InputReference::Picks(selection)) if matches!(
                &selection.picks,
                Picks::Named(members) if members.as_slice().iter().any(|pick| pick.native.is_some())
            )
        );
        let targets = match &input.reference {
            Some(InputReference::Picks(selection)) => match &selection.picks {
                Picks::Named(members) => members
                    .as_slice()
                    .iter()
                    .map(|pick| pick.target.clone())
                    .collect::<Vec<_>>(),
                Picks::Unread => Vec::new(),
                Picks::Rule { .. } => panic!("named or unread picks"),
            },
            _ => panic!("a picked parent"),
        };
        match case.parent {
            Some(entity) => {
                assert_eq!(
                    targets,
                    vec![PickTarget::Principal {
                        entity,
                        container: None,
                    }]
                );
                assert!(!unread && !inferred);
            }
            None => {
                assert_eq!(targets, vec![PickTarget::Native { within: None }]);
                assert!(inferred && !unread);
                assert_eq!(
                    names_record,
                    matches!(case.alter, Alter::RecipeType | Alter::FirstRecipeVersion)
                );
                assert!(stated.losses.iter().any(|loss| {
                    loss.code == F3dLossCode::WorkPlaneOffsetParentInferred.kind()
                        && loss.message.contains(
                            "the plane states its offset from its parent plane and leaves that parent unread; the parent is taken as",
                        )
                }));
            }
        }
    }
}

#[test]
fn a_three_member_offset_work_plane_proves_its_origin_or_parent_work_plane() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use cadmpeg_f3d_native::records::feature::path_features::pipe::SELECTION_BASE;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignWorkPlaneInput, DesignWorkPlaneInputSelection,
    };
    use cadmpeg_f3d_native::records::placement_construction::PlacementReference;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::selection::PrincipalEntity;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::scalar::FiniteReal;

    const ALONG: u32 = 408;
    const PATH: u32 = 410;
    const OUTSIDE: u32 = 777;
    const PARENT_IDENTITY: u64 = 300;
    const PARENT_SCOPE: u32 = 301;
    const SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
    const ORIGIN: u64 = 500;
    const XZ_PLANE: u64 = ORIGIN + 4;
    const DISTANCE: f64 = 5.0;
    const PARENT_OFFSET: f64 = 2.0;

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        OriginClean,
        OriginWithExtraParam,
        OriginWithExtraRef,
        WorkPlaneClean,
        WorkPlaneLeadFirst,
        WorkPlaneMoved,
        WorkPlaneReversed,
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Expected {
        Origin,
        Datum,
        Unread,
        Inferred,
    }

    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let design_type = |offset: u64,
                       guid: &str,
                       base: Option<&str>,
                       module: &str,
                       version: u32,
                       entities: Vec<u64>| {
        SegmentType::try_new(
            format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
            SegmentTypeData {
                byte_offset: offset,
                type_guid: guid.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: base.map_or(BaseTypeGuid::Absent, |base| BaseTypeGuid::Guid {
                    value: base.to_owned().try_into().unwrap(),
                    offset: 0,
                }),
                version,
                version_offset: 0,
                module: module.into(),
                entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(entities),
            },
        )
        .unwrap()
    };
    let length = ValueKind::Quantity(Quantity::LENGTH);

    for (mode, expected) in [
        (Mode::OriginClean, Expected::Origin),
        (Mode::OriginWithExtraParam, Expected::Inferred),
        (Mode::OriginWithExtraRef, Expected::Unread),
        (Mode::WorkPlaneClean, Expected::Datum),
        (Mode::WorkPlaneLeadFirst, Expected::Datum),
        (Mode::WorkPlaneMoved, Expected::Inferred),
        (Mode::WorkPlaneReversed, Expected::Inferred),
    ] {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = 2;
        placement.fields.values.count.value = 1;
        placement.fields.values.members = vec![local(ALONG)];
        placement.fields.extra_offset = (mode == Mode::OriginWithExtraRef).then(|| local(OUTSIDE));
        let (u, v, normal) = if mode == Mode::WorkPlaneReversed {
            ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0])
        } else {
            ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        };
        let is_wp = matches!(
            mode,
            Mode::WorkPlaneClean
                | Mode::WorkPlaneLeadFirst
                | Mode::WorkPlaneMoved
                | Mode::WorkPlaneReversed
        );
        let y_cm = if is_wp {
            PARENT_OFFSET
                + DISTANCE / 10.0
                + if mode == Mode::WorkPlaneMoved {
                    0.1
                } else {
                    0.0
                }
        } else {
            DISTANCE / 10.0
        };
        placement
            .fields
            .matrix
            .as_mut()
            .expect("the fixture placement stores a matrix")
            .value = [
            [u[0], v[0], normal[0], 0.0],
            [u[1], v[1], normal[1], y_cm],
            [u[2], v[2], normal[2], 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap();
        let members = if mode == Mode::WorkPlaneLeadFirst {
            vec![u64::from(ALONG), placement.record_index, u64::from(PATH)]
        } else {
            vec![u64::from(ALONG), u64::from(PATH), placement.record_index]
        };
        let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
        assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
        let identity = if is_wp { PARENT_IDENTITY } else { XZ_PLANE };
        scopes[0].work_plane_frame_mut().unwrap().input_selections =
            Some(vec![DesignWorkPlaneInput::Entity(
                DesignWorkPlaneInputSelection {
                    record_index: PATH,
                    primary_identity: identity,
                    primary_identity_offset: 0,
                },
            )]);
        let parent_feature_id = if is_wp {
            let mut parent_placement = crate::test_support::work_plane::placements().remove(0);
            parent_placement.record_index = u64::from(OUTSIDE);
            parent_placement
                .fields
                .matrix
                .as_mut()
                .expect("the fixture placement stores a matrix")
                .value = [
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, PARENT_OFFSET],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap();
            let mut parent =
                crate::test_support::work_plane::scope_referencing(&[u64::from(OUTSIDE)]);
            parent
                .try_edit(|draft| {
                    draft.id =
                        format!("f3d:Design/BulkStream.dat:design-parameter-scope#{PARENT_SCOPE}");
                    draft.record_index = PARENT_SCOPE;
                })
                .unwrap();
            assert!(bind(
                std::slice::from_mut(&mut parent),
                std::slice::from_ref(&parent_placement)
            )
            .is_empty());
            let id = crate::record_ids::neutral_feature_id(&parent);
            scopes.push(parent);
            Some(id)
        } else {
            None
        };
        let list = (
            cadmpeg_f3d_native::ids::native_stream(&scopes[0].id)
                .unwrap()
                .to_owned(),
            scopes[0].record_index,
        );
        let mut document = Document::new(scopes);
        document
            .records
            .design_placement_constructions
            .push(placement);
        document.records.design_types = vec![
            design_type(
                0,
                SELECTION_GUID,
                Some(SELECTION_BASE),
                "Fusion",
                1,
                vec![u64::from(PATH), u64::from(OUTSIDE)],
            ),
            design_type(
                100,
                "19031004-3AB6-4D13-ABBF-C51EE214688D",
                None,
                "Geometry",
                1,
                vec![ORIGIN, ORIGIN + 1, ORIGIN + 2],
            ),
            design_type(
                200,
                "8D424E29-DE23-4B1F-A3AD-84C52A497D1A",
                None,
                "Geometry",
                1,
                vec![ORIGIN + 3, ORIGIN + 4, ORIGIN + 5],
            ),
            design_type(
                300,
                "7D5CB2CD-0000-4000-8000-000000000001",
                Some("21F379C8-CAFD-4985-B461-767673A4C502"),
                "Component",
                1,
                vec![1],
            ),
        ];
        let mut owned = vec![(ALONG, "AlongDistance", DISTANCE)];
        if mode == Mode::OriginWithExtraParam {
            owned.push((OUTSIDE, "ExtraOffset", 0.0));
        }
        for (ordinal, (owner, role, value)) in owned.into_iter().enumerate() {
            document = document.parameter(
                role,
                length.clone(),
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
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("a work plane")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("a plane")
        };
        let [input] = plane.inputs.as_slice() else {
            panic!("one input")
        };
        let targets = match &input.reference {
            Some(InputReference::Picks(selection)) => match &selection.picks {
                Picks::Named(members) => members
                    .as_slice()
                    .iter()
                    .map(|pick| pick.target.clone())
                    .collect::<Vec<_>>(),
                Picks::Unread => Vec::new(),
                Picks::Rule { .. } => panic!("named or unread picks"),
            },
            _ => panic!("a picked parent"),
        };
        let inferred = stated
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::WorkPlaneOffsetParentInferred.kind());
        match expected {
            Expected::Origin => {
                assert_eq!(
                    targets,
                    vec![PickTarget::Principal {
                        entity: PrincipalEntity::XzPlane,
                        container: None,
                    }]
                );
                assert!(!inferred);
            }
            Expected::Datum => {
                assert_eq!(
                    targets,
                    vec![PickTarget::Datum {
                        feature: parent_feature_id.unwrap(),
                        part: None,
                    }]
                );
                assert!(!inferred);
            }
            Expected::Unread => {
                assert!(targets.is_empty());
                assert!(!inferred);
                assert!(stated
                    .losses
                    .iter()
                    .any(|loss| loss.code == F3dLossCode::WorkPlaneConstructionUnread.kind()));
            }
            Expected::Inferred => {
                assert_eq!(targets, vec![PickTarget::Native { within: None }]);
                assert!(inferred);
            }
        }
    }
}

#[test]
fn an_offset_work_plane_resolves_a_matching_sketch_profile_parent_and_rejects_mismatches() {
    use crate::design::decode::placement_construction::work_planes::bind;
    use crate::design_v11::parameters::OwnerPlace;
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignWorkPlaneInput, DesignWorkPlaneSketchProfileInput,
    };
    use cadmpeg_f3d_native::records::placement_construction::PlacementReference;
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane, SketchSolve};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::selection::PrincipalEntity;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    const ALONG: u32 = 408;
    const PROFILE: u32 = 410;
    const SKETCH_SCOPE: u32 = 200;
    const SKETCH_ENTITY: u64 = 196;
    const DISTANCE: f64 = 5.0;

    let local = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        PlacementReference::new(0, bytes).unwrap()
    };
    let length = ValueKind::Quantity(Quantity::LENGTH);

    for (label, normal, origin_z, wrong_type, expect_resolved) in [
        ("match", [0.0, 0.0, 1.0], 1.0, false, true),
        ("wrong distance", [0.0, 0.0, 1.0], 2.0, false, false),
        ("perpendicular normal", [1.0, 0.0, 0.0], 1.0, false, false),
        ("wrong type", [0.0, 0.0, 1.0], 1.0, true, false),
    ] {
        let mut placement = crate::test_support::work_plane::placements().remove(0);
        placement.fields.ref_type.value = 2;
        placement.fields.values.count.value = 1;
        placement.fields.values.members = vec![local(ALONG)];
        placement.fields.extra_offset = None;
        let (u, v, n) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        placement.fields.matrix.as_mut().unwrap().value = [
            [u[0], v[0], n[0], 0.0],
            [u[1], v[1], n[1], 0.0],
            [u[2], v[2], n[2], origin_z + DISTANCE / 10.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap();
        let members = vec![u64::from(ALONG), u64::from(PROFILE), placement.record_index];
        let mut wp_scope = crate::test_support::work_plane::scope_referencing(&members);
        assert!(bind(
            std::slice::from_mut(&mut wp_scope),
            std::slice::from_ref(&placement)
        )
        .is_empty());
        wp_scope.work_plane_frame_mut().unwrap().input_selections =
            Some(vec![DesignWorkPlaneInput::SketchProfile(
                DesignWorkPlaneSketchProfileInput {
                    record_index: PROFILE,
                    sketch_record_index: SKETCH_SCOPE,
                    sketch_record_offset: 32,
                },
            )]);
        let sketch_scope = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#200",
            DesignFeatureKind::Sketch,
            SKETCH_SCOPE,
        )
        .unwrap();
        let sketch_feature_id = crate::record_ids::neutral_feature_id(&sketch_scope);
        let list = (
            cadmpeg_f3d_native::ids::native_stream(&wp_scope.id)
                .unwrap()
                .to_owned(),
            wp_scope.record_index,
        );
        let mut document = Document::new([wp_scope, sketch_scope]);
        document
            .records
            .design_placement_constructions
            .push(placement);
        let guid = if wrong_type {
            "5A1BF548-241F-46FD-9FB5-E4B05126EB9D"
        } else {
            crate::design::decode::operands::work_constructions::SKETCH_PROFILE_TYPE_GUID
        };
        document.records.design_types.push(
            SegmentType::try_new(
                "f3d:Design/MetaStream.dat:design-type#0".to_string(),
                SegmentTypeData {
                    byte_offset: 0,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: BaseTypeGuid::Absent,
                    version: 0,
                    version_offset: 0,
                    module: "Fusion".into(),
                    entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                        u64::from(PROFILE),
                    ]),
                },
            )
            .unwrap(),
        );
        let sp = DesignSketchPlacement {
            id: "f3d:Design/BulkStream.dat:design-sketch-placement#196".to_owned(),
            scope_record_index: Some(SKETCH_SCOPE),
            entity_id: format!("Sketch_{SKETCH_ENTITY}").try_into().unwrap(),
            display_name: None,
            visibility: None,
            class_tag: "400".to_owned().try_into().unwrap(),
            record_index: u32::try_from(SKETCH_ENTITY).unwrap(),
            paired_class_tag: "400".to_owned().try_into().unwrap(),
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        };
        let sketch_id = crate::record_ids::neutral_sketch_id(&sp);
        document.records.design_sketch_placements.push(sp);
        let sk_frame = FrameValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 10.0)).unwrap(),
            x_axis: UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            y_axis: UnitVector3::normalized(Vector3::new(-1.0, 0.0, 0.0)).unwrap(),
            z_axis: UnitVector3::normalized(Vector3::new(normal[0], normal[1], normal[2])).unwrap(),
        };
        document.sketches.records.push(Sketch::new(
            sketch_id.clone(),
            sketch_feature_id,
            SketchPlane::Placed(Box::new(cadmpeg_ir::design::construction::Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(sk_frame),
                resolved_in: std::collections::BTreeMap::default(),
            })),
            SketchSolve::new(cadmpeg_ir::design::evaluation::EvaluationStatus::Current),
        ));
        document = document.parameter(
            "AlongDistance",
            length.clone(),
            ParameterValue::Number(FiniteReal::new(DISTANCE).unwrap()),
        );
        let native = format!("f3d:Design/BulkStream.dat:design-parameter#{ALONG}");
        document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list,
                ordinal: 0,
                owner_index: ALONG,
                evaluated: FiniteReal::new(DISTANCE).unwrap(),
            },
        );
        let stated = document.stated();
        let FeatureOperation::Datum(datum) = stated.operation else {
            panic!("{label}: expected datum")
        };
        let DatumElement::Plane(plane) = datum.element else {
            panic!("{label}: expected plane")
        };
        let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
            panic!("{label}: expected picks")
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("{label}: expected named picks")
        };
        let inferred = stated
            .losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::WorkPlaneOffsetParentInferred.kind());
        if expect_resolved {
            assert_eq!(
                members.as_slice()[0].target,
                PickTarget::SketchFrame {
                    sketch: sketch_id,
                    entity: PrincipalEntity::XyPlane,
                },
                "{label}"
            );
            assert!(!inferred, "{label}: {:?}", stated.losses);
        } else {
            assert_eq!(
                members.as_slice()[0].target,
                PickTarget::Native { within: None },
                "{label}"
            );
            assert!(inferred, "{label}: {:?}", stated.losses);
        }
    }
}
