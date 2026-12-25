//! Axial hole-profile role tests.

use crate::test_support::design::point_entity;
use cadmpeg_test_support::edit;

use super::{native_history, profile_line};

use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;

use crate::resolved_features::hole_profile::{
    display_length, hole_sketch_construction, HoleHead, HoleProfile, HoleTip, ProfileSizes,
};
use crate::resolved_features::holes::{outlined_hole, ProfileGeometry};

const EPS_ANGLE: f64 = 1.0e-12;

fn raw_point_or_line(
    geometry: &crate::design_read::sketches::SketchGeometryKind,
) -> SketchGeometryDefinition {
    match geometry {
        SketchGeometryDefinition::Point { position } => SketchGeometryDefinition::Point {
            position: position.get(),
        },
        SketchGeometryDefinition::Line { start, end } => SketchGeometryDefinition::Line {
            start: start.get(),
            end: end.get(),
        },
        _ => panic!("axial profile fixtures contain only points and lines"),
    }
}

fn profiled_hole_construction(
    profile: &crate::records::Feature,
    sketch: &SketchId,
    entities: &[SketchEntity],
) -> Option<HoleProfile> {
    let mut geometry = ProfileGeometry::default();
    for entity in entities {
        if entity.sketch != *sketch || entity.construction {
            continue;
        }
        match *entity.geometry.definition() {
            SketchGeometryDefinition::Line { start, end } => geometry.lines.push((start, end)),
            SketchGeometryDefinition::Point { position } => geometry.points.push(position),
            _ => {}
        }
    }
    let sizes = ProfileSizes::of(profile, &display_length)?;
    outlined_hole(&sizes, &geometry).map(HoleProfile::values)
}

#[test]
fn axial_profile_uses_read_lengths_instead_of_unscaled_display_numbers() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (
            cadmpeg_core::nonblank_literal!("bore"),
            "<MOD-DIAM>0.415".into(),
        ),
        (cadmpeg_core::nonblank_literal!("depth"), "1.25".into()),
        (
            cadmpeg_core::nonblank_literal!("recess"),
            "<MOD-DIAM>0.625".into(),
        ),
        (
            cadmpeg_core::nonblank_literal!("recess_depth"),
            "0.5".into(),
        ),
    ]
    .into_iter()
    .collect();
    let point = |u, v| cadmpeg_ir::units::FinitePoint2::new(Point2::new(u, v)).unwrap();
    let geometry = ProfileGeometry {
        lines: vec![
            (point(0.0, 7.9375), point(-12.7, 7.9375)),
            (point(-12.7, 7.9375), point(-12.7, 5.2705)),
            (point(-12.7, 5.2705), point(-31.75, 5.2705)),
        ],
        points: Vec::new(),
    };
    let lengths = |name: &str, _: &str| {
        let mm = match name {
            "bore" => 10.541,
            "depth" => 31.75,
            "recess" => 15.875,
            "recess_depth" => 12.7,
            _ => return None,
        };
        cadmpeg_ir::scalar::PositiveLength::new(mm)
    };
    let sizes = ProfileSizes::of(&profile, &lengths).unwrap();
    let hole = outlined_hole(&sizes, &geometry).unwrap();
    assert_eq!(hole.depth, None);
    assert_eq!(hole.diameter.name, Some("bore"));
    assert!(
        matches!(hole.head, HoleHead::Counterbore { diameter, depth }
        if diameter.name == Some("recess") && depth.name == Some("recess_depth"))
    );
    assert!(ProfileSizes::of(&profile, &|_, _| None).is_none());
}

