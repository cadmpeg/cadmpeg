// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::tests::section_features::{
    enumeration, family_node, list, lookup, names_sketch_entities, project_one_feature, prop_mut,
    property_at, reference, set_enum,
};
use crate::feature::tests::{test_feature, test_property};
use crate::feature::{PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use crate::pmdc::PmDcReference;
use cadmpeg_ir::design::options::{BooleanOp, Targets};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_test_support::ids::mint;

#[test]
fn partial_projection_keeps_options_and_other_native_families() {
    use crate::feature::node::{NodeKind, Nodes};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    for other_family in ["Fillet", "Coil", "Sweep"] {
        let (source, properties) = loft_fixture();
        let node = family_node(&source, "Loft");
        let mut other = node.clone();
        other.id = mint::<cadmpeg_ir::design::ids::FeatureId>("inventor:design:feature#other");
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
        let index = FinishIndex::new(
            &inventory,
            &[],
            reads.parameters,
            crate::design_v11::operations::selections::SketchData::default(),
        );
        project(
            &ctx,
            &mut ir,
            &inventory,
            &index,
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

#[test]
fn the_qualifier_of_an_operand_reference_does_not_change_the_record() {
    let (mut source, mut properties) = loft_fixture();
    for slot in [0, 1, 2, 9, 10, 13] {
        let index = source.properties.references()[slot].index();
        crate::test_support::split::set_slot(&mut source, slot, PmDcReference::from_packed(index));
    }
    for section in [6, 7] {
        properties[section].edit(|property| {
            if let PmDcFeaturePropertyKind::LoftSection {
                condition,
                parameters,
                ..
            } = &mut property.kind
            {
                for reference in parameters.iter_mut().chain([condition]) {
                    *reference = PmDcReference::from_packed(reference.index());
                }
            }
        });
    }
    assert!(loft_sections(&source, lookup(&properties)).is_some());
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
        4,
    );
    assert_eq!(
        loft_sections(&source, lookup(&properties))
            .expect("intersect")
            .boolean,
        Boolean::Apply {
            op: BooleanOp::Intersect,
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
    let plain = test_feature(20, 14, &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (13, 5)]);
    assert!(loft_sections(&plain, lookup(&properties)).is_none());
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
fn loft_point_map_members_decode_and_project_as_retained_options() {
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

    let (feature, losses) = project_one_feature(project, "Loft", source, properties, |_| {
        std::collections::BTreeMap::new()
    });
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
fn resolved_sections_rails_and_centre_line_emit_sketch_picks() {
    use crate::feature::maps::ProfileRead;
    use crate::feature::operation::PathRead;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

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
    let (feature, losses) = project_one_feature(project, "Loft", source, properties, |inventory| {
        let sketch = mint::<SketchId>("inventor:design:sketch#synthetic");
        let curve = mint::<SketchEntityId>("inventor:design:sketch-entity#synthetic");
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
        resolved
    });
    let FeatureOperation::Loft(loft) = &feature.definition.operation else {
        panic!("typed partial feature")
    };
    assert_eq!(loft.sections.len(), 2);
    for section in &loft.sections {
        let cadmpeg_ir::design::ops::swept::SectionForm::Profile(profile) = &section.form else {
            panic!("profile section")
        };
        assert!(names_sketch_entities(profile));
    }
    let Some(Spine::Centerline { path, .. }) = &loft.spine else {
        panic!("centre-line spine")
    };
    assert!(names_sketch_entities(path));
    let codes = losses
        .iter()
        .map(|note| note.code.local_code())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"feature.loft-definition-partial"));
    assert!(codes.contains(&"feature.loft-centerline-effect-unresolved"));
    assert!(!codes.contains(&"feature.loft-centerline-native"));
}
