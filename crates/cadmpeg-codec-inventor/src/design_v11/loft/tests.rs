// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::{PmDcUnitDimension, ReadParameter};
use crate::feature::tests::{test_feature, test_property};
use crate::feature::{PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
use cadmpeg_ir::design::selection::{OrderedSelection, Picks};

#[test]
fn partial_projection_keeps_options_and_other_native_families() {
    use crate::feature::node::{Node, NodeKind, Nodes};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    for other_family in ["Fillet", "Coil", "Sweep"] {
        let (source, properties) = loft_fixture();
        let node = Node {
            id: crate::feature::history_feature_id(&source.identity).expect("feature id"),
            record: source.id(),
            ordinal: 0,
            name: None,
            suppressed: Some(false),
            placed: true,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::Feature("Loft".to_owned()),
        };
        let mut other = node.clone();
        other.id = cadmpeg_ir::design::ids::FeatureId::mint("inventor:design:feature#other")
            .expect("feature id");
        other.record = "inventor:pmdc:feature#other".to_owned();
        other.ordinal = 1;
        other.kind = NodeKind::Feature(other_family.to_owned());
        let nodes = [node.clone(), other.clone()];
        let reads = crate::design_v11::Reads {
            nodes: Nodes {
                nodes: &nodes,
                operations: &crate::feature::operation::NO_OPERATIONS,
            },
            ..crate::design_v11::Reads::EMPTY
        };
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = crate::test_support::root_part_ir();
        let mut losses = Vec::new();
        crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut losses)
            .expect("history");
        let key = cadmpeg_ir::codec_name!("inventor:synthetic_control");
        let option = NativeOption::Bool(Dimension::Literal(false));
        for feature in &mut ir.design.features {
            if let FeatureOperation::Native { native_options, .. } =
                &mut feature.definition.operation
            {
                native_options.insert(key.clone(), option.clone());
            }
        }
        let mut inventory = FeatureInventory::default();
        inventory.features.push(source);
        inventory.properties.extend(properties);
        project(
            &ctx,
            &mut ir,
            &inventory,
            &[],
            reads,
            &std::collections::BTreeMap::new(),
            &mut losses,
        )
        .expect("partial projection");
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == node.id)
            .expect("part feature");
        let options = match &feature.definition.operation {
            FeatureOperation::Loft(value) => &value.native_options,
            _ => panic!("typed partial feature"),
        };
        assert_eq!(options.get(&key), Some(&option));
        let other = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == other.id)
            .expect("other feature");
        assert!(
            matches!(&other.definition.operation, FeatureOperation::Native { kind, native_options, .. }
            if kind.as_str() == format!("inventor:{other_family}") && native_options.get(&key) == Some(&option))
        );
        assert_eq!(
            losses
                .iter()
                .filter(|note| note.code.local_code() == "feature.loft-definition-partial")
                .count(),
            1
        );
    }
}

#[test]
fn parameter_slots_preserve_bindings_and_unit_dimensions() {
    let id = cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#synthetic")
        .expect("parameter id");
    let mut read = ReadParameter {
        id: id.clone(),
        owner: None,
        source_ordinal: 1,
        closure_ordinal: 1,
        name: "synthetic".to_owned(),
        expression: "1".to_owned(),
        dependencies: Vec::new(),
        dimension: PmDcUnitDimension::Length,
        number: None,
        symbol: None,
        native_ref: "inventor:pmdc:parameter#synthetic".to_owned(),
    };
    assert_eq!(
        parameter_option(&read),
        NativeOption::Length(Dimension::Parameter(id.clone()))
    );
    read.dimension = PmDcUnitDimension::Angle;
    assert_eq!(
        parameter_option(&read),
        NativeOption::Angle(Dimension::Parameter(id.clone()))
    );
    read.dimension = PmDcUnitDimension::Dimensionless;
    assert_eq!(
        parameter_option(&read),
        NativeOption::Real(Dimension::Parameter(id))
    );
}

fn reference(ordinal: u32) -> PmDcReference {
    PmDcReference::from_packed(0x8000_0000 | (ordinal + 1))
}

