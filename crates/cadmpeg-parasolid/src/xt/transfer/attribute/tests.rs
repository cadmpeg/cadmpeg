// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the attribute row transfer.

use std::num::NonZeroU32;

use cadmpeg_ir::attributes::AttributeValue;

use super::{field_rows, list_facts, SYSTEM_DENSITY, UNRESOLVED_CLASS};
use crate::xmt::NonNullXmt;
use crate::xt::attribute::{
    AttributeAction, AttributeClass, AttributeFacts, AttributeFactsPath, AttributeField,
    AttributeFieldName, AttributeFieldNames, AttributeFieldValue, AttributeInstance,
    AttributeUnresolved,
};

fn field_names(names: &[&str]) -> AttributeFieldNames {
    AttributeFieldNames {
        offset: 0,
        names: names
            .iter()
            .map(|name| AttributeFieldName {
                value_offset: 0,
                text: (*name).to_owned(),
            })
            .collect(),
    }
}

fn class(name: &str, names: Option<Vec<&str>>) -> AttributeClass {
    AttributeClass {
        offset: 0,
        xmt: NonNullXmt::try_from(50).expect("non-null identity"),
        next_definition_xmt: None,
        identifier_xmt: NonNullXmt::try_from(51).expect("non-null identity"),
        identifier_offset: 0,
        name: name.to_owned(),
        type_id: NonZeroU32::new(8000).expect("nonzero type"),
        actions: [AttributeAction::Code0; 8],
        legal_owner_flags: Vec::new(),
        field_codes: vec![AttributeField::Integer, AttributeField::Real],
        field_names_xmt: None,
        field_names: names.map(|names| field_names(&names)),
    }
}

fn names(class: &AttributeClass, fields: &[AttributeFieldValue]) -> Vec<(Option<usize>, String)> {
    field_rows(&class.name, Some(class), fields)
        .expect("finite field values")
        .into_iter()
        .map(|row| (row.field, row.name))
        .collect()
}

#[test]
fn a_named_field_takes_its_type_99_name() {
    let class = class("CLASS", Some(vec!["count", "scale"]));
    let rows = field_rows(
        &class.name,
        Some(&class),
        &[
            AttributeFieldValue::Integer(vec![7, 8]),
            AttributeFieldValue::Real(vec![0.5]),
        ],
    )
    .expect("finite field values");
    let rows: Vec<(Option<usize>, &str, &[AttributeValue])> = rows
        .iter()
        .map(|row| (row.field, row.name.as_str(), row.values.as_slice()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                Some(0),
                "CLASS.count",
                [AttributeValue::Integer(7), AttributeValue::Integer(8)].as_slice()
            ),
            (
                Some(1),
                "CLASS.scale",
                [AttributeValue::float(0.5).expect("finite")].as_slice()
            ),
        ]
    );
}

#[test]
fn an_unnamed_field_takes_its_index_and_an_absent_field_yields_no_row() {
    assert_eq!(
        names(
            &class("CLASS", None),
            &[
                AttributeFieldValue::Absent,
                AttributeFieldValue::Real(vec![0.5]),
            ]
        ),
        [(Some(1), "CLASS.field1".to_owned())]
    );
}

#[test]
fn the_density_system_attribute_names_its_fields() {
    assert_eq!(
        names(
            &class(SYSTEM_DENSITY, None),
            &[
                AttributeFieldValue::Real(vec![7.8]),
                AttributeFieldValue::Integer(vec![1]),
            ]
        ),
        [
            (Some(0), format!("{SYSTEM_DENSITY}.density")),
            (Some(1), format!("{SYSTEM_DENSITY}.units")),
        ]
    );
}

#[test]
fn a_record_that_states_no_field_value_keeps_one_class_row() {
    assert_eq!(
        names(
            &class("MARKER", None),
            &[AttributeFieldValue::Absent, AttributeFieldValue::Unresolved]
        ),
        [(None, "MARKER".to_owned())]
    );
}

