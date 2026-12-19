// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::tests::{test_feature, test_property};
use crate::feature::{PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};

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
        project(&ctx, &mut ir, &inventory, &[], &[], &mut losses).expect("partial projection");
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

fn loft_fixture() -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let reference = |ordinal| PmDcReference::from_packed(0x8000_0000 | (ordinal + 1));
    let list = |ordinals: &[u32]| {
        PmDcReferenceList::new(
            2,
            Some(PmDcListMetadata::U32([
                u32::try_from(ordinals.len()).expect("small list"),
                0,
            ])),
            ordinals.iter().map(|ordinal| reference(*ordinal)).collect(),
        )
        .expect("list")
    };
    let section = |entity| PmDcFeaturePropertyKind::LoftSection {
        entity_link: reference(entity),
        value: 0,
        condition: reference(8),
        parameters: [reference(9), reference(10)],
        map_value: 0,
        source_value: 1,
        option: PmDcReference::from_packed(0),
    };
    let boolean = PmDcFeaturePropertyKind::Boolean {
        name: String::new(),
        name_value: 0,
        value: false,
    };
    let enumeration = |family, type_value, value| PmDcFeaturePropertyKind::Enumeration {
        family,
        type_value,
        value,
    };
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
        test_property(2, boolean.clone()),
        test_property(3, boolean),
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
        test_property(6, section(100)),
        test_property(7, section(101)),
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

#[test]
fn loft_keeps_section_order_and_unknown_construction() {
    let (source, properties) = loft_fixture();
    let property = |ordinal| {
        properties
            .iter()
            .find(|record| record.identity.record_ordinal == ordinal)
    };
    let (sections, boolean) = loft_sections(&source, property).expect("positional Loft operands");
    assert_eq!(
        sections.map(crate::record_identity::Located::id),
        [properties[6].id(), properties[7].id()]
    );
    assert_eq!(boolean, Boolean::NewBody);
    let selections = sections.map(|section| selection(section).expect("native section"));
    let FeatureOperation::Loft(loft) = partial_loft(
        selections,
        boolean,
        NativeOptions::new(),
        NativeOptions::new(),
    ) else {
        panic!("Loft")
    };
    assert_eq!(loft.sections.len(), 2);
    assert!(loft.sections.iter().all(|section| matches!(&section.form, SectionForm::Profile(selection) if selection.native.is_some() && matches!(selection.picks, Picks::Unread)) && section.condition.is_none()));
    assert!(loft.correspondence.is_none());
    assert!(loft.shape.style.is_none());
    assert!(loft.output.body.is_none());
    assert!(loft_sections(
        &test_feature(
            20,
            14,
            &[(0, 0), (1, 1), (2, 2), (7, 0), (9, 3), (10, 4), (13, 5)]
        ),
        property
    )
    .is_none());
    assert!(loft_sections(&test_feature(20, 13, &[]), property).is_none());
    assert!(loft_sections(&source, |_| None).is_none());
}

#[test]
fn loft_join_keeps_unread_targets_and_refuses_changed_section_controls() {
    let (source, mut properties) = loft_fixture();
    properties[1].edit(|record| {
        record.kind = PmDcFeaturePropertyKind::Enumeration {
            family: crate::feature::PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: 3,
        }
    });
    let lookup = |ordinal| {
        properties
            .iter()
            .find(|record| record.identity.record_ordinal == ordinal)
    };
    assert_eq!(
        loft_sections(&source, lookup).expect("join").1,
        Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::unread(Anchor::Input))
        }
    );
    properties[6].edit(|record| {
        if let PmDcFeaturePropertyKind::LoftSection { source_value, .. } = &mut record.kind {
            *source_value = 2;
        }
    });
    assert!(loft_sections(&source, |ordinal| properties
        .iter()
        .find(|record| record.identity.record_ordinal == ordinal))
    .is_none());
}