#[test]
fn axial_profile_resolves_counterbore_roles() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "118°".into()),
        (cadmpeg_core::nonblank_literal!("b"), "5.7".into()),
        (cadmpeg_core::nonblank_literal!("c"), "<MOD-DIAM>10".into()),
        (cadmpeg_core::nonblank_literal!("d"), "15".into()),
        (cadmpeg_core::nonblank_literal!("e"), "<MOD-DIAM>5.5".into()),
    ]
    .into_iter()
    .collect();
    profile.content = ["a", "b", "c", "d", "e"]
        .into_iter()
        .map(|name| crate::records::FeatureContent::Dimension(name.into()))
        .collect();
    profile
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("display"), "101.6".into());
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let drill_length = 2.75 / (118_f64.to_radians() / 2.0).tan();
    let entities = [
        profile_line(&sketch, 0, Point2::new(0.0, 5.0), Point2::new(-5.7, 5.0)),
        profile_line(&sketch, 1, Point2::new(-5.7, 5.0), Point2::new(-5.7, 2.75)),
        profile_line(
            &sketch,
            2,
            Point2::new(-5.7, 2.75),
            Point2::new(-15.0, 2.75),
        ),
        profile_line(
            &sketch,
            3,
            Point2::new(-15.0, 2.75),
            Point2::new(-15.0 - drill_length, 0.0),
        ),
    ];

    let construction =
        profiled_hole_construction(&profile, &sketch, &entities).expect("exact profile");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(5.5).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(15.0).unwrap())
    );
    assert!(matches!(
        (construction.head, construction.tip),
        (
            HoleHead::Counterbore {
                diameter: actual_diameter,
                depth: actual_depth,
            },
            Some(HoleTip::Point(angle)),
        ) if ((angle.get() - 118_f64.to_radians()).abs() < EPS_ANGLE) && actual_diameter.get() == 10.0 && actual_depth.get() == 5.7
    ));

    let mut translated_entities = entities.clone();
    for entity in &mut translated_entities {
        edit::replace(&mut entity.geometry, |previous| {
            let mut definition = raw_point_or_line(previous.definition());
            {
                let definition: &mut crate::design_read::sketches::SketchGeometryDefinition =
                    &mut definition;

                let SketchGeometryDefinition::Line { start, end } = definition else {
                    panic!("unexpected branch");
                };
                start.u += 42.0;
                start.v -= 17.0;
                end.u += 42.0;
                end.v -= 17.0;
            };
            definition.try_into()
        })
        .unwrap();
    }
    let translated = profiled_hole_construction(&profile, &sketch, &translated_entities)
        .expect("translated exact profile");
    assert_eq!(translated.diameter, construction.diameter);
    assert_eq!(translated.depth, construction.depth);
    assert_eq!(translated.head, construction.head);
    assert_eq!(translated.tip, construction.tip);
    assert_eq!(translated.taper, construction.taper);

    let mut independently_translated_entities = entities.clone();
    for (ordinal, entity) in independently_translated_entities.iter_mut().enumerate() {
        edit::replace(&mut entity.geometry, |previous| {
            let mut definition = raw_point_or_line(previous.definition());
            {
                let definition: &mut crate::design_read::sketches::SketchGeometryDefinition =
                    &mut definition;

                let SketchGeometryDefinition::Line { start, end } = definition else {
                    panic!("unexpected branch");
                };
                let offset = cadmpeg_core::convert::f64_from_index(ordinal + 1)
                    .expect("ordinal is exact in f64")
                    * 100.0;
                start.u += offset;
                start.v -= offset;
                end.u += offset;
                end.v -= offset;
            };
            definition.try_into()
        })
        .unwrap();
    }
    assert!(
        profiled_hole_construction(&profile, &sketch, &independently_translated_entities).is_none()
    );

    profile
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("a"), "180°".into());
    let construction =
        profiled_hole_construction(&profile, &sketch, &entities[..3]).expect("flat-bottom profile");
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(15.0).unwrap())
    );
    assert_eq!(
        construction.head,
        HoleHead::Counterbore {
            diameter: cadmpeg_ir::scalar::PositiveLength::new(10.0).unwrap(),
            depth: cadmpeg_ir::scalar::PositiveLength::new(5.7).unwrap(),
        }
    );
    assert_eq!(construction.tip, Some(HoleTip::Flat));
}