fn list(ordinals: &[u32]) -> PmDcReferenceList {
    PmDcReferenceList::new(
        2,
        Some(PmDcListMetadata::U32([
            u32::try_from(ordinals.len()).expect("small list"),
            0,
        ])),
        ordinals.iter().map(|ordinal| reference(*ordinal)).collect(),
    )
    .expect("list")
}

fn section_kind(entity: u32) -> PmDcFeaturePropertyKind {
    PmDcFeaturePropertyKind::LoftSection {
        entity_link: reference(entity),
        value: 0,
        condition: reference(8),
        parameters: [reference(9), reference(10)],
        map_value: 0,
        source_value: 1,
        option: PmDcReference::from_packed(0),
    }
}

fn boolean(value: bool) -> PmDcFeaturePropertyKind {
    PmDcFeaturePropertyKind::Boolean {
        name: String::new(),
        name_value: 0,
        value,
    }
}

fn enumeration(
    family: crate::feature::PmDcFeatureEnumFamily,
    type_value: i16,
    value: u16,
) -> PmDcFeaturePropertyKind {
    PmDcFeaturePropertyKind::Enumeration {
        family,
        type_value,
        value,
    }
}

fn loft_fixture() -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let mut properties = vec![
        test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::LoftSections,
                items: list(&[6, 7]),
            },
        ),
        test_property(
            1,
            enumeration(crate::feature::PmDcFeatureEnumFamily::PartOperation, 5, 1),
        ),
        test_property(2, boolean(false)),
        test_property(3, boolean(false)),
        test_property(
            4,
            enumeration(crate::feature::PmDcFeatureEnumFamily::Auxiliary, 2, 0),
        ),
        test_property(
            5,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: list(&[100]),
            },
        ),
        test_property(6, section_kind(100)),
        test_property(7, section_kind(101)),
        test_property(
            8,
            enumeration(crate::feature::PmDcFeatureEnumFamily::Auxiliary, 2, 0),
        ),
    ];
    for (ordinal, type_id) in [
        (4, crate::feature::loft_sweep::LOFT_MODE_TYPE),
        (6, crate::feature::loft_sweep::SECTION_TYPE),
        (7, crate::feature::loft_sweep::SECTION_TYPE),
        (8, crate::feature::loft_sweep::SECTION_CONDITION_TYPE),
    ] {
        properties[ordinal].identity.type_id =
            crate::record_identity::RecordTypeId::from_bytes(type_id);
    }
    (
        test_feature(20, 14, &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (13, 5)]),
        properties,
    )
}

fn property_at(properties: &[PmDcFeatureProperty], ordinal: u32) -> Option<&PmDcFeatureProperty> {
    properties
        .iter()
        .find(|record| record.identity.record_ordinal == ordinal)
}

fn prop_mut(properties: &mut [PmDcFeatureProperty], ordinal: u32) -> &mut PmDcFeatureProperty {
    properties
        .iter_mut()
        .find(|record| record.identity.record_ordinal == ordinal)
        .expect("property ordinal")
}

fn set_enum(
    properties: &mut [PmDcFeatureProperty],
    ordinal: u32,
    family: crate::feature::PmDcFeatureEnumFamily,
    type_value: i16,
    value: u16,
) {
    prop_mut(properties, ordinal)
        .edit(|record| record.kind = enumeration(family, type_value, value));
}

fn lookup<'a>(
    properties: &'a [PmDcFeatureProperty],
) -> impl Fn(u32) -> Option<&'a PmDcFeatureProperty> {
    move |ordinal| property_at(properties, ordinal)
}

#[test]
fn loft_keeps_section_order_and_unknown_construction() {
    let (source, properties) = loft_fixture();
    let partial = loft_sections(&source, lookup(&properties)).expect("positional Loft operands");
    assert_eq!(
        partial
            .sections
            .iter()
            .map(|record| record.id())
            .collect::<Vec<_>>(),
        [properties[6].id(), properties[7].id()]
    );
    assert_eq!(partial.boolean, Boolean::NewBody);
    assert!(partial.conditions.iter().all(Option::is_none));
    assert!(partial.rails.is_empty());
    assert!(partial.centerline.is_none());
    assert!(!partial.closed);
    assert!(partial.point_map.is_empty());
    assert!(!partial.point_map_native);
    let reads = std::collections::BTreeMap::new();
    let selections = partial
        .sections
        .iter()
        .map(|record| {
            profile_selection(record, &reads, SketchData::default())
                .expect("native section")
                .0
        })
        .collect::<Vec<_>>();
    assert_eq!(selections.len(), 2);
    assert!(selections
        .iter()
        .all(|selection| selection.native.is_some() && matches!(selection.picks, Picks::Unread)));
    assert!(loft_sections(&test_feature(20, 13, &[]), lookup(&properties)).is_none());
    assert!(loft_sections(&source, |_| None).is_none());
}

