// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_test_support::ids::mint;

#[test]
fn sketch_body_splits_project_their_curves_along_the_sketch_normal() {
    let curve =
        mint::<cadmpeg_ir::design::ids::SketchEntityId>("inventor:design:sketch-entity#line");
    let patch = "inventor:pmdc:selection#patch".to_owned();
    for (operation, expected) in [
        (
            operation::Operation::SplitBody {
                targets: body_name(SELECTION),
                tool: operation::SplitTool::Sketch {
                    native: patch.clone(),
                    curves: vec![curve.clone()],
                },
                extend: None,
            },
            Some(body_ops::Kept::All {
                form: Some(body_ops::PieceForm::Bodies),
            }),
        ),
        (
            operation::Operation::TrimAtSketch {
                targets: body_name(SELECTION),
                native: patch,
                curves: vec![curve.clone()],
                keep: operation::TrimSide::Unread,
            },
            None,
        ),
    ] {
        let FeatureOperation::Split(value) = admit(&operation) else {
            panic!("sketch split");
        };
        let body_ops::SplitMode::ByTools {
            tools:
                body_ops::SplitTool::Geometry {
                    tools,
                    extend: None,
                },
            method: Some(body_ops::SplitMethod::Project(direction)),
            kept,
            ..
        } = value.mode
        else {
            panic!("sketch split mode");
        };
        assert!(matches!(
            *direction,
            cadmpeg_ir::design::options::ProjectionDirection::SketchNormal
        ));
        assert!(matches!(
            tools.picks,
            cadmpeg_ir::design::selection::Picks::Named(members)
                if matches!(members.as_slice(), [pick] if pick.target == cadmpeg_ir::design::selection::PickTarget::SketchEntity(curve.clone()))
        ));
        assert_eq!(kept, expected);
    }
}

#[test]
fn surface_trim_states_the_side_of_its_surface_tool() {
    for (side, flag) in [
        (operation::TrimSide::Forward, false),
        (operation::TrimSide::Reverse, true),
    ] {
        let FeatureOperation::Split(value) = admit(&operation::Operation::Trim {
            targets: body_name(SELECTION),
            tools: body_name("inventor:pmdc:selection#tool"),
            keep: side,
        }) else {
            panic!("trim bodies");
        };
        let body_ops::SplitMode::ByTools { kept, .. } = value.mode else {
            panic!("tools");
        };
        assert_eq!(
            kept,
            Some(body_ops::Kept::Side {
                side: Dimension::Literal(flag)
            })
        );
    }
}
