// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::tests::section_features::{
    enumeration, family_node, list, lookup, names_sketch_entities, project_one_feature, prop_mut,
    property_at, reference, set_enum,
};
use crate::feature::tests::{test_feature, test_property};
use crate::feature::{PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use cadmpeg_ir::design::options::{BooleanOp, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks};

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

#[test]
fn sweep_admits_operands_as_unread_selections() {
    let (source, properties) = sweep_fixture();
    let partial = sweep_operands(&source, lookup(&properties)).expect("sweep operands");
    assert_eq!(partial.profile.identity.record_ordinal, 3);
    assert_eq!(partial.path.identity.record_ordinal, 2);
    assert!(partial.rail.is_none());
    assert_eq!(partial.boolean, Boolean::NewBody);
    let reads = std::collections::BTreeMap::new();
    let profile = profile_selection(partial.profile, &reads, SketchData::default())
        .expect("profile selection")
        .0;
    let path = path_selection(partial.path, &reads)
        .expect("path selection")
        .0;
    assert!(matches!(profile.picks, Picks::Unread));
    assert!(matches!(path.picks, Picks::Unread));
    assert!(profile.native.is_some() && path.native.is_some());
}

#[test]
fn sweep_operations_map_to_their_booleans() {
    let (source, mut properties) = sweep_fixture();
    set_enum(
        &mut properties,
        1,
        crate::feature::PmDcFeatureEnumFamily::PartOperation,
        5,
        2,
    );
    assert_eq!(
        sweep_operands(&source, lookup(&properties))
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
        3,
    );
    assert_eq!(
        sweep_operands(&source, lookup(&properties))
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
        4,
    );
    assert_eq!(
        sweep_operands(&source, lookup(&properties))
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
    assert!(sweep_operands(&source, lookup(&properties)).is_none());
}

#[test]
fn sweep_guide_rail_slot_is_retained() {
    let (_, properties) = sweep_fixture();
    let railed = test_feature(20, 16, &[(0, 0), (1, 2), (2, 1), (11, 5), (15, 4)]);
    let partial = sweep_operands(&railed, lookup(&properties)).expect("guide rail");
    assert_eq!(
        partial.rail.map(|record| record.identity.record_ordinal),
        Some(5)
    );
    // A rail slot that selects no zero-control profile selection refuses.
    let mut changed = properties;
    prop_mut(&mut changed, 5).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::ProfileSelection {
            entity_link: reference(52),
            value: 1,
        }
    });
    assert!(sweep_operands(&railed, lookup(&changed)).is_none());
}

#[test]
fn sweep_refuses_changed_slots_and_selections() {
    let (source, properties) = sweep_fixture();
    // A non-null slot outside the operand slots keeps the sweep native.
    let slotted = test_feature(20, 16, &[(0, 0), (1, 2), (2, 1), (6, 4), (15, 4)]);
    assert!(sweep_operands(&slotted, lookup(&properties)).is_none());
    // A short property vector keeps the sweep native.
    let short = test_feature(20, 15, &[(0, 0), (1, 2), (2, 1), (14, 4)]);
    assert!(sweep_operands(&short, lookup(&properties)).is_none());
    // A result collection without one body keeps the sweep native.
    let mut changed = properties;
    prop_mut(&mut changed, 4).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items: list(&[100, 101]),
        }
    });
    assert!(sweep_operands(&source, lookup(&changed)).is_none());
    // A boundary patch without a profile selection keeps the sweep native.
    let mut changed = sweep_fixture().1;
    prop_mut(&mut changed, 0).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::BoundaryPatch,
            items: list(&[]),
        }
    });
    assert!(sweep_operands(&source, lookup(&changed)).is_none());
    // A path slot that selects no zero-control profile selection refuses.
    let mut changed = sweep_fixture().1;
    prop_mut(&mut changed, 2).edit(|record| {
        record.kind = PmDcFeaturePropertyKind::ProfileSelection {
            entity_link: reference(50),
            value: 2,
        }
    });
    assert!(sweep_operands(&source, lookup(&changed)).is_none());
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
        other.id = cadmpeg_ir::design::ids::FeatureId::mint("inventor:design:feature#other")
            .expect("feature id");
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
        assert_eq!(
            losses
                .iter()
                .any(|note| note.message.contains("1 further section selection")),
            further
        );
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
    let (feature, losses) =
        project_one_feature(project, "Sweep", source, properties, |inventory| {
            let sketch = SketchId::mint("inventor:design:sketch#synthetic").expect("sketch");
            let curve =
                SketchEntityId::mint("inventor:design:sketch-entity#synthetic").expect("curve");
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
        });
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