#[test]
fn loft_join_and_cut_map_to_their_booleans() {
    let (source, mut properties) = loft_fixture();
    set_enum(
        &mut properties,
        1,
        crate::feature::PmDcFeatureEnumFamily::PartOperation,
        5,
        3,
    );
    assert_eq!(
        loft_sections(&source, lookup(&properties))
            .expect("join")
            .boolean,
        Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input))
        }
    );
    set_enum(
        &mut properties,
        1,
        crate::feature::PmDcFeatureEnumFamily::PartOperation,
        5,
        2,
    );
    assert_eq!(
        loft_sections(&source, lookup(&properties))
            .expect("cut")
            .boolean,
        Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::unread(Anchor::Input))
        }
    );
    set_enum(
        &mut properties,
        1,
        crate::feature::PmDcFeatureEnumFamily::PartOperation,
        5,
        5,
    );
    assert!(loft_sections(&source, lookup(&properties)).is_none());
}

#[test]
fn loft_admits_sections_beyond_two_in_list_order() {
    let (source, mut properties) = loft_fixture();
    properties.push(test_property(11, section_kind(102)));
    prop_mut(&mut properties, 11).identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::loft_sweep::SECTION_TYPE);
    prop_mut(&mut properties, 0).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[6, 7, 11]),
        }
    });
    let partial = loft_sections(&source, lookup(&properties)).expect("three sections");
    assert_eq!(
        partial
            .sections
            .iter()
            .map(|record| record.identity.record_ordinal)
            .collect::<Vec<_>>(),
        [6, 7, 11]
    );
    // A single section and a repeated section keep the loft native.
    prop_mut(&mut properties, 0).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[6]),
        }
    });
    assert!(loft_sections(&source, lookup(&properties)).is_none());
    prop_mut(&mut properties, 0).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[6, 6]),
        }
    });
    assert!(loft_sections(&source, lookup(&properties)).is_none());
}

#[test]
fn loft_guide_rails_and_centre_line_follow_the_construction_value() {
    let (_, mut properties) = loft_fixture();
    // Two guide rails under construction value 0.
    properties.push(test_property(
        20,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[21, 22]),
        },
    ));
    for ordinal in [21, 22] {
        properties.push(test_property(ordinal, section_kind(200 + ordinal)));
        prop_mut(&mut properties, ordinal).identity.type_id =
            crate::record_identity::RecordTypeId::from_bytes(
                crate::feature::loft_sweep::SECTION_TYPE,
            );
    }
    let railed = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (7, 20), (9, 3), (10, 4), (13, 5)],
    );
    let partial = loft_sections(&railed, lookup(&properties)).expect("guide rails");
    assert_eq!(
        partial
            .rails
            .iter()
            .map(|record| record.identity.record_ordinal)
            .collect::<Vec<_>>(),
        [21, 22]
    );
    assert!(partial.centerline.is_none());
    // Construction value 1 takes one entry as the centre line.
    set_enum(
        &mut properties,
        4,
        crate::feature::PmDcFeatureEnumFamily::Auxiliary,
        2,
        1,
    );
    assert!(loft_sections(&railed, lookup(&properties)).is_none());
    prop_mut(&mut properties, 20).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[21]),
        }
    });
    let partial = loft_sections(&railed, lookup(&properties)).expect("centre line");
    assert!(partial.rails.is_empty());
    assert_eq!(
        partial
            .centerline
            .map(|record| record.identity.record_ordinal),
        Some(21)
    );
    // A centre-line value without an auxiliary list keeps the loft native.
    let plain = test_feature(20, 14, &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (13, 5)]);
    assert!(loft_sections(&plain, lookup(&properties)).is_none());
    // Construction value 2 keeps the loft native.
    set_enum(
        &mut properties,
        4,
        crate::feature::PmDcFeatureEnumFamily::Auxiliary,
        2,
        2,
    );
    assert!(loft_sections(&railed, lookup(&properties)).is_none());
}

