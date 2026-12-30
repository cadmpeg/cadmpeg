// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::tests::section_features::{
    enumeration, family_node, list, names_sketch_entities, project_one_feature, property_at,
    reference,
};
use crate::feature::tests::{test_feature, test_property};
use crate::feature::{PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_test_support::ids::mint;

fn selection_kind(entity: u32) -> PmDcFeaturePropertyKind {
    PmDcFeaturePropertyKind::ProfileSelection {
        entity_link: reference(entity),
        value: 0,
    }
}

fn sweep_fixture() -> (PmDcFeature, Vec<PmDcFeatureProperty>) {
    let properties = vec![
        test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items: list(&[3]),
            },
        ),
        test_property(
            1,
            enumeration(crate::feature::PmDcFeatureEnumFamily::PartOperation, 5, 1),
        ),
        test_property(2, selection_kind(50)),
        test_property(3, selection_kind(51)),
        test_property(
            4,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: list(&[100]),
            },
        ),
        test_property(5, selection_kind(52)),
    ];
    (
        test_feature(20, 16, &[(0, 0), (1, 2), (2, 1), (15, 4)]),
        properties,
    )
}

fn sweep_is_admitted(source: &PmDcFeature, properties: &[PmDcFeatureProperty]) -> bool {
    sweep_operands(source, |ordinal| {
        properties
            .iter()
            .find(|property| property.identity.record_ordinal == ordinal)
    })
    .is_some()
}

#[test]
fn the_qualifier_of_an_operand_reference_does_not_change_the_record() {
    let (mut source, properties) = sweep_fixture();
    for slot in [0, 1, 2, 15] {
        let index = source.properties.references()[slot].index();
        crate::test_support::split::set_slot(
            &mut source,
            slot,
            crate::pmdc::PmDcReference::from_packed(index),
        );
    }
    assert!(sweep_is_admitted(&source, &properties));
}

#[test]
fn a_selection_without_an_entity_link_refuses_the_partial_sweep() {
    for selection in [2, 3] {
        let (source, mut properties) = sweep_fixture();
        assert!(sweep_is_admitted(&source, &properties));
        properties[selection].edit(|property| {
            property.kind = PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: crate::pmdc::PmDcReference::from_packed(0),
                value: 0,
            };
        });
        assert!(!sweep_is_admitted(&source, &properties));
    }
}

#[test]
fn partial_projection_emits_unread_selections_and_losses() {
    use crate::feature::node::{NodeKind, Nodes};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    for (sections, further) in [(&[3][..], false), (&[3, 3][..], true)] {
        let (_, mut properties) = sweep_fixture();
        properties[0] = test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items: list(sections),
            },
        );
        let source = test_feature(20, 16, &[(0, 0), (1, 2), (2, 1), (11, 5), (15, 4)]);
        let node = family_node(&source, "Sweep");
        let mut other = node.clone();
        other.id = mint::<cadmpeg_ir::design::ids::FeatureId>("inventor:design:feature#other");
        other.record = "inventor:pmdc:feature#other".to_owned();
        other.ordinal = 1;
        other.kind = NodeKind::Feature("Loft".to_owned());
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
        let mut inventory = crate::feature::FeatureInventory::default();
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
        if further {
            let FeatureOperation::Loft(loft) = &feature.definition.operation else {
                panic!(
                    "multi-section sweep should emit Loft, got {:?}",
                    feature.definition.operation
                )
            };
            assert_eq!(loft.sections.len(), 2);
            for section in &loft.sections {
                let cadmpeg_ir::design::ops::swept::SectionForm::Profile(profile) = &section.form
                else {
                    panic!("profile section");
                };
                assert!(matches!(profile.picks, Picks::Unread));
            }
            let Some(cadmpeg_ir::design::ops::swept::Spine::Path { path, .. }) = &loft.spine else {
                panic!("expected Spine::Path, got {:?}", loft.spine);
            };
            assert!(matches!(path.picks, Picks::Unread));
            assert_eq!(loft.guides.len(), 1);
            assert!(matches!(loft.guides[0].path.picks, Picks::Unread));
            assert_eq!(
                loft.output.body,
                Some(cadmpeg_ir::design::options::BodyForm::Solid)
            );
        } else {
            let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
                panic!("typed partial feature")
            };
            let SweepSection::Profile(profile) = &sweep.section else {
                panic!("profile section")
            };
            assert!(matches!(profile.picks, Picks::Unread));
            assert!(matches!(sweep.path.picks, Picks::Unread));
            assert_eq!(sweep.guides.len(), 1);
            assert!(matches!(sweep.guides[0].path.picks, Picks::Unread));
            assert!(sweep.controls.orientation.is_none());
            assert_eq!(
                sweep.output.body,
                Some(cadmpeg_ir::design::options::BodyForm::Solid)
            );
        }
        let other = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == other.id)
            .expect("other feature");
        assert!(matches!(
            &other.definition.operation,
            FeatureOperation::Native { kind, .. } if kind.as_str() == "inventor:Loft"
        ));
        let codes = losses
            .iter()
            .map(|note| note.code.local_code())
            .collect::<Vec<_>>();
        assert!(codes.contains(&"feature.sweep-definition-partial"));
        assert!(codes.contains(&"feature.sweep-guide-rail-native"));
    }
}

