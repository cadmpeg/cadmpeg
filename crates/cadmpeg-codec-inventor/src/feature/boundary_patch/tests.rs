// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::maps::ProfileRead;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::NO_OPERATIONS;
use crate::feature::tests::{
    reference, reference_list, segment, test_feature, test_header, test_label,
    test_projection_index, test_property,
};
use crate::feature::{PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily};
use crate::pmdc::PmDcReferenceList;
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::test_fixtures::parse;
use cadmpeg_test_support::ids::mint;

const SKETCH: u32 = 50;
const LINK: u32 = 51;

fn sketch() -> crate::sketch::PmDcSketch {
    Located::new(
        crate::sketch::PmDcSketchPayload {
            save_version_major: 16,
            header: test_header(),
            state: 0,
            count_value: 0,
            entities: PmDcReferenceList::new(8, None, Vec::new()).expect("entity list"),
            transform: reference(0),
            direction: reference(0),
            values: [0; 2],
            auxiliary: None,
        },
        RecordTypeId::try_from("114d8790d011f8d10008cabc0663dc09".to_owned()).expect("type"),
        segment(),
        SKETCH,
    )
}

/// The profile collection at 0, its one selection at 1, and the result
/// wrapper at 2.
fn properties() -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items: reference_list(&[2]),
            },
        ),
        test_property(
            1,
            PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: reference(LINK + 1),
                value: 0,
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::SurfaceBody { body: reference(9) },
        ),
    ]
}

/// The result wrappers and profile that a patch over `participants` reads.
fn read(source: &PmDcFeature, participants: &[u32]) -> Option<(Vec<String>, ProfileRead)> {
    let (sketch, properties) = (sketch(), properties());
    let (sketch_id, token) = (sketch.id(), segment());
    let label = test_label(0, 0, CLASS_ID, participants);
    let mut index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
    index
        .sketches
        .insert((token.as_str(), SKETCH), Some(&sketch));
    index.sketch_ids.insert(
        sketch_id.as_str(),
        mint::<cadmpeg_ir::design::ids::SketchId>("inventor:test:sketch#1"),
    );
    index.entity_style_links.insert((token.as_str(), LINK));
    parse(&[], |ctx, _| {
        let result = project(ctx, source, &label, &index)?.expect("project the patch");
        let Some(Operation::Patch { profile }) = index.operations.borrow_mut().remove(&source.id())
        else {
            panic!("patch operation")
        };
        Some((
            result
                .bodies
                .iter()
                .map(|body| body.as_str().to_owned())
                .collect(),
            profile,
        ))
    })
}

#[test]
fn a_patch_over_a_sketch_profile_names_its_profile_and_its_sheet() {
    let source = test_feature(0, 6, &[(0, 0), (4, 2)]);
    let (bodies, profile) = read(&source, &[SKETCH + 1]).expect("sketch patch");
    let properties = properties();
    assert_eq!(bodies, [properties[2].id()]);
    let ProfileRead::Selection { sketch, names } = profile else {
        panic!("profile selection: {profile:?}")
    };
    assert_eq!(sketch.as_str(), "inventor:test:sketch#1");
    assert_eq!(names, [properties[1].id()]);
}

#[test]
fn a_patch_refuses_other_slots_and_a_label_without_one_sketch() {
    let source = test_feature(0, 6, &[(0, 0), (4, 2)]);
    assert!(read(&source, &[]).is_none());
    assert!(read(&source, &[SKETCH + 1, SKETCH + 2]).is_none());
    for (count, slots) in [
        (7, &[(0, 0), (4, 2)][..]),
        (6, &[(0, 0)][..]),
        (6, &[(4, 2)][..]),
        (6, &[(0, 0), (1, 1), (4, 2)][..]),
        // The result slot holds a collection.
        (6, &[(0, 0), (4, 0)][..]),
    ] {
        assert!(
            read(&test_feature(0, count, slots), &[SKETCH + 1]).is_none(),
            "{slots:?}"
        );
    }
}

#[test]
fn native_patches_share_one_note() {
    let source = test_feature(0, 6, &[]);
    let node = |kind: &str| {
        Node::new(
            &source.identity,
            source.id(),
            0,
            None,
            NodeKind::Feature(kind.to_owned()),
        )
        .expect("node")
    };
    let losses = |nodes: &[Node]| {
        native_losses(Nodes {
            nodes,
            operations: &NO_OPERATIONS,
        })
    };
    let note = losses(&[node(KIND), node(KIND), node("Stitch")]).expect("one note");
    assert_eq!(
        note.code.local_code(),
        "feature.boundary-patch-operands-native"
    );
    assert!(note.message.contains("2 Boundary Patch"), "{note:?}");
    assert!(losses(&[node("Stitch")]).is_none());
}