fn instance(xmt: u32, owner: u32, next: u32, classified: bool) -> AttributeInstance {
    AttributeInstance {
        offset: usize::try_from(xmt).expect("small identity"),
        xmt: NonNullXmt::try_from(xmt).expect("non-null identity"),
        sequence: NonZeroU32::new(1).expect("nonzero sequence"),
        owner_xmt: owner,
        next_xmt: next,
        definition_xmt: 50,
        class_index: classified.then_some(0),
        fields: Vec::new(),
    }
}

fn facts(instances: Vec<AttributeInstance>, refused: &[u32]) -> AttributeFacts {
    AttributeFacts {
        path: AttributeFactsPath::Terminated,
        classes: vec![class("CLASS", None)],
        instances,
        unresolved: refused
            .iter()
            .map(|xmt| AttributeUnresolved::InstanceRefused {
                offset: 0,
                xmt: *xmt,
            })
            .collect(),
    }
}

#[test]
fn a_list_of_classified_records_resolves() {
    let facts = facts(
        vec![instance(40, 7, 41, true), instance(41, 7, 1, true)],
        &[],
    );
    assert!(list_facts([(100, 7, 40)], &facts).is_empty());
}

#[test]
fn a_list_that_reaches_a_refused_record_is_unresolved() {
    let facts = facts(vec![instance(40, 7, 41, true)], &[41]);
    assert_eq!(
        list_facts([(100, 7, 40)], &facts),
        [AttributeUnresolved::ListUnresolved {
            offset: 100,
            list_xmt: 40
        }]
    );
}

#[test]
fn a_list_that_ends_at_an_unknown_record_resolves() {
    let facts = facts(vec![instance(40, 7, 41, true)], &[]);
    assert!(list_facts([(100, 7, 40)], &facts).is_empty());
}

#[test]
fn an_owner_of_an_unclassified_record_is_unresolved() {
    let facts = facts(
        vec![instance(40, 7, 1, true), instance(42, 7, 1, false)],
        &[],
    );
    assert_eq!(
        list_facts([(100, 7, 40)], &facts),
        [AttributeUnresolved::ListUnresolved {
            offset: 100,
            list_xmt: 40
        }]
    );
}

#[test]
fn a_record_with_no_resolved_class_takes_the_unresolved_class_name() {
    let rows = field_rows(
        UNRESOLVED_CLASS,
        None,
        &[AttributeFieldValue::Text("deadbeef".to_owned())],
    )
    .expect("finite field values");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, format!("{UNRESOLVED_CLASS}.field0"));
    assert_eq!(
        rows[0].values,
        [AttributeValue::String("deadbeef".to_owned())]
    );
}

/// Attach one stream's attribute instances of class `class` to a unit cube
/// whose first shell, face and loop carry the stream-3 identities of
/// records 58, 60 and 59.
fn attach_to_cube(
    class: AttributeClass,
    instances: Vec<AttributeInstance>,
) -> Vec<cadmpeg_ir::attributes::SourceAttribute> {
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId};

    use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};
    use crate::xt::node_kind::NodeKind;

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.shells[0].id = ShellId::mint("nx:s3:shell#58").expect("identity grammar");
    ir.geometry.faces[0].id = FaceId::mint("nx:s3:face#60").expect("identity grammar");
    ir.geometry.loops[0].id = LoopId::mint("nx:s3:loop#59").expect("identity grammar");
    let before = ir.model.attributes.len();
    let owners = [
        (58, NodeKind::Shell),
        (60, NodeKind::Face),
        (59, NodeKind::Loop),
    ]
    .into_iter()
    .map(|(xmt, kind)| (xmt, vec![kind]))
    .collect();
    let stream = super::StreamAttributes {
        ordinal: 3,
        owners,
        facts: AttributeFacts {
            path: AttributeFactsPath::Terminated,
            classes: vec![class],
            instances,
            unresolved: Vec::new(),
        },
    };
    let identity = ParasolidIdentityProfile::new("nx");
    let unresolved = super::attach_attributes(
        &mut ir,
        &mut cadmpeg_ir::AnnotationBuilder::new(),
        XtProfiles::new(&identity, &ParasolidAnnotationProfile),
        &std::collections::BTreeMap::new(),
        vec![stream],
        &std::collections::BTreeMap::new(),
    )
    .expect("valid attribute rows");
    assert!(unresolved.is_empty());
    ir.model.attributes.split_off(before)
}

