// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::scalar::SlopeAngle;

fn draft(hold: operation::DraftHold) -> operation::Operation {
    operation::Operation::Draft {
        faces: faces(),
        hold,
        pull: unit(0.0, 0.0, 1.0),
        angle: SlopeAngle::new(0.25).expect("angle"),
    }
}

fn work_plane() -> operation::PlaneTarget {
    operation::PlaneTarget {
        plane: operation::PlaneFrame {
            origin: point(0.0, 0.0, 5.0),
            normal: unit(0.0, 0.0, 1.0),
            u_axis: unit(1.0, 0.0, 0.0),
        },
        native: cadmpeg_core::nonblank_literal!("inventor:pmdc:work-plane#p"),
        source: operation::PlaneSource::WorkPlane,
    }
}

#[test]
fn a_draft_states_its_fixed_edges_or_its_neutral_plane() {
    for hold in [
        operation::DraftHold::Edges(edges(SELECTION)),
        operation::DraftHold::Plane(work_plane()),
    ] {
        let by_edges = matches!(hold, operation::DraftHold::Edges(_));
        let FeatureOperation::Draft(value) = admit(&draft(hold)) else {
            panic!("draft");
        };
        let [set] = value.sets.as_slice() else {
            panic!("one set");
        };
        assert!(set.faces.is_some());
        assert_eq!(set.fixed.is_some(), by_edges);
        assert_eq!(value.neutral.is_some(), !by_edges);
        assert_eq!(
            set.angle,
            Some(dressup_ops::DraftAngle::One(Dimension::Literal(
                SlopeAngle::new(0.25).expect("angle")
            )))
        );
        assert!(value.pull.is_some());
        assert!(value.parting.is_none());
        assert!(value.native_options.is_empty());
    }
}

#[test]
fn a_draft_that_holds_a_face_keeps_the_face_and_the_mode_as_options() {
    let (stated, reason) = marked(&draft(operation::DraftHold::Face {
        native: SELECTION.to_owned(),
    }));
    let FeatureOperation::Draft(value) = stated else {
        panic!("draft");
    };
    assert!(value.neutral.is_none() && value.parting.is_none());
    assert!(value.sets[0].fixed.is_none());
    let options: Vec<_> = value
        .native_options
        .iter()
        .map(|(name, option)| (name.as_str(), option.clone()))
        .collect();
    assert_eq!(
        options,
        [
            (
                "inventor:draft_mode",
                NativeOption::Integer(Dimension::Literal(3))
            ),
            (
                "inventor:held_face",
                NativeOption::Text(Dimension::Literal(
                    cadmpeg_core::text::NonBlankString::new(SELECTION).expect("name")
                ))
            ),
        ]
    );
    assert!(reason.is_some());
}

#[test]
fn a_boundary_patch_states_a_new_sheet_inside_its_profile() {
    let FeatureOperation::Patch(value) = admit(&operation::Operation::Patch {
        profile: native_profile(PROFILE_NAME),
    }) else {
        panic!("patch");
    };
    assert!(matches!(
        value.bounds,
        cadmpeg_ir::design::ops::surface::PatchBounds::Profile(_)
    ));
    assert_eq!(value.output.boolean, Some(Boolean::NewBody));
    assert_eq!(
        value.output.solid,
        Some(cadmpeg_ir::design::options::Solidify::Sheet)
    );
}