#[test]
fn loft_closed_loop_and_point_map_slots_are_retained() {
    let (_, mut properties) = loft_fixture();
    prop_mut(&mut properties, 3).edit(|record| record.kind = boolean(true));
    let slotted = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (8, 30), (9, 3), (10, 4), (13, 5)],
    );
    let partial = loft_sections(&slotted, lookup(&properties)).expect("closed loop");
    assert!(partial.closed);
    // Slot 8 names no record in the fixture, so the operand stays native.
    assert!(partial.point_map_native);
    assert!(partial.point_map.is_empty());
    // A true slot 2 Boolean keeps the loft native.
    prop_mut(&mut properties, 2).edit(|record| record.kind = boolean(true));
    assert!(loft_sections(&slotted, lookup(&properties)).is_none());
}

#[test]
fn loft_point_map_members_decode_and_project_as_retained_options() {
    use crate::feature::node::{Node, NodeKind, Nodes};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    let (_, mut properties) = loft_fixture();
    properties.push(test_property(
        30,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::MappedPoints,
            items: list(&[31, 32]),
        },
    ));
    properties.push(test_property(
        31,
        PmDcFeaturePropertyKind::MappedPoint {
            curve: reference(40),
            endpoint: cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
        },
    ));
    properties.push(test_property(
        32,
        PmDcFeaturePropertyKind::MappedPoint {
            curve: reference(41),
            endpoint: cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite"),
        },
    ));
    for (ordinal, type_id) in [
        (30, crate::feature::loft_sweep::POINT_MAP_TYPE),
        (31, crate::feature::loft_sweep::MAPPED_POINT_TYPE),
        (32, crate::feature::loft_sweep::MAPPED_POINT_TYPE),
    ] {
        prop_mut(&mut properties, ordinal).identity.type_id =
            crate::record_identity::RecordTypeId::from_bytes(type_id);
    }
    let source = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (8, 30), (9, 3), (10, 4), (13, 5)],
    );
    let partial = loft_sections(&source, lookup(&properties)).expect("point map");
    assert!(!partial.point_map_native);
    assert_eq!(partial.point_map.len(), 2);
    assert_eq!(partial.point_map[0].endpoint.get(), 0.0);
    assert_eq!(partial.point_map[1].endpoint.get(), 1.0);

    // A slot-8 record that is not a point-map list stays native.
    prop_mut(&mut properties, 30).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[31]),
        }
    });
    let partial = loft_sections(&source, lookup(&properties)).expect("wrong slot 8 kind");
    assert!(partial.point_map_native);
    assert!(partial.point_map.is_empty());
    prop_mut(&mut properties, 30).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::MappedPoints,
            items: list(&[31, 32]),
        }
    });

    let node = Node {
        id: crate::feature::history_feature_id(&source.identity).expect("feature id"),
        record: source.id(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("Loft".to_owned()),
    };
    let nodes = [node.clone()];
    let reads = crate::design_v11::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = crate::test_support::root_part_ir();
    let mut losses = Vec::new();
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut losses).expect("history");
    let mut inventory = FeatureInventory::default();
    inventory.features.push(source);
    inventory.properties.extend(properties);
    project(
        &ctx,
        &mut ir,
        &inventory,
        &[],
        reads,
        &std::collections::BTreeMap::new(),
        &mut losses,
    )
    .expect("partial projection");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == node.id)
        .expect("part feature");
    let FeatureOperation::Loft(loft) = &feature.definition.operation else {
        panic!("typed partial feature")
    };
    let option = |name: &str| {
        loft.native_options
            .get(format!("inventor:{name}").as_str())
            .expect("option")
    };
    assert!(matches!(
        option("loft_point_map_0"),
        NativeOption::Text(Dimension::Literal(_))
    ));
    assert!(matches!(
        option("loft_point_map_1_endpoint"),
        NativeOption::Real(Dimension::Literal(value)) if value.get() == 1.0
    ));
    let codes = losses
        .iter()
        .map(|note| note.code.local_code())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"feature.loft-point-map-pairing-unresolved"));
    assert!(!codes.contains(&"feature.loft-point-map-native"));
}

