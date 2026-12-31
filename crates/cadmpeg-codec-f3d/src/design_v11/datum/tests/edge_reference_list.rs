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
const ORIGIN: u64 = 500;
const Y_AXIS: u64 = ORIGIN + 1;
const XY_PLANE: u64 = ORIGIN + 3;
const NO_ORIGIN_ENTITY: u64 = 999;
const ANGLE: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Member {
    Value(&'static str),
    Placement,
    Entity(u32, u64),
    Recipe(u32, ConstructionRecipeKind),
    Extra,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum EdgeList {
    Absent,
    Empty,
    OneReference,
}

/// The relations of the inputs, and the codes that state how far the rule read them.
fn stated(
    ref_type: u32,
    table: &[Member],
    edges: EdgeList,
) -> (Vec<Option<Relation>>, Vec<F3dLossCode>) {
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
    if table.contains(&Member::Entity(FIRST, Y_AXIS)) {
        let (sin, cos) = cadmpeg_ir::math::portable::Portable::portable_sin_cos(ANGLE);
        placement.fields.matrix.as_mut().unwrap().value = [
            [0.0, -cos, sin, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, sin, cos, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap();
    }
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
            Member::Entity(record, _) | Member::Recipe(record, _) => u64::from(*record),
            Member::Extra => u64::from(EXTRA),
        })
        .collect::<Vec<_>>();
    let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
    assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
    let selections = table.iter().filter_map(|member| match *member {
        Member::Entity(record_index, primary_identity) => Some(DesignWorkPlaneInput::Entity(
            DesignWorkPlaneInputSelection {
                record_index,
                primary_identity,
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
                entities: ReferenceRun::unlocated(entities),
            },
        )
        .unwrap()
    };
    let (mut entities, mut recipes) = (Vec::new(), Vec::new());
    for member in table {
        match member {
            Member::Entity(record, _) => entities.push(u64::from(*record)),
            Member::Recipe(record, _) => recipes.push(u64::from(*record)),
            Member::Value(_) | Member::Placement | Member::Extra => {}
        }
    }
    document.records.design_types = vec![
        design_type(
            0,
            PERSISTENT_GUID,
            Some(SELECTION_BASE),
            "Fusion",
            1,
            entities,
        ),
        design_type(50, RECIPE_GUID, Some(SELECTION_BASE), "Fusion", 2, recipes),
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
    let owners = table.iter().filter_map(|member| match *member {
        Member::Value(role) => Some((VALUE, role, ANGLE)),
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
    let read = document.stated();
    let FeatureOperation::Datum(datum) = read.operation else {
        panic!("a work plane")
    };
    let DatumElement::Plane(plane) = datum.element else {
        panic!("a plane")
    };
    let relations = plane
        .inputs
        .into_iter()
        .map(|input| input.role.map(|role| role.relation));
    let codes = [
        F3dLossCode::WorkPlaneConstructionUnread,
        F3dLossCode::WorkPlaneInputRolesUnchecked,
        F3dLossCode::WorkPlaneEdgeListAssumed,
    ];
    (
        relations.collect(),
        codes
            .into_iter()
            .filter(|code| read.losses.iter().any(|loss| loss.code == code.kind()))
            .collect(),
    )
}

#[test]
fn a_work_plane_rule_reads_a_placement_with_no_edge_list_as_one_with_an_empty_list() {
    use ConstructionRecipeKind::{Face, Vertex};
    use Member::{Entity, Extra, Placement, Recipe, Value};
    use Relation::{Angle, AtParameter, Coincident, Midway, Perpendicular, Tangent};

    let rotate = Value("RotateAngle");
    let (first, second) = (Recipe(FIRST, Face), Recipe(SECOND, Face));
    let line = Entity(FIRST, NO_ORIGIN_ENTITY);
    let cases: [(u32, Vec<Member>, Vec<Relation>); 9] = [
        (
            3,
            vec![
                rotate,
                Placement,
                Entity(FIRST, Y_AXIS),
                Entity(SECOND, XY_PLANE),
                Extra,
            ],
            vec![Coincident, Angle],
        ),
        (
            3,
            vec![rotate, Placement, first, second, Extra],
            vec![Coincident, Angle],
        ),
        (3, vec![rotate, line, Placement], vec![Coincident, Angle]),
        (4, vec![rotate, line, Placement], vec![Coincident, Angle]),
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
        let proved = table.contains(&Entity(SECOND, XY_PLANE));
        let codes = if proved {
            Vec::new()
        } else {
            vec![F3dLossCode::WorkPlaneInputRolesUnchecked]
        };
        let relations = relations.into_iter().map(Some).collect::<Vec<_>>();
        for (edges, assumed) in [
            (
                EdgeList::Absent,
                Some(F3dLossCode::WorkPlaneEdgeListAssumed),
            ),
            (EdgeList::Empty, None),
        ] {
            let codes = codes.iter().copied().chain(assumed).collect();
            assert_eq!(
                stated(ref_type, &table, edges),
                (relations.clone(), codes),
                "refType {ref_type}, {edges:?}"
            );
        }
        assert_eq!(
            stated(ref_type, &table, EdgeList::OneReference),
            (vec![None], vec![F3dLossCode::WorkPlaneConstructionUnread]),
            "refType {ref_type}"
        );
    }
}