#[test]
fn axial_profile_resolves_counterdrill_roles() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "<MOD-DIAM>2.9".into()),
        (cadmpeg_core::nonblank_literal!("b"), "15".into()),
        (cadmpeg_core::nonblank_literal!("c"), "<MOD-DIAM>5.5".into()),
        (cadmpeg_core::nonblank_literal!("d"), "2.9".into()),
        (
            cadmpeg_core::nonblank_literal!("e"),
            "<MOD-DIAM>5.55".into(),
        ),
        (cadmpeg_core::nonblank_literal!("f"), "90°".into()),
    ]
    .into_iter()
    .collect();
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let profile_point = |ordinal: usize, position| {
        point_entity(
            format!("synthetic:test:id#profile-point-{ordinal}"),
            &sketch,
            position,
        )
    };
    let entities = [
        profile_point(0, Point2::new(0.0, 2.775)),
        profile_point(1, Point2::new(-0.025, 2.75)),
        profile_line(
            &sketch,
            2,
            Point2::new(-0.025, 2.75),
            Point2::new(-2.9, 2.75),
        ),
        profile_point(3, Point2::new(-2.9, 2.75)),
        profile_point(4, Point2::new(-2.9, 1.45)),
        profile_line(
            &sketch,
            5,
            Point2::new(-2.9, 1.45),
            Point2::new(-15.0, 1.45),
        ),
    ];

    let construction =
        profiled_hole_construction(&profile, &sketch, &entities).expect("exact profile");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(2.9).unwrap()
    );
    assert_eq!(construction.depth, None);
    assert_eq!(
        construction.head,
        HoleHead::Counterdrill {
            diameter: cadmpeg_ir::scalar::PositiveLength::new(5.5).unwrap(),
            entry_diameter: cadmpeg_ir::scalar::PositiveLength::new(5.55).unwrap(),
            depth: cadmpeg_ir::scalar::PositiveLength::new(2.9).unwrap(),
            angle: cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        }
    );

    let mut translated = entities.clone();
    for entity in &mut translated {
        edit::replace(&mut entity.geometry, |previous| {
            let mut definition = raw_point_or_line(previous.definition());
            {
                let definition: &mut crate::design_read::sketches::SketchGeometryDefinition =
                    &mut definition;
                match definition {
                    SketchGeometryDefinition::Point { position } => {
                        position.u -= 11.0;
                        position.v += 7.0;
                    }
                    SketchGeometryDefinition::Line { start, end } => {
                        start.u -= 11.0;
                        start.v += 7.0;
                        end.u -= 11.0;
                        end.v += 7.0;
                    }
                    _ => panic!("unexpected branch"),
                }
            };
            definition.try_into()
        })
        .unwrap();
    }
    assert_eq!(
        profiled_hole_construction(&profile, &sketch, &translated)
            .expect("translated exact profile")
            .head,
        construction.head
    );

    assert!(profiled_hole_construction(&profile, &sketch, &entities[..5]).is_none());
}

#[test]
fn single_diameter_axial_profile_resolves_flat_and_drilled_holes() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (
            cadmpeg_core::nonblank_literal!("diameter"),
            "<MOD-DIAM>14.5".into(),
        ),
        (cadmpeg_core::nonblank_literal!("depth"), "15".into()),
    ]
    .into_iter()
    .collect();
    let flat = hole_sketch_construction(&profile).expect("exact flat profile");
    assert_eq!(
        flat.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(14.5).unwrap()
    );
    assert_eq!(
        flat.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(15.0).unwrap())
    );
    assert_eq!(flat.head, HoleHead::Plain);
    assert_eq!(flat.tip, Some(HoleTip::Flat));
    assert_eq!(flat.taper, None);
    profile
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("point"), "118°".into());
    let drilled = hole_sketch_construction(&profile).expect("exact drilled profile");
    assert!(matches!(
        (drilled.head, drilled.tip),
        (HoleHead::Plain, Some(HoleTip::Point(angle))) if (angle.get() - 118_f64.to_radians()).abs() < EPS_ANGLE
    ));
    assert_eq!(
        drilled.tip,
        Some(HoleTip::Point(
            cadmpeg_ir::scalar::InteriorAngle::new(118_f64.to_radians()).unwrap()
        ))
    );
}