fn owned_instance(xmt: u32, owner: u32, fields: Vec<AttributeFieldValue>) -> AttributeInstance {
    AttributeInstance {
        class_index: Some(0),
        fields,
        ..instance(xmt, owner, 1, true)
    }
}

#[test]
fn string_attribute_output_preserves_value() {
    let attributes = attach_to_cube(
        class("CLASS", None),
        vec![owned_instance(
            50,
            60,
            vec![AttributeFieldValue::Text("TEXT".to_owned())],
        )],
    );
    assert_eq!(attributes.len(), 1);
    assert_eq!(
        attributes[0].values,
        [Some(AttributeValue::String("TEXT".to_owned()))]
    );
}

#[test]
fn topology_numeric_attribute_values_transfer_in_native_lane_order() {
    use cadmpeg_ir::attributes::AttributeTarget;
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId};

    let fields = || {
        vec![
            AttributeFieldValue::Integer(vec![4, u32::MAX]),
            AttributeFieldValue::Real(vec![0.25, 7.5]),
        ]
    };
    let attributes = attach_to_cube(
        class("CLASS", None),
        vec![
            owned_instance(50, 58, fields()),
            owned_instance(51, 60, fields()),
            owned_instance(52, 59, fields()),
        ],
    );
    assert_eq!(attributes.len(), 6);
    for (rows, target) in [
        (
            &attributes[0..2],
            AttributeTarget::Shell(ShellId::mint("nx:s3:shell#58").expect("identity grammar")),
        ),
        (
            &attributes[2..4],
            AttributeTarget::Face(FaceId::mint("nx:s3:face#60").expect("identity grammar")),
        ),
        (
            &attributes[4..6],
            AttributeTarget::Loop(LoopId::mint("nx:s3:loop#59").expect("identity grammar")),
        ),
    ] {
        assert!(rows.iter().all(|row| row.target.entity == target));
        assert_eq!(
            rows[0].values,
            [
                Some(AttributeValue::Integer(4)),
                Some(AttributeValue::Integer(i64::from(u32::MAX)))
            ]
        );
        assert_eq!(
            rows[1].values,
            [
                Some(AttributeValue::float(0.25).expect("finite")),
                Some(AttributeValue::float(7.5).expect("finite"))
            ]
        );
    }
}

/// The class of `name` whose fields carry `field_codes`.
fn class_with(name: &str, field_codes: Vec<AttributeField>) -> AttributeClass {
    AttributeClass {
        field_codes,
        ..class(name, None)
    }
}

#[test]
fn fallback_attribute_name_keeps_class_prefix() {
    let mut fields = vec![AttributeFieldValue::Absent; 7];
    fields.push(AttributeFieldValue::Text("TEXT".to_owned()));
    assert_eq!(
        names(&class("CLASS", None), &fields),
        [(Some(7), "CLASS.field7".to_owned())]
    );
}

#[test]
fn topology_attribute_field_names_use_unique_declared_assignments() {
    let fields = vec![
        AttributeFieldValue::Real(vec![1.0]),
        AttributeFieldValue::Text("kg".to_owned()),
    ];
    let density = class_with(
        SYSTEM_DENSITY,
        vec![AttributeField::Real, AttributeField::Character],
    );
    assert_eq!(
        names(&density, &fields),
        [
            (Some(0), format!("{SYSTEM_DENSITY}.density")),
            (Some(1), format!("{SYSTEM_DENSITY}.units")),
        ]
    );
    let generic = class_with(
        "CLASS",
        vec![AttributeField::Real, AttributeField::Character],
    );
    assert_eq!(
        names(&generic, &fields)[0],
        (Some(0), "CLASS.field0".to_owned())
    );
    let named = AttributeClass {
        field_names: Some(field_names(&["width", "units"])),
        ..class_with(
            "PVM/25_1",
            vec![AttributeField::Real, AttributeField::Character],
        )
    };
    assert_eq!(
        names(&named, &fields),
        [
            (Some(0), "PVM/25_1.width".to_owned()),
            (Some(1), "PVM/25_1.units".to_owned()),
        ]
    );
}

