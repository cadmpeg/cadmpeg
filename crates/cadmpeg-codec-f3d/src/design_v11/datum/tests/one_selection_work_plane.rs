// SPDX-License-Identifier: Apache-2.0
//! Work planes of one selection and one `RotateAngle` value.

use super::super::super::body::tests::Document;
use super::super::*;
use crate::design_v11::parameters::OwnerPlace;
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::feature::path_features::pipe::{PERSISTENT_GUID, RECIPE_GUID, SELECTION_BASE};
use crate::records::feature::scope::DesignWorkPlaneReference;
use crate::records::placement_construction::PlacementReference;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::scalar::FiniteReal;

const OWNER: u32 = 408;
const SELECTION: u32 = 410;
const EXTRA: u32 = 427;

/// The type of the one selection.
#[derive(Clone, Copy)]
enum Selection {
    Entity,
    Recipe,
    Other,
}

/// The order of the reference table after its `RotateAngle` owner.
#[derive(Clone, Copy)]
enum Table {
    PlacementFirst,
    SelectionFirst,
    /// The selection, the placement, and the `ExtraOffset` owner.
    Extra,
    /// Two selections before the placement.
    PlacementLast,
}

/// The one stored fact a case changes from the rule's form.
#[derive(Clone, Copy, PartialEq)]
enum Alter {
    Nothing,
    Flip,
    PlaneReferences,
    EdgeReferences,
    FrameReference,
    NoValue,
    OtherValueTarget,
    OtherExtraTarget,
    NamedExtra,
    NonzeroExtra,
    NoAngle,
}

fn local(record: u32) -> PlacementReference {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&u64::from(record).to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    PlacementReference::new(0, bytes).unwrap()
}