/// A profile can show one size with several dimensions, of which none then names it. A radius of
/// the profile is no size of the hole.
#[test]
fn a_profile_that_shows_a_size_twice_draws_the_hole_that_one_dimension_draws() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "<MOD-DIAM>5".into()),
        (cadmpeg_core::nonblank_literal!("b"), "9".into()),
        (cadmpeg_core::nonblank_literal!("c"), "<MOD-DIAM>5".into()),
        (cadmpeg_core::nonblank_literal!("d"), "9".into()),
        (cadmpeg_core::nonblank_literal!("e"), "<MOD-RHO>0.5".into()),
        (cadmpeg_core::nonblank_literal!("f"), "118°".into()),
    ]
    .into_iter()
    .collect();
    let sizes = ProfileSizes::of(&profile, &display_length).unwrap();
    let hole = sizes.drawn_hole().expect("a drilled hole");
    assert_eq!((hole.diameter.get(), hole.diameter.name), (5.0, None));
    let depth = hole.depth.unwrap();
    assert_eq!((depth.get(), depth.name), (9.0, None));
    assert!(matches!(hole.tip, Some(HoleTip::Point(angle)) if angle.name == Some("f")));
}

/// A plain sign marks a dimension as a tag does, and a fit or a comment is no part of its size.
#[test]
fn a_profile_reads_the_mark_and_the_number_of_each_dimension_text() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "\u{2300}5 H7".into()),
        (cadmpeg_core::nonblank_literal!("b"), "9 (REF)".into()),
        (cadmpeg_core::nonblank_literal!("c"), "R0.5".into()),
    ]
    .into_iter()
    .collect();
    let hole = hole_sketch_construction(&profile).expect("a drilled hole");
    assert_eq!(hole.diameter.get(), 5.0);
    assert_eq!(
        hole.depth.map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(9.0)
    );
    assert_eq!(hole.tip, Some(HoleTip::Flat));
}

/// The first native feature, with an entry diameter `12.2`, a terminal
/// diameter `13.66623` and a depth `42`.
fn tapered_hole_feature() -> crate::records::Feature {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (
            cadmpeg_core::nonblank_literal!("entry"),
            "<MOD-DIAM>12.2".into(),
        ),
        (
            cadmpeg_core::nonblank_literal!("terminal"),
            "<MOD-DIAM>13.66623".into(),
        ),
        (cadmpeg_core::nonblank_literal!("depth"), "42".into()),
    ]
    .into_iter()
    .collect();
    profile
}

/// Asserts the plain, flat-tipped hole of diameter `12.2` and depth `42`
/// whose wall goes from `entry_radius` to `terminal_radius`.
#[track_caller]
fn assert_tapered_hole(
    construction: &crate::resolved_features::hole_profile::HoleProfile,
    entry_radius: f64,
    terminal_radius: f64,
) {
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(12.2).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(42.0).unwrap())
    );
    assert_eq!(construction.head, HoleHead::Plain);
    assert_eq!(construction.tip, Some(HoleTip::Flat));
    let wall = construction.taper.expect("wall angle").get();
    assert!((wall - ((entry_radius - terminal_radius) / 42.0_f64).atan()).abs() < EPS_ANGLE);
}

