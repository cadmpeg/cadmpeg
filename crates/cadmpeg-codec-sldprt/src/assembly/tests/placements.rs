// SPDX-License-Identifier: Apache-2.0

use super::{charges, ctx, occurrence, placed, project_of, reference, tree, IDENTITY, ROTATED};
use crate::assembly::{placement, project};

#[test]
fn a_placement_is_the_transposed_rotation_and_a_translation_in_millimetres() {
    let rows = placement(ROTATED).expect("placement").affine_rows();
    assert_eq!(
        rows,
        [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ]
    );
    let projection = project(&ctx(), &tree()).expect("project");
    let nested = occurrence(&projection, "sldprt:assembly:occurrence#14");
    assert_eq!(
        nested.transform.unwrap().affine_rows(),
        [
            [1.0, 0.0, 0.0, 3.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ],
        "a child's placement is relative to the assembly that contains it"
    );
}

#[test]
fn a_placement_with_a_projective_column_or_a_bad_count_is_refused() {
    assert!(placement("1 0 0 0.5 0 1 0 0 0 0 1 0 0 0 0 1").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 2").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1 0").is_none());
    assert!(placement("1 0 0 0 0 1 0 0 0 0 1 0 NaN 0 0 1").is_none());
}

#[test]
fn a_placement_that_shears_or_scales_unequally_or_has_no_volume_is_refused() {
    let sheared = "1 0 0 0 0.1 1 0 0 0 0 1 0 0 0 0 1";
    let stretched = "2 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";
    let zero = "0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1";
    for stored in [sheared, stretched, zero] {
        assert!(placement(stored).is_none(), "{stored}");
        let projection = project_of(&reference("4", "8", stored), "");
        let id = "sldprt:assembly:occurrence#4";
        assert!(!placed(&projection, id), "{stored}");
        assert_eq!(charges(&projection, id).len(), 1, "{stored}");
    }
}

#[test]
fn a_mirrored_placement_is_kept() {
    let mirrored = "-1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1";
    let projection = project_of(&reference("4", "8", mirrored), "");
    assert_eq!(
        occurrence(&projection, "sldprt:assembly:occurrence#4")
            .transform
            .unwrap()
            .affine_rows(),
        [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0]
        ]
    );
    assert!(charges(&projection, "sldprt:assembly:occurrence#4").is_empty());
}

#[test]
fn an_instance_without_a_valid_placement_is_given_up_by_its_occurrence_id() {
    let references = [
        reference("4", "8", IDENTITY),
        reference("5", "8", "1 0 0"),
        reference("6", "99", IDENTITY),
        r#"<swReference id="9" swName="Pin" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1"/>"#
            .to_owned(),
    ]
    .concat();
    let projection = project_of(&references, "");
    assert!(placed(&projection, "sldprt:assembly:occurrence#4"));
    assert!(charges(&projection, "sldprt:assembly:occurrence#4").is_empty());
    for id in [
        "sldprt:assembly:occurrence#5",
        "sldprt:assembly:occurrence#6",
        "sldprt:assembly:occurrence#9",
    ] {
        assert!(!placed(&projection, id), "{id} is placed");
        assert_eq!(charges(&projection, id).len(), 1, "{id}");
    }
}