/// The plane inputs and losses of a work plane with `ref_type`.
fn stated(
    ref_type: u32,
    selection: Selection,
    table: Table,
    alter: Alter,
) -> (Vec<ConstructionInput>, Vec<LossNote>) {
    use crate::design::decode::placement_construction::work_planes::bind;

    let mut placement = crate::test_support::work_plane::placements().remove(0);
    placement.fields.ref_type.value = ref_type;
    placement.fields.values.count.value = u32::from(alter != Alter::NoValue);
    placement.fields.values.members = match alter {
        Alter::NoValue => Vec::new(),
        Alter::OtherValueTarget => vec![local(999)],
        _ => vec![local(OWNER)],
    };
    placement.fields.extra_offset = match alter {
        Alter::NamedExtra => Some(local(EXTRA)),
        Alter::OtherExtraTarget => Some(local(999)),
        _ => None,
    };
    if alter == Alter::PlaneReferences {
        placement.fields.plane_references.count.value = 1;
    }
    if let Some(edges) = placement.fields.edge_references.as_mut() {
        edges.count.value = u32::from(alter == Alter::EdgeReferences);
    }
    let own = placement.record_index;
    let (owner, chosen, extra) = (u64::from(OWNER), u64::from(SELECTION), u64::from(EXTRA));
    let members = match table {
        Table::PlacementFirst => vec![owner, own, chosen],
        Table::SelectionFirst => vec![owner, chosen, own],
        Table::Extra => vec![owner, chosen, own, extra],
        Table::PlacementLast => vec![owner, chosen, chosen + 1, own],
    };
    let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
    assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
    if alter == Alter::FrameReference {
        scopes[0].work_plane_frame_mut().unwrap().reference = Some(DesignWorkPlaneReference {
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
    let (guid, version) = match selection {
        Selection::Entity => (PERSISTENT_GUID, 1),
        Selection::Recipe => (RECIPE_GUID, 3),
        Selection::Other => ("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 1),
    };
    document.records.design_types = vec![SegmentType::try_new(
        "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
        SegmentTypeData {
            byte_offset: 0,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Guid {
                value: SELECTION_BASE.to_owned().try_into().unwrap(),
                offset: 0,
            },
            version,
            version_offset: 0,
            module: "Fusion".into(),
            entities: crate::records::identity::ReferenceRun::unlocated(vec![chosen]),
        },
    )
    .unwrap()];
    let angle_role = if alter == Alter::NoAngle {
        "Other"
    } else {
        "RotateAngle"
    };
    let extra_value = if alter == Alter::NonzeroExtra {
        1.0
    } else {
        0.0
    };
    let owners = [
        (OWNER, angle_role, 0.5, Quantity::ANGLE),
        (EXTRA, "ExtraOffset", extra_value, Quantity::LENGTH),
    ];
    for (ordinal, (record, role, value, quantity)) in owners.into_iter().enumerate() {
        let number = FiniteReal::new(value).unwrap();
        document = document.parameter(
            role,
            ValueKind::Quantity(quantity),
            ParameterValue::Number(number),
        );
        let native = format!("f3d:Design/BulkStream.dat:design-parameter#{record}");
        document.parameters[ordinal].native_ref =
            cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: list.clone(),
                ordinal: u32::try_from(ordinal).unwrap(),
                owner_index: record,
                evaluated: number,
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
    (plane.inputs, stated.losses)
}

/// The record that the first pick of `input` names.
fn named_record(input: &ConstructionInput) -> Option<i64> {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(members) = &selection.picks else {
        return None;
    };
    members
        .as_slice()
        .iter()
        .find_map(|pick| match &pick.native.as_ref()?.value {
            NativeNameValue::Integers(values) => values.first().copied(),
            _ => None,
        })
}

#[test]
fn a_one_selection_work_plane_states_its_selection_and_its_angle() {
    use Selection::{Entity, Recipe};
    use Table::{Extra, PlacementFirst, SelectionFirst};

    for (ref_type, selection, table, alter, relation) in [
        (
            3,
            Recipe,
            SelectionFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (
            3,
            Recipe,
            PlacementFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (
            3,
            Entity,
            PlacementFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (
            4,
            Entity,
            SelectionFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (
            4,
            Entity,
            PlacementFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (4, Entity, Extra, Alter::Nothing, Relation::Coincident),
        (4, Entity, Extra, Alter::NamedExtra, Relation::Coincident),
        (
            10,
            Recipe,
            SelectionFirst,
            Alter::Nothing,
            Relation::Tangent,
        ),
        (
            10,
            Recipe,
            PlacementFirst,
            Alter::Nothing,
            Relation::Tangent,
        ),
    ] {
        let (inputs, losses) = stated(ref_type, selection, table, alter);
        let [chosen, angle] = inputs.as_slice() else {
            panic!("one selection and one angle: {losses:?}")
        };
        assert_eq!(chosen.role.as_ref().unwrap().relation, relation);
        assert_eq!(chosen.role.as_ref().unwrap().subject, Subject::Whole);
        assert_eq!(named_record(chosen), Some(i64::from(SELECTION)));
        assert!(chosen.value.is_none());
        assert_eq!(angle.role.as_ref().unwrap().relation, Relation::Angle);
        assert!(matches!(
            &angle.value,
            Some(ScalarDimension::Angle(Dimension::Parameter(_)))
        ));
        assert!(matches!(
            &angle.reference,
            Some(InputReference::Picks(picks)) if matches!(picks.picks, Picks::Unread)
        ));
        let unchecked = F3dLossCode::WorkPlaneInputRolesUnchecked.kind();
        assert!(losses
            .iter()
            .any(|loss| loss.code == unchecked
                && loss.message.contains(&format!("refType {ref_type}"))));
        let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
        assert!(losses.iter().all(|loss| loss.code != unread));
    }
}

#[test]
fn a_one_selection_work_plane_of_another_form_stays_unread() {
    use Selection::{Entity, Other, Recipe};
    use Table::{Extra, PlacementLast, SelectionFirst};

    const TABLE: &str =
        "its reference table is not the RotateAngle owner, the placement, and one selection";
    const REFERENCES: &str = "its placement names references that the rule does not read";
    const OWNERS: &str = "its table does not name its angle owner and offset owner";
    let plain = |alter| (4, Entity, SelectionFirst, alter);
    for ((ref_type, selection, table, alter), reason) in [
        (
            (3, Other, SelectionFirst, Alter::Nothing),
            "its compact angle input is not one entity or recipe selection",
        ),
        (
            (4, Recipe, SelectionFirst, Alter::Nothing),
            "its line input is not one persistent entity selection",
        ),
        (
            (10, Entity, SelectionFirst, Alter::Nothing),
            "its face input is not one recipe selection",
        ),
        ((4, Entity, PlacementLast, Alter::Nothing), TABLE),
        ((10, Recipe, Extra, Alter::Nothing), TABLE),
        (
            plain(Alter::Flip),
            "its placement has no checked solved frame",
        ),
        (plain(Alter::PlaneReferences), REFERENCES),
        (plain(Alter::EdgeReferences), REFERENCES),
        (plain(Alter::FrameReference), REFERENCES),
        (
            plain(Alter::NoValue),
            "its placement names no single RotateAngle owner",
        ),
        (plain(Alter::OtherValueTarget), OWNERS),
        (
            plain(Alter::OtherExtraTarget),
            "its extraOffset names no ExtraOffset parameter of the plane",
        ),
        (plain(Alter::NamedExtra), OWNERS),
        (
            plain(Alter::NonzeroExtra),
            "an ExtraOffset parameter of the plane is not an evaluated zero",
        ),
        (
            plain(Alter::NoAngle),
            "its placement value names no evaluated RotateAngle parameter",
        ),
    ] {
        let (inputs, losses) = stated(ref_type, selection, table, alter);
        assert!(inputs.iter().all(|input| input.role.is_none()), "{reason}");
        let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == unread && loss.message.contains(reason)),
            "{reason}: {losses:?}"
        );
    }
}