#[test]
fn closed_tapered_axial_profile_resolves_conical_hole() {
    let profile = tapered_hole_feature();
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let entry_radius = 6.1;
    let terminal_radius = 6.833_115;
    let terminal_geometry_radius = 6.833_112_73;
    let entities = [
        profile_line(
            &sketch,
            0,
            Point2::new(0.0, 0.0),
            Point2::new(0.0, entry_radius),
        ),
        profile_line(
            &sketch,
            1,
            Point2::new(0.0, entry_radius),
            Point2::new(-42.0, terminal_geometry_radius),
        ),
        profile_line(
            &sketch,
            2,
            Point2::new(-42.0, terminal_geometry_radius),
            Point2::new(-42.0, 0.0),
        ),
        profile_line(&sketch, 3, Point2::new(-42.0, 0.0), Point2::new(0.0, 0.0)),
    ];

    let construction =
        profiled_hole_construction(&profile, &sketch, &entities).expect("exact taper");
    assert_tapered_hole(&construction, entry_radius, terminal_radius);
}

#[test]
fn tapered_profile_reconstructs_missing_edges_from_endpoint_points() {
    let profile = tapered_hole_feature();
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let point = |ordinal: usize, position| {
        point_entity(
            format!("synthetic:test:id#profile-point-{ordinal}"),
            &sketch,
            position,
        )
    };
    let entities = [
        point(0, Point2::new(0.0, 0.0)),
        point(1, Point2::new(-42.0, 0.0)),
        point(2, Point2::new(-42.0, 6.833_112_73)),
        point(3, Point2::new(0.0, 6.1)),
        profile_line(&sketch, 0, Point2::new(0.0, 0.0), Point2::new(-42.0, 0.0)),
        profile_line(
            &sketch,
            1,
            Point2::new(-42.0, 0.0),
            Point2::new(-42.0, 6.833_112_73),
        ),
    ];

    let construction =
        profiled_hole_construction(&profile, &sketch, &entities).expect("endpoint proof");
    assert_tapered_hole(&construction, 6.1, 6.833_115);
}

/// Each size of a counterbored hole is the dimension that draws it, and no
/// dimension where two draw one value.
#[test]
fn axial_profile_names_the_dimension_of_each_role() {
    for (extra, recess) in [("6.2", Some("b")), ("5.7", None)] {
        let mut profile = native_history().features.remove(0);
        let dimensions = [
            ("a", "118°"),
            ("b", "5.7"),
            ("c", "<MOD-DIAM>10"),
            ("d", "15"),
            ("e", "<MOD-DIAM>5.5"),
        ];
        profile.content.clear();
        profile.parameters.clear();
        for (name, text) in dimensions.into_iter().chain([("a2", extra)]) {
            let listed = name != "a2" || recess.is_none();
            if listed {
                let content = crate::records::FeatureContent::Dimension(name.into());
                profile.content.push(content);
            }
            let name = cadmpeg_core::text::NonBlankString::new(name).unwrap();
            profile.parameters.insert(name, text.into());
        }
        let point = |u, v| cadmpeg_ir::units::FinitePoint2::new(Point2::new(u, v)).unwrap();
        let drill_length = 2.75 / (118_f64.to_radians() / 2.0).tan();
        let geometry = ProfileGeometry {
            lines: vec![
                (point(0.0, 5.0), point(-5.7, 5.0)),
                (point(-5.7, 5.0), point(-5.7, 2.75)),
                (point(-5.7, 2.75), point(-15.0, 2.75)),
                (point(-15.0, 2.75), point(-15.0 - drill_length, 0.0)),
            ],
            points: Vec::new(),
        };
        let sizes = ProfileSizes::of(&profile, &display_length).unwrap();
        let hole = outlined_hole(&sizes, &geometry).expect("exact profile");
        assert_eq!(hole.diameter.name, Some("e"));
        assert_eq!(hole.depth.unwrap().name, Some("d"));
        let HoleHead::Counterbore { diameter, depth } = hole.head else {
            panic!("expected a counterbore");
        };
        assert_eq!((diameter.name, depth.name), (Some("c"), recess));
        let Some(HoleTip::Point(angle)) = hole.tip else {
            panic!("expected a drill point");
        };
        assert_eq!(angle.name, Some("a"));
    }
}