#[test]
fn topology_attribute_fields_use_declared_ordinal_and_type_for_every_class() {
    let class = class_with(
        "SDL/TYSA_BLEND_ID",
        vec![AttributeField::Character, AttributeField::Real],
    );
    assert_eq!(
        names(
            &class,
            &[
                AttributeFieldValue::Text("blend".to_owned()),
                AttributeFieldValue::Real(vec![0.5]),
            ],
        ),
        [
            (Some(0), "SDL/TYSA_BLEND_ID.field0".to_owned()),
            (Some(1), "SDL/TYSA_BLEND_ID.field1".to_owned()),
        ]
    );
}

#[test]
fn topology_attribute_index_retains_linked_type_81_records() {
    use cadmpeg_ir::attributes::AttributeTarget;
    use cadmpeg_ir::ids::FaceId;

    // The list head 50 links the child record 51; both name FACE 60.
    let attributes = attach_to_cube(
        class_with("CLASS", vec![AttributeField::Real]),
        vec![
            AttributeInstance {
                next_xmt: 51,
                ..owned_instance(50, 60, vec![AttributeFieldValue::Real(vec![1.0])])
            },
            owned_instance(51, 60, vec![AttributeFieldValue::Real(vec![2.0])]),
        ],
    );
    assert_eq!(attributes.len(), 2);
    assert!(attributes.iter().all(|attribute| {
        attribute.target.entity
            == AttributeTarget::Face(FaceId::mint("nx:s3:face#60").expect("identity grammar"))
            && attribute.name == "CLASS.field0"
    }));
    assert_ne!(attributes[0].id, attributes[1].id);
    assert_eq!(
        attributes[0].values,
        [Some(AttributeValue::float(1.0).expect("finite"))]
    );
    assert_eq!(
        attributes[1].values,
        [Some(AttributeValue::float(2.0).expect("finite"))]
    );
}

#[test]
fn topology_structured_attribute_values_preserve_serialized_lanes() {
    use cadmpeg_ir::attributes::AttributeTarget;
    use cadmpeg_ir::ids::FaceId;

    let attributes = attach_to_cube(
        class_with(
            "CLASS",
            vec![
                AttributeField::Point,
                AttributeField::Vector,
                AttributeField::Direction,
                AttributeField::Axis,
                AttributeField::Tag,
                AttributeField::Unicode,
            ],
        ),
        vec![owned_instance(
            50,
            60,
            vec![
                AttributeFieldValue::Point(vec![[1.0, 2.0, 3.0]]),
                AttributeFieldValue::Vector(vec![[4.0, 5.0, 6.0]]),
                AttributeFieldValue::Direction(vec![[7.0, 8.0, 9.0]]),
                AttributeFieldValue::Axis(vec![[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]]),
                AttributeFieldValue::Tag(vec![u32::MAX]),
                AttributeFieldValue::Unicode("μ".to_owned()),
            ],
        )],
    );
    assert_eq!(attributes.len(), 6);
    assert!(attributes.iter().all(|attribute| {
        attribute.target.entity
            == AttributeTarget::Face(FaceId::mint("nx:s3:face#60").expect("identity grammar"))
    }));
    let values = attributes
        .iter()
        .map(|attribute| (attribute.name.as_str(), attribute.values.as_slice()))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        values["CLASS.field0"],
        [Some(
            AttributeValue::vector([1.0, 2.0, 3.0]).expect("finite")
        )]
    );
    assert_eq!(
        values["CLASS.field3"],
        [Some(
            AttributeValue::vector([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]).expect("finite")
        )]
    );
    assert_eq!(
        values["CLASS.field4"],
        [Some(AttributeValue::Integer(i64::from(u32::MAX)))]
    );
    assert_eq!(
        values["CLASS.field5"],
        [Some(AttributeValue::String("μ".into()))]
    );
}
