// SPDX-License-Identifier: Apache-2.0
//! What the direction reference of a linear pattern names.

use super::*;
use cadmpeg_ir::design::names::NameKind;

#[test]
fn a_linear_direction_follows_the_normal_of_the_face_that_its_reference_names() {
    for (source, known) in [(8, true), (999, false)] {
        let point = |x: f64| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap();
        let stored = Stored {
            directions: [
                Some(WalkedEntity::Face(vec![40, source, 3, 0, 1, 0, 0])),
                None,
            ],
            ..directed(vec![along_x(
                Some(false),
                Some((point(0.0), point(1000.0))),
            )])
        };
        let dimensions = [("D1", "6"), ("D3", "10")];
        pattern("moLPattern_c", &dimensions, stored, |pattern, _, _| {
            let PatternLayout::Linear(layout) = &pattern.layout else {
                panic!("the layout is linear");
            };
            let direction = &layout.first.direction;
            assert!(direction.resolved.is_some());
            let [input] = &direction.inputs[..] else {
                panic!("the direction has one input");
            };
            assert_eq!(
                input.role.as_ref().map(|role| role.relation.clone()),
                Some(Relation::Parallel)
            );
            let picks = match &input.reference {
                Some(InputReference::Picks(selection)) => Some(&selection.picks),
                _ => None,
            };
            let face = picks.is_some_and(|picks| {
                matches!(picks, Picks::Named(picks)
                    if matches!(picks.as_slice()[0].target, PickTarget::Entity(_)))
            });
            assert_eq!(face, known);
        });
    }
}

#[test]
fn a_linear_direction_follows_the_normal_of_the_plane_that_its_reference_names() {
    for plane_source in [true, false] {
        let point = |x: f64| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap();
        let stored = Stored {
            plane_source,
            directions: [Some(WalkedEntity::Datum(8)), None],
            ..directed(vec![along_x(
                Some(false),
                Some((point(0.0), point(1000.0))),
            )])
        };
        let dimensions = [("D1", "6"), ("D3", "10")];
        pattern("moLPattern_c", &dimensions, stored, |pattern, _, _| {
            let PatternLayout::Linear(layout) = &pattern.layout else {
                panic!("the layout is linear");
            };
            let [input] = &layout.first.direction.inputs[..] else {
                panic!("the direction has one input");
            };
            let plane = matches!(&input.reference, Some(InputReference::Picks(selection))
                if matches!(&selection.picks, Picks::Named(picks)
                    if matches!(picks.as_slice()[0].target, PickTarget::Datum { .. })));
            assert_eq!(plane, plane_source);
        });
    }
}

/// The reference can name the temporary axis of an earlier feature.
#[test]
fn a_linear_direction_follows_the_axis_of_the_feature_that_its_reference_names() {
    for (source, known) in [(8, true), (999, false)] {
        let point = |x: f64| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap();
        let stored = Stored {
            directions: [Some(WalkedEntity::Axis(source)), None],
            ..directed(vec![along_x(
                Some(false),
                Some((point(0.0), point(1000.0))),
            )])
        };
        let dimensions = [("D1", "6"), ("D3", "10")];
        pattern("moLPattern_c", &dimensions, stored, |pattern, _, _| {
            let PatternLayout::Linear(layout) = &pattern.layout else {
                panic!("the layout is linear");
            };
            let [input] = &layout.first.direction.inputs[..] else {
                panic!("the direction has one input");
            };
            let axis = matches!(&input.reference, Some(InputReference::Picks(selection))
                if matches!(&selection.picks, Picks::Named(picks)
                    if matches!(&picks.as_slice()[0].target, PickTarget::Entity(name)
                        if name.kind() == Some(NameKind::Curve))));
            assert_eq!(axis, known);
        });
    }
}

/// The dimension that holds a whole number is the count and the one that holds a length the
/// spacing.
#[test]
fn a_linear_pattern_takes_dimensions_with_names_of_their_own_by_their_kinds() {
    for (dimensions, read) in [
        (vec![("Threads", "6"), ("Advance", "10mm")], true),
        (vec![("Threads", "6")], false),
        (
            vec![("Threads", "6"), ("Advance", "10mm"), ("Lead", "2mm")],
            false,
        ),
    ] {
        let stored = directed(vec![along_x(Some(false), None)]);
        pattern(
            "moLPattern_c",
            &dimensions,
            stored,
            |pattern, _, parameter| {
                let PatternLayout::Linear(layout) = &pattern.layout else {
                    panic!("the layout is linear");
                };
                let Spacing::Pitch { count, pitch } = &layout.first.run.spacing else {
                    panic!("the run has a pitch");
                };
                let bound = count == &Some(Dimension::Parameter(parameter("Threads")))
                    && dimensions.len() > 1
                    && pitch == &Some(Dimension::Parameter(parameter("Advance")));
                assert_eq!(bound, read);
            },
        );
    }
}