#[test]
fn axial_profile_resolves_countersink_and_drill_point_roles() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "120°".into()),
        (cadmpeg_core::nonblank_literal!("b"), "5".into()),
        (
            cadmpeg_core::nonblank_literal!("c"),
            "<MOD-DIAM>4.134".into(),
        ),
        (cadmpeg_core::nonblank_literal!("d"), "<MOD-DIAM>5".into()),
        (cadmpeg_core::nonblank_literal!("e"), "90°".into()),
    ]
    .into_iter()
    .collect();
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let point = |ordinal: usize, position| {
        point_entity(
            format!("synthetic:test:id#profile-point-{ordinal}"),
            &sketch,
            position,
        )
    };
    let entities = [
        point(0, Point2::new(0.0, 2.5)),
        point(1, Point2::new(-0.433, 2.067)),
        profile_line(
            &sketch,
            2,
            Point2::new(-0.433, 2.067),
            Point2::new(-5.0, 2.067),
        ),
        profile_line(
            &sketch,
            3,
            Point2::new(-5.0, 2.067),
            Point2::new(-6.193_383_012, 0.0),
        ),
    ];

    let construction =
        profiled_hole_construction(&profile, &sketch, &entities).expect("exact profile");
    assert_eq!(
        construction.diameter,
        cadmpeg_ir::scalar::PositiveLength::new(4.134).unwrap()
    );
    assert_eq!(
        construction.depth,
        Some(cadmpeg_ir::scalar::PositiveLength::new(5.0).unwrap())
    );
    assert!(matches!(
        construction.head,
        HoleHead::Countersink {
            diameter: actual_diameter,
            angle,
        } if ((angle.get() - 90_f64.to_radians()).abs() < EPS_ANGLE) && actual_diameter.get() == 5.0
    ));
    assert_eq!(
        construction.tip,
        Some(HoleTip::Point(
            cadmpeg_ir::scalar::InteriorAngle::new(120_f64.to_radians()).unwrap()
        ))
    );

    let mut translated_entities = entities.clone();
    for entity in &mut translated_entities {
        edit::replace(&mut entity.geometry, |previous| {
            let mut definition = raw_point_or_line(previous.definition());
            {
                let definition: &mut crate::design_read::sketches::SketchGeometryDefinition =
                    &mut definition;
                match definition {
                    SketchGeometryDefinition::Point { position } => {
                        position.u += 21.0;
                        position.v -= 33.0;
                    }
                    SketchGeometryDefinition::Line { start, end } => {
                        start.u += 21.0;
                        start.v -= 33.0;
                        end.u += 21.0;
                        end.v -= 33.0;
                    }
                    _ => panic!("unexpected branch"),
                }
            };
            definition.try_into()
        })
        .unwrap();
    }
    let translated = profiled_hole_construction(&profile, &sketch, &translated_entities)
        .expect("translated exact profile");
    assert_eq!(translated.diameter, construction.diameter);
    assert_eq!(translated.depth, construction.depth);
    assert_eq!(translated.head, construction.head);
    assert_eq!(translated.tip, construction.tip);

    let insufficient = [
        point(0, Point2::new(0.0, 2.5)),
        point(1, Point2::new(-0.433, 2.067)),
        point(2, Point2::new(-5.0, 2.067)),
        profile_line(
            &sketch,
            3,
            Point2::new(-5.0, 2.067),
            Point2::new(-6.193_383_012, 0.0),
        ),
    ];
    assert!(profiled_hole_construction(&profile, &sketch, &insufficient).is_none());
}

