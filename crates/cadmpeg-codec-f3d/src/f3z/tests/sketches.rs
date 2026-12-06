// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, SketchRelation};
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::zip_fixture::{
    f3d_with_generated_sketch_annotation_and_tolerance, SketchAnnotationCase,
};

#[test]
fn a_member_dimension_is_read_at_the_tolerance_of_the_member() {
    let member = |resabs| {
        f3d_with_generated_sketch_annotation_and_tolerance(SketchAnnotationCase::Residual, resabs)
    };
    let (wide, narrow) = (member(1e-6), member(1e-7));
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("wide.f3d", XREF_ROLE), ("narrow.f3d", XREF_ROLE)],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("wide.f3d", &wide),
            ("narrow.f3d", &narrow),
        ],
    );
    let decoded = EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(archive),
            &DecodeOptions::default(),
        )
        .unwrap(),
    );
    let dimensions = |member: &str| {
        decoded
            .ir()
            .design
            .sketch_constraints
            .iter()
            .filter(|constraint| {
                constraint
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .is_some_and(|record| {
                        record.contains(member) && record.contains(":design-dimension-")
                    })
            })
            .map(|constraint| &constraint.relation)
            .collect::<Vec<_>>()
    };
    let wide = dimensions("wide.f3d@");
    assert!(!wide.is_empty());
    assert!(wide.iter().all(|relation| matches!(
        relation,
        SketchRelation::Distance {
            along: Some(DistanceAxis::Horizontal),
            ..
        }
    )));
    let narrow = dimensions("narrow.f3d@");
    assert!(!narrow.is_empty());
    assert!(narrow
        .iter()
        .all(|relation| matches!(relation, SketchRelation::Native { .. })));
}