#[test]
fn loft_interior_condition_one_is_free_with_an_assumption() {
    let (source, mut properties) = loft_fixture();
    let mut middle = test_property(11, section_kind(102));
    middle.identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::loft_sweep::SECTION_TYPE);
    properties.push(middle);
    prop_mut(&mut properties, 0).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[6, 11, 7]),
        };
    });
    for value in [0, 1, 2] {
        set_enum(
            &mut properties,
            8,
            crate::feature::PmDcFeatureEnumFamily::Auxiliary,
            2,
            value,
        );
        let partial = loft_sections(&source, lookup(&properties)).expect("section controls");
        assert_eq!(partial.conditions.len(), 3);
        assert_eq!(partial.interior_condition_assumed, value == 1);
        assert_eq!(partial.conditions[1].is_none(), value != 2);
        assert_eq!(partial.conditions[0].is_none(), value == 0);
        assert_eq!(partial.conditions[2].is_none(), value == 0);
    }
}

#[test]
fn loft_non_free_section_conditions_are_native() {
    let (source, mut properties) = loft_fixture();
    set_enum(
        &mut properties,
        8,
        crate::feature::PmDcFeatureEnumFamily::Auxiliary,
        2,
        1,
    );
    let partial = loft_sections(&source, lookup(&properties)).expect("directed condition");
    assert!(partial
        .conditions
        .iter()
        .all(|condition| matches!(condition, Some(SectionCondition::Native(_)))));
    set_enum(
        &mut properties,
        8,
        crate::feature::PmDcFeatureEnumFamily::Auxiliary,
        2,
        7,
    );
    assert!(loft_sections(&source, lookup(&properties)).is_none());
}

#[test]
fn loft_refuses_changed_section_scalars_and_extra_slots() {
    let (source, mut properties) = loft_fixture();
    prop_mut(&mut properties, 6).edit(|record| {
        if let PmDcFeaturePropertyKind::LoftSection { source_value, .. } = &mut record.kind {
            *source_value = 2;
        }
    });
    assert!(loft_sections(&source, lookup(&properties)).is_none());
    let (_, properties) = loft_fixture();
    let slotted = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (6, 5), (9, 3), (10, 4), (13, 5)],
    );
    assert!(loft_sections(&slotted, lookup(&properties)).is_none());
    let slotted = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (11, 5), (13, 5)],
    );
    assert!(loft_sections(&slotted, lookup(&properties)).is_none());
}

#[test]
fn partial_projection_emits_guides_spine_and_retained_control_losses() {
    use crate::feature::node::{Node, NodeKind, Nodes};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    let (_, mut properties) = loft_fixture();
    properties.push(test_property(
        20,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[21]),
        },
    ));
    properties.push(test_property(21, section_kind(201)));
    prop_mut(&mut properties, 21).identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::loft_sweep::SECTION_TYPE);
    prop_mut(&mut properties, 3).edit(|record| record.kind = boolean(true));
    prop_mut(&mut properties, 8).edit(|record| {
        record.kind = enumeration(crate::feature::PmDcFeatureEnumFamily::Auxiliary, 2, 1);
    });
    let source = test_feature(
        20,
        14,
        &[
            (0, 0),
            (1, 1),
            (2, 2),
            (7, 20),
            (8, 30),
            (9, 3),
            (10, 4),
            (13, 5),
        ],
    );
    let node = Node {
        id: crate::feature::history_feature_id(&source.identity).expect("feature id"),
        record: source.id(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("Loft".to_owned()),
    };
    let nodes = [node.clone()];
    let reads = crate::design_v11::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = crate::test_support::root_part_ir();
    let mut losses = Vec::new();
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut losses).expect("history");
    let mut inventory = FeatureInventory::default();
    inventory.features.push(source);
    inventory.properties.extend(properties);
    project(
        &ctx,
        &mut ir,
        &inventory,
        &[],
        reads,
        &std::collections::BTreeMap::new(),
        &mut losses,
    )
    .expect("partial projection");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == node.id)
        .expect("part feature");
    let FeatureOperation::Loft(loft) = &feature.definition.operation else {
        panic!("typed partial feature")
    };
    assert_eq!(loft.sections.len(), 2);
    assert_eq!(loft.guides.len(), 1);
    assert!(matches!(loft.guides[0].path.picks, Picks::Unread));
    assert!(loft.spine.is_none());
    assert_eq!(loft.shape.closed, Some(Dimension::Literal(true)));
    assert!(loft
        .sections
        .iter()
        .all(|section| matches!(section.condition, Some(SectionCondition::Native(_)))));
    let codes = losses
        .iter()
        .map(|note| note.code.local_code())
        .collect::<Vec<_>>();
    for expected in [
        "feature.loft-definition-partial",
        "feature.loft-guide-rails-native",
        "feature.loft-closed-loop-assumed",
        "feature.loft-point-map-native",
        "feature.loft-section-condition-native",
    ] {
        assert!(codes.contains(&expected), "missing loss {expected}");
    }
    assert!(!codes.contains(&"feature.loft-centerline-native"));
}

