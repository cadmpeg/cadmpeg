// SPDX-License-Identifier: Apache-2.0
//! The edge-reference list of the placement, for each rule that reads it.

use super::super::super::body::tests::Document;
use super::super::*;
use crate::design::decode::placement_construction::work_planes::bind;
use crate::design_v11::parameters::OwnerPlace;
use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use cadmpeg_f3d_native::records::feature::path_features::pipe::{
    PERSISTENT_GUID, RECIPE_GUID, SELECTION_BASE,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignWorkPlaneInput, DesignWorkPlaneInputSelection, DesignWorkPlaneRecipeInput,
};
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::placement_construction::PlacementReference;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::scalar::FiniteReal;

const VALUE: u32 = 408;
const FIRST: u32 = 410;
const SECOND: u32 = 415;
const EXTRA: u32 = 427;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Member {
    Value(&'static str),
    Placement,
    Entity(u32),
    Recipe(u32, ConstructionRecipeKind),
    Extra,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum EdgeList {
    Absent,
    Empty,
    OneReference,
}

fn inputs(ref_type: u32, table: &[Member], edges: EdgeList) -> (Vec<ConstructionInput>, bool) {
    let mut fixtures = crate::test_support::work_plane::placements();
    let mut placement = fixtures.remove(match edges {
        EdgeList::Absent => 2,
        EdgeList::Empty | EdgeList::OneReference => 0,
    });
    assert_eq!(
        placement.fields.edge_references.is_none(),
        edges == EdgeList::Absent
    );
    if let Some(list) = placement.fields.edge_references.as_mut() {
        list.count.value = u32::from(edges == EdgeList::OneReference);
    }
    placement.fields.ref_type.value = ref_type;
    placement.fields.extra_offset = None;
    let holds_value = matches!(table[0], Member::Value(_));
    placement.fields.values.count.value = u32::from(holds_value);
    placement.fields.values.members = if holds_value {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(VALUE).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        vec![PlacementReference::new(0, bytes).unwrap()]
    } else {
        Vec::new()
    };

    let members = table
        .iter()
        .map(|member| match member {
            Member::Value(_) => u64::from(VALUE),
            Member::Placement => placement.record_index,
            Member::Entity(record) | Member::Recipe(record, _) => u64::from(*record),
            Member::Extra => u64::from(EXTRA),
        })
        .collect::<Vec<_>>();
    let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
    assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
    let selections = table.iter().filter_map(|member| match *member {
        Member::Entity(record_index) => Some(DesignWorkPlaneInput::Entity(
            DesignWorkPlaneInputSelection {
                record_index,
                primary_identity: 999,
                primary_identity_offset: 0,
            },
        )),
        Member::Recipe(record_index, recipe_kind) => {
            Some(DesignWorkPlaneInput::Recipe(DesignWorkPlaneRecipeInput {
                record_index,
                recipe_id: format!("f3d:Design/BulkStream.dat:construction-recipe#{record_index}"),
                recipe_kind,
            }))
        }
        Member::Value(_) | Member::Placement | Member::Extra => None,
    });
    scopes[0].work_plane_frame_mut().unwrap().input_selections = Some(selections.collect());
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
    let design_type = |offset: u64, guid: &str, version: u32, entities: Vec<u64>| {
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
                entities: ReferenceRun::unlocated(entities),
            },
        )
        .unwrap()
    };
    let (mut entities, mut recipes) = (Vec::new(), Vec::new());
    for member in table {
        match member {
            Member::Entity(record) => entities.push(u64::from(*record)),
            Member::Recipe(record, _) => recipes.push(u64::from(*record)),
            Member::Value(_) | Member::Placement | Member::Extra => {}
        }
    }
    document.records.design_types = vec![
        design_type(0, PERSISTENT_GUID, 1, entities),
        design_type(50, RECIPE_GUID, 2, recipes),
    ];
    let owners = table.iter().filter_map(|member| match *member {
        Member::Value(role) => Some((VALUE, role, 0.5)),
        Member::Extra => Some((EXTRA, "ExtraOffset", 0.0)),
        _ => None,
    });
    for (ordinal, (owner_index, role, value)) in owners.enumerate() {
        let quantity = match role {
            "RotateAngle" => Quantity::ANGLE,
            "PathDistance" => Quantity::REAL,
            _ => Quantity::LENGTH,
        };
        let number = FiniteReal::new(value).unwrap();
        document = document.parameter(
            role,
            ValueKind::Quantity(quantity),
            ParameterValue::Number(number),
        );
        let native = format!("f3d:Design/BulkStream.dat:design-parameter#{owner_index}");
        document.parameters[ordinal].native_ref =
            cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: list.clone(),
                ordinal: u32::try_from(ordinal).unwrap(),
                owner_index,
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
    let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
    (
        plane.inputs,
        stated.losses.iter().any(|loss| loss.code == unread),
    )
}

#[test]
fn a_work_plane_rule_reads_a_placement_with_no_edge_list_as_one_with_an_empty_list() {
    use ConstructionRecipeKind::{Face, Vertex};
    use Member::{Entity, Extra, Placement, Recipe, Value};
    use Relation::{Angle, AtParameter, Coincident, Midway, Perpendicular, Tangent};

    let rotate = Value("RotateAngle");
    let (first, second) = (Recipe(FIRST, Face), Recipe(SECOND, Face));
    let cases: [(u32, Vec<Member>, Vec<Relation>); 8] = [
        (
            3,
            vec![rotate, Placement, first, second, Extra],
            vec![Coincident, Angle],
        ),
        (
            3,
            vec![rotate, Entity(FIRST), Placement],
            vec![Coincident, Angle],
        ),
        (
            4,
            vec![rotate, Entity(FIRST), Placement],
            vec![Coincident, Angle],
        ),
        (5, vec![Placement, first, second], vec![Midway]),
        (
            8,
            vec![Placement, first, second, Extra],
            vec![Coincident, Coincident],
        ),
        (10, vec![rotate, first, Placement], vec![Tangent, Angle]),
        (
            11,
            vec![Placement, first, Recipe(SECOND, Vertex), Extra],
            vec![Tangent, Coincident],
        ),
        (
            13,
            vec![Value("PathDistance"), Placement, first, Extra],
            vec![AtParameter, Perpendicular],
        ),
    ];
    for (ref_type, table, relations) in cases {
        for edges in [EdgeList::Absent, EdgeList::Empty] {
            let (inputs, unread) = inputs(ref_type, &table, edges);
            let stated = inputs
                .iter()
                .map(|input| input.role.as_ref().map(|role| role.relation.clone()))
                .collect::<Vec<_>>();
            let expected = relations.iter().cloned().map(Some).collect::<Vec<_>>();
            assert_eq!(stated, expected, "refType {ref_type}, {edges:?}");
            assert!(!unread, "refType {ref_type}, {edges:?}");
        }
        let (inputs, unread) = inputs(ref_type, &table, EdgeList::OneReference);
        assert!(
            unread && inputs.iter().all(|input| input.role.is_none()),
            "refType {ref_type}"
        );
    }
}