#[test]
fn resolved_selections_emit_sketch_picks_and_the_open_rail_effect() {
    use crate::feature::maps::ProfileRead;
    use crate::feature::operation::PathRead;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

    let (_, mut properties) = sweep_fixture();
    properties.push(test_property(6, selection_kind(53)));
    let source = test_feature(20, 16, &[(0, 0), (1, 2), (2, 1), (11, 6), (15, 4)]);
    let (feature, losses) = project_one_feature(
        |ctx, ir, _, index, selections, losses| project(ctx, ir, index, selections, losses),
        "Sweep",
        source,
        properties,
        |inventory| {
            let sketch = mint::<SketchId>("inventor:design:sketch#synthetic");
            let curve = mint::<SketchEntityId>("inventor:design:sketch-entity#synthetic");
            let profile_record = property_at(&inventory.properties, 3).expect("profile record");
            let path_record = property_at(&inventory.properties, 2).expect("path record");
            let rail_record = property_at(&inventory.properties, 6).expect("rail record");
            let mut resolved = std::collections::BTreeMap::new();
            resolved.insert(
                profile_record.id(),
                ResolvedSelection::Profile(ProfileRead::Entities {
                    sketch: sketch.clone(),
                    entities: vec![curve.clone()],
                }),
            );
            resolved.insert(
                path_record.id(),
                ResolvedSelection::Path(PathRead::Curves {
                    curves: vec![curve.clone()],
                }),
            );
            resolved.insert(
                rail_record.id(),
                ResolvedSelection::Path(PathRead::Curves {
                    curves: vec![curve.clone()],
                }),
            );
            resolved
        },
    );
    let FeatureOperation::Sweep(sweep) = &feature.definition.operation else {
        panic!("typed partial feature")
    };
    let SweepSection::Profile(profile) = &sweep.section else {
        panic!("profile section")
    };
    assert!(names_sketch_entities(profile));
    assert!(names_sketch_entities(&sweep.path));
    assert_eq!(sweep.guides.len(), 1);
    assert!(names_sketch_entities(&sweep.guides[0].path));
    let codes = losses
        .iter()
        .map(|note| note.code.local_code())
        .collect::<Vec<_>>();
    assert!(codes.contains(&"feature.sweep-definition-partial"));
    assert!(codes.contains(&"feature.sweep-guide-rail-effect-unresolved"));
    assert!(!codes.contains(&"feature.sweep-guide-rail-native"));
}