#[test]
fn resolved_sections_rails_and_centre_line_emit_sketch_picks() {
    use crate::feature::maps::ProfileRead;
    use crate::feature::node::{Node, NodeKind, Nodes};
    use crate::feature::operation::PathRead;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::selection::PickTarget;

    let (_, mut properties) = loft_fixture();
    // One centre-line entry under construction value 1.
    properties.push(test_property(
        20,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: list(&[21]),
        },
    ));
    properties.push(test_property(21, section_kind(201)));
    prop_mut(&mut properties, 21).identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::loft_sweep::SECTION_TYPE);
    set_enum(
        &mut properties,
        4,
        crate::feature::PmDcFeatureEnumFamily::Auxiliary,
        2,
        1,
    );
    let source = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (7, 20), (9, 3), (10, 4), (13, 5)],
    );
    let node = Node {
        id: crate::feature::history_feature_id(&source.identity).expect("feature id"),
        record: source.id(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: NodeKind::Feature("Loft".to_owned()),
    };
    let nodes = [node.clone()];
    let reads = crate::design_v11::Reads {
        nodes: Nodes {
            nodes: &nodes,
            operations: &crate::feature::operation::NO_OPERATIONS,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut ir = crate::test_support::root_part_ir();
    let mut losses = Vec::new();
    crate::design_v11::project_history(&ctx, &mut ir, reads, false, &mut losses).expect("history");
    let mut inventory = FeatureInventory::default();
    inventory.features.push(source);
    inventory.properties.extend(properties);
    let sketch = SketchId::mint("inventor:design:sketch#synthetic").expect("sketch");
    let curve = SketchEntityId::mint("inventor:design:sketch-entity#synthetic").expect("curve");
    let mut resolved = std::collections::BTreeMap::new();
    for ordinal in [6, 7] {
        let record = property_at(&inventory.properties, ordinal).expect("section record");
        resolved.insert(
            record.id(),
            ResolvedSelection::Profile(ProfileRead::Entities {
                sketch: sketch.clone(),
                entities: vec![curve.clone()],
            }),
        );
    }
    let centre = property_at(&inventory.properties, 21).expect("centre-line record");
    resolved.insert(
        centre.id(),
        ResolvedSelection::Path(PathRead::Curves {
            curves: vec![curve.clone()],
        }),
    );
    project(
        &ctx,
        &mut ir,
        &inventory,
        &[],
        reads,
        &resolved,
        &mut losses,
    )
    .expect("partial projection");
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == node.id)
        .expect("part feature");
    let FeatureOperation::Loft(loft) = &feature.definition.operation else {
        panic!("typed partial feature")
    };
    let named_curve = |selection: &OrderedSelection| match &selection.picks {
        Picks::Named(members) => members
            .as_slice()
            .iter()
            .all(|pick| matches!(&pick.target, PickTarget::SketchEntity(_))),
        _ => false,
    };
    assert_eq!(loft.sections.len(), 2);
    for section in &loft.sections {
        let SectionForm::Profile(profile) = &section.form else {
            panic!("profile section")
        };
        assert!(named_curve(profile));
    }
    let Some(Spine::Centerline { path, .. }) = &loft.spine else {
        panic!("centre-line spine")
    };
    assert!(named_curve(path));
    let codes = losses
        .iter()
        .map(|note| note.code.local_code())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"feature.loft-definition-partial"));
    assert!(codes.contains(&"feature.loft-centerline-effect-unresolved"));
    assert!(!codes.contains(&"feature.loft-centerline-native"));
}