#[test]
fn axial_profile_resolves_open_countersink_with_optional_terminal_overrun() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "6".into()),
        (cadmpeg_core::nonblank_literal!("b"), "<MOD-DIAM>6.4".into()),
        (
            cadmpeg_core::nonblank_literal!("c"),
            "<MOD-DIAM>13.2".into(),
        ),
        (cadmpeg_core::nonblank_literal!("d"), "90°".into()),
    ]
    .into_iter()
    .collect();
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let entities = |terminal, mirror_wall: bool| {
        let wall_radius = if mirror_wall { -3.2 } else { 3.2 };
        [
            profile_line(&sketch, 0, Point2::new(0.0, 6.6), Point2::new(-3.4, 3.2)),
            profile_line(
                &sketch,
                1,
                Point2::new(-3.4, wall_radius),
                Point2::new(terminal, wall_radius),
            ),
        ]
    };

    for (terminal, mirror_wall) in [(-6.0, false), (-6.000_05, false), (-6.001, true)] {
        let exact_entities = entities(terminal, mirror_wall);
        let construction =
            profiled_hole_construction(&profile, &sketch, &exact_entities).expect("exact profile");
        assert_eq!(
            construction.diameter,
            cadmpeg_ir::scalar::PositiveLength::new(6.4).unwrap()
        );
        assert_eq!(construction.depth, None);
        assert_eq!(
            construction.head,
            HoleHead::Countersink {
                diameter: cadmpeg_ir::scalar::PositiveLength::new(13.2).unwrap(),
                angle: cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            }
        );
        assert_eq!(construction.tip, None);

        let mut translated_entities = exact_entities;
        for entity in &mut translated_entities {
            edit::replace(&mut entity.geometry, |previous| {
                let mut definition = raw_point_or_line(previous.definition());
                {
                    let definition: &mut crate::design_read::sketches::SketchGeometryDefinition =
                        &mut definition;

                    let SketchGeometryDefinition::Line { start, end } = definition else {
                        panic!("unexpected branch");
                    };
                    start.u += 20.0;
                    start.v += 30.0;
                    end.u += 20.0;
                    end.v += 30.0;
                };
                definition.try_into()
            })
            .unwrap();
        }
        assert_eq!(
            profiled_hole_construction(&profile, &sketch, &translated_entities)
                .expect("translated exact profile")
                .head,
            construction.head
        );
    }
    assert!(profiled_hole_construction(&profile, &sketch, &entities(-6.002, true)).is_none());

    let mut independently_translated = entities(-6.0, false);
    for (index, entity) in independently_translated.iter_mut().enumerate() {
        edit::replace(&mut entity.geometry, |previous| {
            let mut definition = raw_point_or_line(previous.definition());
            {
                let definition: &mut crate::design_read::sketches::SketchGeometryDefinition =
                    &mut definition;

                let SketchGeometryDefinition::Line { start, end } = definition else {
                    panic!("unexpected branch");
                };
                let offset = cadmpeg_core::convert::f64_from_index(index + 1)
                    .expect("index is exact in f64")
                    * 20.0;
                start.u += offset;
                start.v += offset;
                end.u += offset;
                end.v += offset;
            };
            definition.try_into()
        })
        .unwrap();
    }
    assert!(profiled_hole_construction(&profile, &sketch, &independently_translated).is_none());
}

#[test]
fn incomplete_axial_profile_does_not_assign_dimension_roles() {
    let mut profile = native_history().features.remove(0);
    profile.parameters = [
        (cadmpeg_core::nonblank_literal!("a"), "8.6".into()),
        (cadmpeg_core::nonblank_literal!("b"), "<MOD-DIAM>15".into()),
        (cadmpeg_core::nonblank_literal!("c"), "23".into()),
        (cadmpeg_core::nonblank_literal!("d"), "<MOD-DIAM>9".into()),
    ]
    .into_iter()
    .collect();
    let sketch = SketchId::mint("synthetic:test:id#profile").unwrap();
    let entities = [
        profile_line(&sketch, 0, Point2::new(0.0, 7.5), Point2::new(-8.6, 7.5)),
        profile_line(&sketch, 1, Point2::new(-8.6, 4.5), Point2::new(-23.0, 4.5)),
    ];

    assert!(profiled_hole_construction(&profile, &sketch, &entities).is_none());
}