#[test]
fn loft_point_map_member_failure_keeps_the_whole_operand_native() {
    let (_, mut properties) = loft_fixture();
    properties.push(test_property(
        30,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::MappedPoints,
            items: list(&[31, 32]),
        },
    ));
    properties.push(test_property(
        31,
        PmDcFeaturePropertyKind::MappedPoint {
            curve: reference(40),
            endpoint: cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
        },
    ));
    for (ordinal, type_id) in [
        (30, crate::feature::loft_sweep::POINT_MAP_TYPE),
        (31, crate::feature::loft_sweep::MAPPED_POINT_TYPE),
    ] {
        prop_mut(&mut properties, ordinal).identity.type_id =
            crate::record_identity::RecordTypeId::from_bytes(type_id);
    }
    let source = test_feature(
        20,
        14,
        &[(0, 0), (1, 1), (2, 2), (8, 30), (9, 3), (10, 4), (13, 5)],
    );

    // A member that resolves to no record keeps the whole operand native.
    let partial = loft_sections(&source, lookup(&properties)).expect("point map");
    assert!(partial.point_map_native);
    assert!(partial.point_map.is_empty());

    // A member that is not a mapped-point record does the same.
    properties.push(test_property(32, boolean(false)));
    let partial = loft_sections(&source, lookup(&properties)).expect("point map");
    assert!(partial.point_map_native);
    assert!(partial.point_map.is_empty());

    // A selector other than 0 or 1 does the same.
    prop_mut(&mut properties, 32).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::MappedPoint {
            curve: reference(41),
            endpoint: cadmpeg_ir::scalar::FiniteReal::new(2.0).expect("finite"),
        }
    });
    prop_mut(&mut properties, 32).identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(
            crate::feature::loft_sweep::MAPPED_POINT_TYPE,
        );
    let partial = loft_sections(&source, lookup(&properties)).expect("point map");
    assert!(partial.point_map_native);
    assert!(partial.point_map.is_empty());

    // Two read members present the map.
    prop_mut(&mut properties, 32).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::MappedPoint {
            curve: reference(41),
            endpoint: cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite"),
        }
    });
    let partial = loft_sections(&source, lookup(&properties)).expect("point map");
    assert!(!partial.point_map_native);
    assert_eq!(partial.point_map.len(), 2);
}

#[test]
fn partial_body_requires_one_owned_solid_loft_label() {
    use crate::feature::loft_sweep::slots::{LOFT_CLASS, SURFACE_LOFT_CLASS};
    use crate::feature::tests::test_label;

    let source = test_feature(20, 14, &[]);
    let mut inventory = FeatureInventory::default();
    assert_eq!(partial_body(&source, &inventory), None);
    inventory.labels.push(test_label(21, 1, LOFT_CLASS, &[]));
    assert_eq!(partial_body(&source, &inventory), None);
    inventory.labels.push(test_label(20, 2, LOFT_CLASS, &[]));
    assert_eq!(partial_body(&source, &inventory), Some(BodyForm::Solid));
    // The qualifier does not change the record that the owner selects.
    inventory.labels[1]
        .edit(|label| label.header.owner = crate::pmdc::PmDcReference::from_packed(21));
    assert!(!inventory.labels[1].header.owner.qualified());
    assert_eq!(partial_body(&source, &inventory), Some(BodyForm::Solid));
    inventory
        .labels
        .push(test_label(20, 3, SURFACE_LOFT_CLASS, &[]));
    assert_eq!(partial_body(&source, &inventory), None);
    inventory.labels = vec![test_label(20, 2, SURFACE_LOFT_CLASS, &[])];
    assert_eq!(partial_body(&source, &inventory), None);
}
