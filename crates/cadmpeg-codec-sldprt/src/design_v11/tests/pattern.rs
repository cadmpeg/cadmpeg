// SPDX-License-Identifier: Apache-2.0

use crate::test_support::design;
use crate::test_support::history::{authored_temporary_axis, component_face};
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionKind, CurveValue, InputReference,
    PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{LinearRun, PatternLayout, RunSides, Spacing};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::{
    assert_no_design_findings, objects, part_with_history, timeline_feature, typed_timeline_with,
};
use crate::carchive::reader::{PatternBodyCarrier, PatternBodyEnd, WalkedEntity, WalkedMirror};
use crate::carchive::PatternSeeds as SeedList;
use crate::loss::SldprtLossCode;
use crate::records::FeatureInputSurfaceSelection;
use crate::resolved_features::axes::TypedRun;
use crate::resolved_features::patterns::{PatternDirection, PatternOperands};
use crate::resolved_features::walked_patterns::WalkedPatterns;

mod axis_reference;
mod body_list;
mod direction_reference;
mod sketch_lines;

/// An operand of a pattern that names a seed.
#[derive(Clone, Copy, PartialEq)]
enum SeedOperand {
    /// The generated-surface identities of a circular pattern.
    Identities,
    /// The copy identities of a linear or mirror pattern.
    Copies,
}

/// What the objects of a pattern store, besides what its record states.
#[derive(Default)]
struct Stored<'a> {
    property_seeds: Option<&'a str>,
    /// Which operand of the pattern names the sketch as its seed.
    operand_seed: Option<SeedOperand>,
    operands: PatternOperands<'a>,
    /// The names of its seed list.
    seeds: Vec<Option<&'a str>>,
    /// The tail of its axis: a length, a point in metres and a direction.
    axis: Option<[f64; 7]>,
    /// Whether its axis reference is an `moLineRef_w`.
    axis_line: bool,
    plane_source: bool,
    body_sources: Option<(usize, usize)>,
    body_carrier: Option<PatternBodyCarrier>,
    axis_reference: Option<usize>,
    /// What the axis reference names.
    axis_entity: Option<WalkedEntity>,
    /// What its direction references name.
    directions: [Option<WalkedEntity>; 2],
    /// One face the pattern's object stores.
    face: bool,
    /// The reverse flags that the walk reads.
    reverse: Option<[bool; 2]>,
    /// What the plane reference of a body mirror names.
    mirror: Option<WalkedEntity>,
    /// The sketch lines that its references hold.
    lines: Vec<[f64; 7]>,
    /// The numbers of the features whose bodies its body list names.
    bodies: Vec<u32>,
}

/// The pattern of a part whose sketch `Sketch1` precedes it, with the
/// feature of the sketch, the pattern's parameters and its losses.
fn pattern(
    class: &str,
    dimensions: &[(&str, &str)],
    stored: Stored<'_>,
    check: impl FnOnce(&Pattern, &FeatureId, &dyn Fn(&str) -> ParameterId),
) {
    let dimensions = dimensions
        .iter()
        .map(|(name, text)| [r#"<Dimension Name=""#, name, r#"">"#, text, "</Dimension>"].concat())
        .collect::<String>();
    let property = stored
        .property_seeds
        .map(|value| format!(r#" Seeds="{value}""#))
        .unwrap_or_default();
    let history = [
        r#"<Keywords Name="Part"><"#,
        if stored.plane_source {
            "Plane"
        } else {
            "Sketch"
        },
        r#" Name="Sketch1" id="8"/><Feature Name="Pattern1" id="30""#,
        &property,
        ">",
        &dimensions,
        "</Feature></Keywords>",
    ]
    .concat();
    let ir = part_with_history(
        history.as_bytes(),
        &[
            (
                if stored.plane_source {
                    "moRefPlane_c"
                } else {
                    "moProfileFeature_c"
                },
                "Sketch1",
                8,
            ),
            (class, "Pattern1", 30),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let face = stored.face;
    let mut native = native;
    if face {
        let feature_ref = native.feature_histories[0].features[1].id.clone();
        native.feature_input_lanes[0]
            .surface_selections
            .push(FeatureInputSurfaceSelection {
                producer_feature_refs: Vec::new(),
                terminal_feature_ref: None,
                ..component_face(&feature_ref, String::new(), 1, [1])
            });
    }
    let list = SeedList {
        at: 40,
        pattern: Some("Pattern1".into()),
        seeds: stored
            .seeds
            .iter()
            .map(|seed| seed.map(str::to_owned))
            .collect(),
        parameters: Vec::new(),
        axis: stored.axis.map(|tail| (tail, 0)),
        body_sources: stored.body_sources,
        body_carrier: stored.body_carrier,
        axis_line: stored.axis_line,
        axis_reference: stored.axis_reference,
        axis_entity: stored.axis_entity.clone(),
        directions: stored.directions.clone(),
        mirror_plane: None,
        reverse: stored.reverse,
        other_sources: false,
    };
    let walked = WalkedPatterns::from([(native.feature_input_lanes[0].id.clone(), vec![list])]);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.patterns = &walked;
    let lane = &native.feature_input_lanes[0];
    let mut exact = sketch_lines::exact(lane, &stored.lines);
    body_list::insert(&mut exact, lane, &stored.bodies);
    let mirrors = stored.mirror.iter().map(|plane| WalkedMirror {
        name: "Pattern1".into(),
        plane: plane.clone(),
    });
    exact.insert_mirrors(&lane.id, mirrors.collect());
    objects.witnessed.exact_profiles = &exact;
    let record = &native.feature_histories[0].features[1];
    let mut operands = stored.operands;
    if stored.plane_source {
        operands
            .plane_sources
            .push(&native.feature_histories[0].features[0]);
    }
    let seed = &native.feature_histories[0].features[0];
    match stored.operand_seed {
        Some(SeedOperand::Identities) => operands.seeds.push(seed),
        Some(SeedOperand::Copies) => operands.copied_seeds.push(seed),
        None => {}
    }
    objects.patterns.insert(record.id.clone(), operands);
    let (timeline, entries, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Pattern1");
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern")
    };
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(typed.operations.iter().any(|note| note.code
        == SldprtLossCode::DesignOperandUnread.kind()
        && note.message.contains(feature.id.as_str())));
    if class != "moMirrorSolid_c"
        && stored.seeds.is_empty()
        && stored.operand_seed.is_none()
        && stored.property_seeds.is_none()
        && stored.body_sources.is_none()
    {
        assert!(typed.operations.iter().any(|note| note.code
            == SldprtLossCode::DesignOperandUnread.kind()
            && note.message.contains("the seeds of a pattern")));
    }
    let unsided = matches!(&pattern.layout, PatternLayout::Linear(layout)
        if [Some(&layout.first), layout.second.as_ref()].into_iter().flatten().any(|run|
            run.direction.resolved.is_some() && run.run.sides.is_none()));
    assert_eq!(
        super::noted(&typed.operations, SldprtLossCode::DesignOperandUnread).is_some_and(|note| {
            note.message
                .contains("the sense of a direction of a linear pattern")
        }),
        unsided
    );
    let noted = |code: SldprtLossCode| {
        typed
            .operations
            .iter()
            .any(|note| note.code == code.kind() && note.message.contains(feature.id.as_str()))
    };
    assert_eq!(
        noted(SldprtLossCode::DesignPatternSeedsFromCopies),
        stored.operand_seed == Some(SeedOperand::Copies)
            && stored.seeds.is_empty()
            && stored.property_seeds.is_none()
    );
    assert!(!noted(SldprtLossCode::DesignPatternSeedsPartlyNamed));
    assert!(!noted(SldprtLossCode::DesignPatternSeedsFromCopyFaces));
    let native = matches!(&pattern.seeds, PatternSeeds::Features { features, .. }
        if matches!(&features.picks, Picks::Named(picks)
            if picks.as_slice().iter().any(|pick| pick.target == PickTarget::Native { within: None })))
        || stored.body_sources.is_some() && !stored.bodies.contains(&8)
        || stored.axis_reference.is_some()
            && !(stored.plane_source && stored.axis_entity == Some(WalkedEntity::Datum(8)));
    // A stored face the pattern's object names by its native local identity
    // is one more pick named natively.
    assert_eq!(
        super::dressup::named_natively(feature, &typed),
        usize::from(native) + usize::from(face)
    );
    let parameter = |name: &str| entries.owned(&feature.id, name).unwrap().clone();
    let sketch = &timeline_feature(&timeline, "Sketch1").id;
    check(pattern, sketch, &parameter);
}

fn seeds(pattern: &Pattern) -> &OrderedSelection {
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("the pattern repeats features");
    };
    features
}

fn reference_unread<K: ConstructionKind>(construction: &Construction<K>) -> bool {
    matches!(&construction.inputs[..], [input]
        if matches!(&input.reference, Some(InputReference::Picks(selection))
            if selection.picks == Picks::Unread))
}

const AXIS: [f64; 7] = [0.0, 0.0, 0.005, 0.0, 0.0, 0.0, 1.0];

fn point(x: f64, y: f64, z: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, y, z)).unwrap()
}

/// The relation, the line and the sense of a construction whose one input is
/// a `Whole` relation to a built line.
fn built_line<K: ConstructionKind>(
    construction: &Construction<K>,
) -> (&Relation, &Construction<kinds::Curve>, Option<bool>) {
    let [input] = &construction.inputs[..] else {
        panic!("one input");
    };
    let Some(InputReference::Built(built)) = &input.reference else {
        panic!("a built reference");
    };
    let AnyConstruction::Curve(line) = &**built else {
        panic!("a built line");
    };
    let role = input.role.as_ref().expect("a role");
    assert_eq!(role.subject, Subject::Whole);
    (&role.relation, line, input.reversed)
}

#[test]
fn the_segment_of_an_axis_line_is_the_built_reference_of_a_circular_axis() {
    let stored = Stored {
        seeds: vec![Some("Sketch1")],
        axis: Some([0.01, 0.0, 0.005, 0.0, 0.0, 0.0, 1.0]),
        axis_line: true,
        axis_reference: Some(88),
        ..Stored::default()
    };
    let dimensions = [("D1", "6"), ("D3", "360°"), ("D9", "2mm")];
    pattern("moCirPattern_c", &dimensions, stored, |pattern, _, _| {
        let PatternLayout::Circular(layout) = &pattern.layout else {
            panic!("the layout is circular");
        };
        let (relation, line, reversed) = built_line(&layout.axis);
        assert_eq!(relation, &Relation::Coincident);
        assert_eq!(reversed, Some(false));
        assert_eq!(
            line.resolved,
            Some(CurveValue::Segment {
                start: point(0.0, 5.0, 0.0),
                end: point(0.0, 5.0, 10.0),
            })
        );
        let [input] = &line.inputs[..] else {
            panic!("the line has one input");
        };
        assert_eq!(
            input.role.as_ref().map(|role| &role.relation),
            Some(&Relation::Coincident)
        );
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("the line picks the axis reference");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("the pick is named");
        };
        assert!(picks
            .as_slice()
            .iter()
            .all(|picked| matches!(picked.target, PickTarget::Native { .. })
                && picked.native.is_some()));
        assert_eq!(
            layout.axis.resolved.as_ref().map(|axis| axis.origin),
            Some(point(0.0, 5.0, 0.0))
        );
    });
}

#[test]
fn a_full_turn_spreads_the_count_of_a_circular_pattern_over_the_turn() {
    let stored = Stored {
        seeds: vec![Some("Sketch1")],
        axis: Some(AXIS),
        ..Stored::default()
    };
    let dimensions = [("D1", "6"), ("D3", "360°")];
    pattern(
        "moCirPattern_c",
        &dimensions,
        stored,
        |pattern, sketch, parameter| {
            let Picks::Named(picks) = &seeds(pattern).picks else {
                panic!("the seeds are named");
            };
            assert!(matches!(picks.as_slice(),
            [pick] if pick.target == PickTarget::FeatureResult(sketch.clone())));
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("the layout is circular");
            };
            assert_eq!(
                layout.axis.resolved,
                Some(AxisValue {
                    origin: FinitePoint3::new(Point3::new(0.0, 5.0, 0.0)).unwrap(),
                    direction: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
                })
            );
            assert!(reference_unread(&layout.axis));
            assert_eq!(
                layout.angular.spacing,
                Spacing::Span {
                    count: Some(Dimension::Parameter(parameter("D1"))),
                    span: Some(Dimension::Parameter(parameter("D3"))),
                }
            );
            assert_eq!(pattern.instances, PatternInstances::Implicit(Vec::new()));
            assert!(pattern.native_options.is_empty());
        },
    );
}

#[test]
fn a_d2_angle_is_the_step_between_neighbours() {
    let dimensions = [("D1", "3"), ("D2", "45°")];
    pattern(
        "moCirPattern_c",
        &dimensions,
        Stored::default(),
        |pattern, _, parameter| {
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("the layout is circular");
            };
            assert_eq!(
                layout.angular.spacing,
                Spacing::Pitch {
                    count: Some(Dimension::Parameter(parameter("D1"))),
                    pitch: Some(Dimension::Parameter(parameter("D2"))),
                }
            );
            assert!(pattern.native_options.is_empty());
        },
    );
}

#[test]
fn an_angle_that_is_no_full_turn_keeps_the_spacing_and_its_dimensions_native() {
    let name = "D3";
    let dimensions = [("D1", "3"), (name, "45°")];
    pattern(
        "moCirPattern_c",
        &dimensions,
        Stored::default(),
        |pattern, _, parameter| {
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("the layout is circular");
            };
            assert_eq!(
                layout.angular.spacing,
                Spacing::Native(cadmpeg_core::nonblank_literal!("sldprt:circular_angle"))
            );
            let key = |name: &str| CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name).unwrap();
            assert_eq!(
                pattern.native_options,
                NativeOptions::from([
                    (
                        key("D1"),
                        NativeOption::Integer(Dimension::Parameter(parameter("D1")))
                    ),
                    (
                        key(name),
                        NativeOption::Angle(Dimension::Parameter(parameter(name)))
                    ),
                ])
            );
        },
    );
}

/// The second direction of a circular pattern turns against the first.
#[test]
fn a_circular_pattern_of_two_directions_has_a_reverse_arm() {
    let first = [("D1", "2"), ("D2", "15deg")];
    for (second, arms) in [(vec![("D4", "3"), ("D5", "20deg")], true), (vec![], false)] {
        let dimensions = [&first[..], &second].concat();
        pattern(
            "moCirPattern_c",
            &dimensions,
            Stored::default(),
            |pattern, _, id| {
                let PatternLayout::Circular(layout) = &pattern.layout else {
                    panic!("the layout is circular");
                };
                let arm = |number: &str, step: &str| Spacing::Pitch {
                    count: Some(Dimension::Parameter(id(number))),
                    pitch: Some(Dimension::Parameter(id(step))),
                };
                assert_eq!(layout.angular.spacing, arm("D1", "D2"));
                let reverse = arms.then(|| RunSides::Reverse(Box::new(arm("D4", "D5"))));
                assert_eq!(layout.angular.sides, reverse);
            },
        );
    }
}

/// A pattern of two directions can also hold the whole angle of each, the count times the step. A
/// dimension of another angle is none.
#[test]
fn a_circular_pattern_of_two_directions_keeps_its_whole_angles() {
    for (whole, kept) in [("60deg", 2), ("70deg", 1)] {
        let dimensions = [
            ("D1", "8"),
            ("D2", "45deg"),
            ("D3", "360deg"),
            ("D4", "3"),
            ("D5", "20deg"),
            ("D6", whole),
        ];
        pattern(
            "moCirPattern_c",
            &dimensions,
            Stored::default(),
            |pattern, _, id| {
                let options = &pattern.native_options;
                assert_eq!(options.len(), kept);
                let first = options.get(&cadmpeg_ir::codec_name!("sldprt:total_angle"));
                let held = Dimension::Parameter(id("D3"));
                assert_eq!(first, Some(&NativeOption::Angle(held)));
                let second = cadmpeg_ir::codec_name!("sldprt:second_total_angle");
                assert_eq!(options.contains_key(&second), kept == 2);
            },
        );
    }
}

#[test]
fn a_circular_pattern_with_no_objects_and_no_dimensions_keeps_its_operands_unread() {
    let stored = Stored::default();
    pattern("moCirPattern_c", &[], stored, |pattern, _, _| {
        assert_eq!(seeds(pattern).picks, Picks::Unread);
        let PatternLayout::Circular(layout) = &pattern.layout else {
            panic!("the layout is circular");
        };
        assert!(reference_unread(&layout.axis));
        assert_eq!(layout.axis.resolved, None);
        assert_eq!(
            layout.angular.spacing,
            Spacing::Native(cadmpeg_core::nonblank_literal!("sldprt:circular_angle"))
        );
        assert!(pattern.native_options.is_empty());
    });
}

fn x() -> UnitVector3 {
    UnitVector3::X_AXIS
}

fn runs(pattern: &Pattern) -> [Option<&LinearRun>; 2] {
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("the layout is linear");
    };
    [Some(&layout.first), layout.second.as_ref()]
}

#[track_caller]
fn one_run(pattern: &Pattern) -> &LinearRun {
    let [Some(first), None] = runs(pattern) else {
        panic!("the layout has one run");
    };
    first
}

#[track_caller]
fn two_runs(pattern: &Pattern) -> [&LinearRun; 2] {
    let [Some(first), Some(second)] = runs(pattern) else {
        panic!("the layout has two runs");
    };
    [first, second]
}

fn along_x(
    reversed: Option<bool>,
    segment: Option<(FinitePoint3, FinitePoint3)>,
) -> PatternDirection {
    PatternDirection {
        line: x(),
        reversed,
        segment,
    }
}

/// A pattern whose lanes store `directions`.
fn directed(directions: Vec<PatternDirection>) -> Stored<'static> {
    Stored {
        operands: PatternOperands {
            directions,
            ..PatternOperands::default()
        },
        ..Stored::default()
    }
}

/// Asserts that the one plane input of a mirror picks `datum` and that the
/// mirror leaves its instances implicit.
#[track_caller]
fn assert_names_datum(pattern: &Pattern, datum: &FeatureId) {
    let PatternLayout::Mirror(layout) = &pattern.layout else {
        panic!("mirror layout");
    };
    let [input] = layout.plane.inputs.as_slice() else {
        panic!("one datum input");
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("datum selection");
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named datum");
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::FeatureResult(datum.clone())
    );
    assert_eq!(pattern.instances, PatternInstances::Implicit(Vec::new()));
}

fn pitch(
    parameter: &dyn Fn(&str) -> ParameterId,
    count: &str,
    pitch: &str,
) -> Spacing<cadmpeg_ir::scalar::Length> {
    Spacing::Pitch {
        count: Some(Dimension::Parameter(parameter(count))),
        pitch: Some(Dimension::Parameter(parameter(pitch))),
    }
}

#[test]
fn the_dimensions_of_a_linear_pattern_hold_its_two_runs() {
    let stored = directed(vec![along_x(None, None)]);
    let dimensions = [("D1", "3"), ("D2", "4"), ("D3", "10"), ("D4", "20")];
    pattern(
        "moLPattern_c",
        &dimensions,
        stored,
        |pattern, _, parameter| {
            let [first, second] = two_runs(pattern);
            assert_eq!(first.run.spacing, pitch(parameter, "D1", "D3"));
            assert_eq!(
                first.direction.resolved.map(Vector3::from),
                Some(Vector3::new(1.0, 0.0, 0.0))
            );
            assert_eq!(second.run.spacing, pitch(parameter, "D2", "D4"));
            assert!(reference_unread(&second.direction));
            assert_eq!(second.direction.resolved, None);
        },
    );
}

#[test]
fn the_typed_dimension_objects_name_the_run_of_a_linear_pattern() {
    let stored = Stored {
        operands: PatternOperands {
            run: Some(TypedRun {
                count: ("e", 5),
                spacing: ("z", PositiveLength::new(8.0).unwrap()),
            }),
            ..PatternOperands::default()
        },
        ..Stored::default()
    };
    let dimensions = [("e", "5"), ("z", "8")];
    pattern(
        "moLPattern_c",
        &dimensions,
        stored,
        |pattern, _, parameter| {
            let first = one_run(pattern);
            assert_eq!(first.run.spacing, pitch(parameter, "e", "z"));
        },
    );
}

#[test]
fn the_seed_list_keeps_an_entry_that_names_no_earlier_feature() {
    let stored = Stored {
        seeds: vec![Some("Sketch1"), None],
        ..Stored::default()
    };
    let dimensions = [("D1", "3"), ("D3", "10")];
    pattern("moLPattern_c", &dimensions, stored, |pattern, sketch, _| {
        let Picks::Named(picks) = &seeds(pattern).picks else {
            panic!("the seeds are named");
        };
        let [seed, native] = picks.as_slice() else {
            panic!("the list has two entries");
        };
        assert_eq!(seed.target, PickTarget::FeatureResult(sketch.clone()));
        assert_eq!(native.target, PickTarget::Native { within: None });
        assert!(native.native.is_some());
    });
}

#[test]
fn the_frame_of_a_mirror_is_its_plane() {
    let stored = Stored {
        operands: PatternOperands {
            planes: vec![(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )],
            ..PatternOperands::default()
        },
        ..Stored::default()
    };
    pattern("moMirrorPattern_c", &[], stored, |pattern, _, _| {
        let PatternLayout::Mirror(layout) = &pattern.layout else {
            panic!("the layout is a mirror");
        };
        assert!(reference_unread(&layout.plane));
        let plane = layout.plane.resolved.as_ref().unwrap();
        assert_eq!(plane.origin.get(), Point3::new(1.0, 2.0, 3.0));
        assert_eq!(Vector3::from(plane.normal), Vector3::new(0.0, 1.0, 0.0));
        assert_eq!(Vector3::from(plane.x_axis), Vector3::new(1.0, 0.0, 0.0));
    });
}

#[test]
fn a_mirror_of_bodies_with_no_objects_keeps_its_operands_unread() {
    pattern(
        "moMirrorSolid_c",
        &[],
        Stored::default(),
        |pattern, _, _| {
            let PatternSeeds::Bodies { bodies, join } = &pattern.seeds else {
                panic!("the mirror repeats bodies");
            };
            assert_eq!(bodies.picks, Picks::Unread);
            assert_eq!(*join, None);
            let PatternLayout::Mirror(layout) = &pattern.layout else {
                panic!("the layout is a mirror");
            };
            assert!(reference_unread(&layout.plane));
            assert_eq!(layout.plane.resolved, None);
        },
    );
}

/// The plane reference of a mirror names a face. A face of an unknown feature
/// leaves the plane unread.
#[test]
fn a_mirror_takes_the_face_that_its_plane_reference_names() {
    let classes = ["moMirrorSolid_c", "moMirrorPattern_c"];
    let cases = classes.map(|class| [(class, 8, true), (class, 999, false)]);
    for (class, number, read) in cases.concat() {
        let stored = Stored {
            mirror: Some(WalkedEntity::Face(vec![40, number, 7, 0, 1, 0])),
            ..Stored::default()
        };
        pattern(class, &[], stored, |pattern, _, _| {
            let PatternLayout::Mirror(layout) = &pattern.layout else {
                panic!("the layout is a mirror");
            };
            assert_eq!(reference_unread(&layout.plane), !read);
            assert_eq!(layout.plane.inputs.len(), 1);
        });
    }
}

#[test]
fn the_path_of_a_curve_pattern_that_its_objects_do_not_name_is_unread() {
    let dimensions = [("D1", "16"), ("D3", "20")];
    pattern(
        "moCurvePattern_c",
        &dimensions,
        Stored::default(),
        |pattern, _, parameter| {
            let PatternLayout::Path { path, run, .. } = &pattern.layout else {
                panic!("the layout follows a path");
            };
            assert_eq!(path.picks, Picks::Unread);
            assert_eq!(run.spacing, pitch(parameter, "D1", "D3"));
        },
    );
}

#[test]
fn the_count_of_a_pattern_is_an_integer_parameter() {
    let ir = part_with_history(
        "<Keywords Name=\"Part\"><Sketch Name=\"Sketch1\" id=\"8\"/>\
         <Feature Name=\"Pattern1\" id=\"30\"><Dimension Name=\"D1\">6</Dimension>\
         <Dimension Name=\"D3\">360°</Dimension></Feature></Keywords>"
            .as_bytes(),
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moCirPattern_c", "Pattern1", 30),
        ],
    );
    let FeatureOperation::Pattern(pattern) = &design::feature(&ir, "Pattern1").definition.operation
    else {
        panic!("expected pattern")
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("the layout is circular");
    };
    let Spacing::Span {
        count: Some(Dimension::Parameter(count)),
        ..
    } = &layout.angular.spacing
    else {
        panic!("the count divides the turn");
    };
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == count)
        .unwrap();
    assert_eq!(parameter.kind, Some(ValueKind::Integer));
    assert_eq!(parameter.value, Some(ParameterValue::Integer(6)));
    assert_no_design_findings(&ir);
}

#[test]
fn a_mirror_plane_names_its_datum() {
    let stored = Stored {
        plane_source: true,
        ..Stored::default()
    };
    pattern("moMirrorPattern_c", &[], stored, |pattern, datum, _| {
        assert_names_datum(pattern, datum);
    });
}

#[test]
fn a_mirror_plane_keeps_its_stored_face_over_a_datum() {
    let stored = Stored {
        plane_source: true,
        face: true,
        ..Stored::default()
    };
    pattern("moMirrorPattern_c", &[], stored, |pattern, datum, _| {
        let PatternLayout::Mirror(layout) = &pattern.layout else {
            panic!("mirror layout");
        };
        let [input] = layout.plane.inputs.as_slice() else {
            panic!("one plane input");
        };
        if let Some(InputReference::Picks(selection)) = &input.reference {
            if let Picks::Named(picks) = &selection.picks {
                assert!(picks
                    .as_slice()
                    .iter()
                    .all(|pick| pick.target != PickTarget::FeatureResult(datum.clone())));
            }
        }
    });
}

#[test]
fn a_walked_seed_list_selects_the_preceding_feature() {
    pattern(
        "moLPattern_c",
        &[],
        Stored {
            seeds: vec![Some("Sketch1")],
            ..Stored::default()
        },
        assert_sketch_seed,
    );
}

fn assert_sketch_seed(pattern: &Pattern, sketch: &FeatureId, _: &dyn Fn(&str) -> ParameterId) {
    let Picks::Named(picks) = &seeds(pattern).picks else {
        panic!("expected named seeds");
    };
    assert!(matches!(picks.as_slice(), [pick]
        if pick.target == PickTarget::FeatureResult(sketch.clone())));
}

#[test]
fn an_operand_seed_selects_the_preceding_feature() {
    pattern(
        "moLPattern_c",
        &[],
        Stored {
            operand_seed: Some(SeedOperand::Identities),
            ..Stored::default()
        },
        assert_sketch_seed,
    );
}

#[test]
fn a_seeds_property_selects_the_preceding_feature() {
    pattern(
        "moLPattern_c",
        &[],
        Stored {
            property_seeds: Some("8"),
            ..Stored::default()
        },
        assert_sketch_seed,
    );
}

#[test]
fn a_sketch_driven_pattern_keeps_stated_seeds_with_an_unread_layout() {
    for stored in [
        Stored {
            property_seeds: Some("8"),
            ..Stored::default()
        },
        Stored {
            seeds: vec![Some("Sketch1")],
            ..Stored::default()
        },
    ] {
        pattern(
            "moSketchPattern_c",
            &[],
            stored,
            |pattern, sketch, parameter| {
                assert_sketch_seed(pattern, sketch, parameter);
                assert!(matches!(pattern.layout, PatternLayout::Native(_)));
                let PatternSeeds::Features { method, .. } = &pattern.seeds else {
                    panic!("expected feature seeds")
                };
                assert!(method.is_none());
            },
        );
    }
}

#[test]
fn patterns_without_a_seed_source_report_unread_seeds() {
    for class in ["moLPattern_c", "moMirrorPattern_c"] {
        pattern(class, &[], Stored::default(), |pattern, _, _| {
            assert_eq!(seeds(pattern).picks, Picks::Unread);
        });
    }
}

#[test]
fn two_circular_instances_use_the_angle_as_the_single_step() {
    pattern(
        "moCirPattern_c",
        &[("D1", "2"), ("D3", "90°")],
        Stored::default(),
        |pattern, _, parameter| {
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("the layout is circular");
            };
            assert_eq!(
                layout.angular.spacing,
                Spacing::Pitch {
                    count: Some(Dimension::Parameter(parameter("D1"))),
                    pitch: Some(Dimension::Parameter(parameter("D3"))),
                }
            );
            assert!(pattern.native_options.is_empty());
        },
    );
}

#[test]
fn a_body_pattern_keeps_native_body_and_axis_references() {
    let stored = Stored {
        body_sources: Some((24, 2)),
        axis_reference: Some(88),
        axis: Some([1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
        ..Stored::default()
    };
    pattern(
        "moCirPattern_c",
        &[("D1", "6"), ("D2", "360")],
        stored,
        |pattern, _, _| {
            let PatternSeeds::Bodies { bodies, join } = &pattern.seeds else {
                panic!("body seeds");
            };
            let Picks::Named(picks) = &bodies.picks else {
                panic!("native bodies");
            };
            assert_eq!(picks.as_slice().len(), 2);
            assert!(picks
                .as_slice()
                .iter()
                .all(|picked| matches!(picked.target, PickTarget::Native { .. })
                    && picked.native.is_some()));
            assert_eq!(*join, None);
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("circular");
            };
            assert!(!reference_unread(&layout.axis));
            assert!(layout.axis.resolved.is_some());
        },
    );
}

#[test]
fn a_body_pattern_keeps_its_helper_byte_and_counted_end_as_native_options() {
    let stored = Stored {
        body_sources: Some((24, 1)),
        body_carrier: Some(PatternBodyCarrier {
            helper_byte: 3,
            end: Some(PatternBodyEnd {
                rows: vec![(2, vec![9])],
                body_ids: vec![7],
            }),
        }),
        ..Stored::default()
    };
    pattern(
        "moCirPattern_c",
        &[("D1", "6"), ("D2", "360")],
        stored,
        |pattern, _, _| {
            let integer = |value| NativeOption::Integer(Dimension::Literal(value));
            let option = |name: &str| {
                pattern
                    .native_options
                    .iter()
                    .find(|(key, _)| key.to_string() == format!("sldprt:{name}"))
                    .map(|(_, value)| value.clone())
            };
            assert_eq!(option("body_pattern_helper_byte"), Some(integer(3)));
            assert_eq!(
                option("body_pattern_end_rows"),
                Some(NativeOption::List(vec![NativeOption::List(vec![
                    integer(2),
                    NativeOption::List(vec![integer(9)]),
                ])]))
            );
            assert_eq!(
                option("body_pattern_end_body_ids"),
                Some(NativeOption::List(vec![integer(7)]))
            );
        },
    );
}

#[test]
fn a_mirror_plane_names_its_datum_and_keeps_its_resolved_frame() {
    let stored = Stored {
        plane_source: true,
        operands: PatternOperands {
            planes: vec![(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
            )],
            ..PatternOperands::default()
        },
        ..Stored::default()
    };
    pattern("moMirrorPattern_c", &[], stored, |pattern, datum, _| {
        assert_names_datum(pattern, datum);
        let PatternLayout::Mirror(layout) = &pattern.layout else {
            panic!("mirror layout");
        };
        assert!(layout.plane.resolved.is_some());
    });
}

#[test]
fn a_mirror_plane_names_its_walked_datum_plane() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Plane Name="Plane1" id="8"/><Feature Name="Pattern1" id="30"/></Keywords>"#,
        &[("moRefPlane_c", "Plane1", 8), ("moMirrorPattern_c", "Pattern1", 30)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let list = SeedList {
        at: 40,
        pattern: Some("Pattern1".into()),
        seeds: Vec::new(),
        parameters: Vec::new(),
        axis: None,
        mirror_plane: Some(8),
        reverse: None,
        body_sources: None,
        axis_line: false,
        axis_reference: None,
        axis_entity: None,
        directions: [None, None],
        body_carrier: None,
        other_sources: false,
    };
    let walked = WalkedPatterns::from([(native.feature_input_lanes[0].id.clone(), vec![list])]);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.patterns = &walked;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let datum = timeline_feature(&timeline, "Plane1").id.clone();
    let FeatureOperation::Pattern(pattern) =
        &timeline_feature(&timeline, "Pattern1").definition.operation
    else {
        panic!("expected pattern");
    };
    assert_names_datum(pattern, &datum);
}

#[test]
fn a_mirror_plane_on_a_face_keeps_its_resolved_frame() {
    let stored = Stored {
        face: true,
        operands: PatternOperands {
            planes: vec![(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )],
            ..PatternOperands::default()
        },
        ..Stored::default()
    };
    pattern("moMirrorPattern_c", &[], stored, |pattern, _, _| {
        let PatternLayout::Mirror(layout) = &pattern.layout else {
            panic!("mirror layout");
        };
        assert_eq!(layout.plane.inputs.len(), 1);
        assert!(layout.plane.resolved.is_some());
    });
}

#[test]
fn a_reverse_flag_turns_the_run_against_its_line() {
    let stored = directed(vec![along_x(Some(true), None), along_x(Some(false), None)]);
    let dimensions = [("D1", "3"), ("D2", "4"), ("D3", "10"), ("D4", "20")];
    pattern("moLPattern_c", &dimensions, stored, |pattern, _, _| {
        let [first, second] = two_runs(pattern);
        assert_eq!(
            first.direction.resolved.map(Vector3::from),
            Some(Vector3::new(-1.0, 0.0, 0.0))
        );
        assert_eq!(
            first.direction.after,
            [PostStep::Flip(Dimension::Literal(true))]
        );
        assert_eq!(
            second.direction.resolved.map(Vector3::from),
            Some(Vector3::new(1.0, 0.0, 0.0))
        );
        assert!(second.direction.after.is_empty());
        for run in [first, second] {
            assert_eq!(run.run.sides, Some(RunSides::One));
        }
    });
}

#[test]
fn an_unread_flag_leaves_the_sense_to_the_line_of_a_run_unstated() {
    let segment = (point(5.0, 2.0, 0.0), point(25.0, 2.0, 0.0));
    let stored = directed(vec![along_x(None, Some(segment))]);
    pattern(
        "moLPattern_c",
        &[("D1", "3"), ("D3", "10")],
        stored,
        |pattern, _, _| {
            let first = one_run(pattern);
            let (relation, _, reversed) = built_line(&first.direction);
            assert_eq!(relation, &Relation::Parallel);
            assert_eq!(reversed, None);
            assert!(first.direction.after.is_empty());
        },
    );
}

#[test]
fn the_segment_of_a_direction_line_is_the_built_reference_of_its_run() {
    let segment = (point(5.0, 2.0, 0.0), point(25.0, 2.0, 0.0));
    let stored = directed(vec![along_x(Some(true), Some(segment))]);
    pattern(
        "moLPattern_c",
        &[("D1", "3"), ("D3", "10")],
        stored,
        |pattern, _, _| {
            let first = one_run(pattern);
            let (relation, line, reversed) = built_line(&first.direction);
            assert_eq!(relation, &Relation::Parallel);
            assert_eq!(reversed, Some(false));
            assert_eq!(
                line.resolved,
                Some(CurveValue::Segment {
                    start: segment.0,
                    end: segment.1,
                })
            );
            assert!(reference_unread(line));
            assert_eq!(
                first.direction.after,
                [PostStep::Flip(Dimension::Literal(true))]
            );
            assert_eq!(
                first.direction.resolved.map(Vector3::from),
                Some(Vector3::new(-1.0, 0.0, 0.0))
            );
        },
    );
}

#[test]
fn the_walked_reverse_flags_take_precedence_over_the_lane_flags() {
    let stored = Stored {
        reverse: Some([true, false]),
        ..directed(vec![along_x(Some(false), None), along_x(None, None)])
    };
    let dimensions = [("D1", "3"), ("D2", "4"), ("D3", "10"), ("D4", "20")];
    pattern("moLPattern_c", &dimensions, stored, |pattern, _, _| {
        let [first, second] = two_runs(pattern);
        assert_eq!(
            first.direction.resolved.map(Vector3::from),
            Some(Vector3::new(-1.0, 0.0, 0.0))
        );
        assert_eq!(
            second.direction.resolved.map(Vector3::from),
            Some(Vector3::new(1.0, 0.0, 0.0))
        );
        assert!(second.direction.after.is_empty());
        for run in [first, second] {
            assert_eq!(run.run.sides, Some(RunSides::One));
        }
    });
}

#[test]
fn the_copy_identities_name_the_seeds_without_a_seed_list() {
    let stored = Stored {
        operand_seed: Some(SeedOperand::Copies),
        ..Stored::default()
    };
    let dimensions = [("D1", "3"), ("D3", "10")];
    pattern("moLPattern_c", &dimensions, stored, |pattern, sketch, _| {
        let Picks::Named(picks) = &seeds(pattern).picks else {
            panic!("the seeds are named");
        };
        assert!(matches!(picks.as_slice(),
            [pick] if pick.target == PickTarget::FeatureResult(sketch.clone())));
    });
}

/// The circular pattern `Pattern1` of a part whose walked axis runs along z
/// through (0, 5, 0) and whose stored solid holds a seed hole of `Sketch1`
/// and three copies a quarter turn apart about the line through `centre`
/// along z, with the losses of the part.
fn copied_circular(centre: [f64; 2]) -> (Pattern, Vec<cadmpeg_ir::report::loss::LossNote>) {
    copied_about(centre, false)
}

/// [`copied_circular`]. `move_face` adds a face-move feature, whose copies
/// do not test the axis.
fn copied_about(
    centre: [f64; 2],
    move_face: bool,
) -> (Pattern, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use crate::brep::attrib::NativeIdentity;
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    let history = format!(
        concat!(
            r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"/>{face}"#,
            r#"<Feature Name="Pattern1" id="30"><Dimension Name="D1">4</Dimension>"#,
            r#"<Dimension Name="D3">360°</Dimension></Feature></Keywords>"#,
        ),
        face = if move_face {
            r#"<MoveFace Name="Move1" Type="Move Face" id="40"/>"#
        } else {
            ""
        },
    );
    let classes: Vec<(&str, &str, u32)> = if move_face {
        vec![
            ("moProfileFeature_c", "Sketch1", 8),
            ("moMoveFace_c", "Move1", 40),
            ("moCirPattern_c", "Pattern1", 30),
        ]
    } else {
        vec![
            ("moProfileFeature_c", "Sketch1", 8),
            ("moCirPattern_c", "Pattern1", 30),
        ]
    };
    let mut ir = part_with_history(history.as_bytes(), &classes);
    let seed = [74, 8, 100, 0, 1];
    let mut identities = Vec::new();
    for instance in 0..4u32 {
        let turn = std::f64::consts::TAU * f64::from(instance) / 4.0;
        let surface = SurfaceId::mint(format!("sldprt:test:surface#hole{instance}")).unwrap();
        let face = FaceId::mint(format!("sldprt:test:face#hole{instance}")).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(
                    Point3::new(
                        centre[0] + 10.0 * turn.cos(),
                        centre[1] + 10.0 * turn.sin(),
                        0.0,
                    ),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            )),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            id: face.clone(),
            shell: ShellId::mint("sldprt:test:shell#0").unwrap(),
            surface,
            sense: Sense::Reversed,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        let mut values = Vec::new();
        if instance > 0 {
            values.extend([52, 30, 200, 0, instance]);
        }
        values.extend(seed);
        identities.push(NativeIdentity {
            target: face,
            values,
        });
    }
    let native = crate::test_support::native::sldprt_native(&ir);
    let list = SeedList {
        at: 40,
        pattern: Some("Pattern1".into()),
        seeds: vec![Some("Sketch1".into())],
        parameters: Vec::new(),
        axis: Some(([0.01, 0.0, 0.005, 0.0, 0.0, 0.0, 1.0], 0)),
        body_sources: None,
        body_carrier: None,
        axis_line: true,
        axis_reference: Some(88),
        axis_entity: None,
        directions: [None, None],
        mirror_plane: None,
        reverse: None,
        other_sources: false,
    };
    let walked = WalkedPatterns::from([(native.feature_input_lanes[0].id.clone(), vec![list])]);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.patterns = &walked;
    let datums = crate::resolved_features::datums::Datums::default();
    let read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &native.feature_histories,
        )
        .unwrap(),
        ..Default::default()
    };
    let (wrapped, native_lists) = identities
        .into_iter()
        .partition::<Vec<_>, _>(|identity| identity.values.len() > 7);
    let persistent = super::super::Persistent {
        faces: Box::leak(native_lists.into_boxed_slice()),
        wrapped: Box::leak(wrapped.into_boxed_slice()),
        bodies: &[],
    };
    let (timeline, _, typed) =
        super::typed_timeline_with_ids(&ir, &native, None, objects, &read, None, persistent);
    let FeatureOperation::Pattern(pattern) =
        &timeline_feature(&timeline, "Pattern1").definition.operation
    else {
        panic!("expected pattern")
    };
    ((**pattern).clone(), typed.operations)
}

/// The stored point of the axis of a pattern, where its native options keep
/// it.
fn stored_axis_point(pattern: &Pattern) -> Option<&NativeOption> {
    let name = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), "stored_axis_point").unwrap();
    pattern.native_options.get(&name)
}

#[test]
fn copies_that_stand_about_the_walked_axis_keep_it() {
    let (pattern, notes) = copied_circular([0.0, 5.0]);
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("the layout is circular");
    };
    assert_eq!(
        layout.axis.resolved.as_ref().map(|axis| axis.origin),
        Some(point(0.0, 5.0, 0.0))
    );
    built_line(&layout.axis);
    assert!(stored_axis_point(&pattern).is_none());
    assert!(super::noted(&notes, SldprtLossCode::DesignPatternAxisContradicted).is_none());
}

#[test]
fn copies_about_another_line_place_the_axis_through_their_centre() {
    let (pattern, notes) = copied_circular([0.0, 12.0]);
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("the layout is circular");
    };
    let placed = layout
        .axis
        .resolved
        .as_ref()
        .expect("the copies place the axis");
    assert!(placed.origin.get().distance(Point3::new(0.0, 12.0, 0.0)) <= 1e-9);
    assert_eq!(placed.direction, UnitVector3::Z_AXIS);
    assert!(matches!(&layout.axis.inputs[..], [input]
        if matches!(&input.reference, Some(InputReference::Picks(selection))
            if matches!(selection.picks, Picks::Named(_)))));
    assert_eq!(
        stored_axis_point(&pattern),
        Some(&NativeOption::Point(point(0.0, 5.0, 0.0)))
    );
    assert!(super::noted(&notes, SldprtLossCode::DesignPatternAxisFromCopies).is_some());
    assert!(super::noted(&notes, SldprtLossCode::DesignPatternAxisContradicted).is_none());
}

#[test]
fn a_move_face_keeps_the_axis_when_the_copies_miss_it() {
    let (pattern, notes) = copied_about([0.0, 12.0], true);
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("the layout is circular");
    };
    assert_eq!(
        layout.axis.resolved.as_ref().map(|axis| axis.origin),
        Some(point(0.0, 5.0, 0.0))
    );
    assert!(super::noted(&notes, SldprtLossCode::DesignPatternAxisContradicted).is_none());
}

/// The stored list of copy `instance` of the seed face under hop `52`.
fn hop_copy(instance: u32) -> Vec<u32> {
    vec![52, 30, 200, 0, instance, 74, 8, 100, 0, 1]
}

/// One triangular face on a plane of constant x, chained in its shell.
///
/// `shared_edge` names an edge another face of the shell already owns. The
/// two faces then share that edge, so the shell stays one piece.
#[derive(Clone, Copy)]
struct ChainedFace {
    base: u16,
    next: u16,
    previous: u16,
    surface: u16,
    attributes: u16,
    x: f64,
    shared_edge: Option<u16>,
}

/// Add `face` to `shell`.
fn face_on_plane(
    nodes: &mut cadmpeg_parasolid::test_support::xt_nodes::XtNodes,
    shell: u16,
    face: ChainedFace,
) {
    let ChainedFace {
        base,
        next,
        previous,
        surface,
        attributes,
        x,
        shared_edge,
    } = face;
    let edges = [shared_edge.unwrap_or(base + 30), base + 31, base + 32];
    nodes
        .face(
            base,
            shell,
            base + 10,
            surface,
            true,
            (next, previous),
            attributes,
        )
        .loop_(base + 10, base + 20, base, 1);
    for index in 0..3u16 {
        nodes.fin(
            base + 20 + index,
            base + 10,
            base + 20 + (index + 1) % 3,
            base + 20 + (index + 2) % 3,
            base + 40 + index,
            1,
            edges[usize::from(index)],
            true,
        );
    }
    for index in 0..3u16 {
        nodes.vertex(base + 40 + index, base + 20 + index, base + 50 + index);
        let edge = edges[usize::from(index)];
        if edge == base + 30 + index {
            nodes.edge(edge, base + 20 + index, base + 60 + index);
        }
    }
    nodes
        .point(base + 50, [x, 0.0, 0.0])
        .point(base + 51, [x, 1.0, 0.0])
        .point(base + 52, [x, 0.0, 1.0])
        .line(base + 60, [x, 0.0, 0.0], [0.0, 1.0, 0.0])
        .line(
            base + 61,
            [x, 1.0, 0.0],
            [
                0.0,
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
            ],
        )
        .line(base + 62, [x, 0.0, 1.0], [0.0, 0.0, -1.0]);
}

/// The active partition: two bodies, each one plane 10 mm from the axis
/// through (0, 5, 0) along z, in its own shell. The seed list is native;
/// the copy list is longer than a native list.
fn current_partition() -> Vec<u8> {
    use crate::test_support::parasolid::{int_list_attribute, triangle_sheet, Triangle};
    let mut nodes = triangle_sheet(&[
        Triangle::at(10, [0.010, 0.0, 0.0])
            .on_surface(200)
            .with_attributes(1103),
        Triangle::at(410, [0.0, 0.015, 0.0])
            .on_surface(400)
            .with_attributes(1203),
    ]);
    nodes
        .plane(200, [0.010, 0.005, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        .plane(400, [0.0, 0.015, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    int_list_attribute(
        &mut nodes,
        "FACE_ID_2001",
        &[9, 9, 1, 1],
        1100,
        10,
        &[74, 8, 100, 0, 1],
    );
    int_list_attribute(
        &mut nodes,
        "FACE_ID_2001",
        &[9, 9, 1, 1],
        1200,
        410,
        &hop_copy(1),
    );
    nodes.stream_body()
}

/// A body that is not current: two planes in one shell, 20 mm and 40 mm
/// from the same axis, each with a longer copy list of one seed. The second
/// face reuses the first face's edge, so the two faces stay one shell.
fn stored_partition() -> Vec<u8> {
    use crate::test_support::parasolid::int_list_attribute;
    let mut nodes = cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10);
    face_on_plane(
        &mut nodes,
        901,
        ChainedFace {
            base: 10,
            next: 210,
            previous: 1,
            surface: 200,
            attributes: 1103,
            x: 0.020,
            shared_edge: None,
        },
    );
    face_on_plane(
        &mut nodes,
        901,
        ChainedFace {
            base: 210,
            next: 1,
            previous: 10,
            surface: 400,
            attributes: 1203,
            x: 0.040,
            shared_edge: Some(30),
        },
    );
    nodes
        .plane(200, [0.020, 0.005, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
        .plane(400, [0.040, 0.005, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    int_list_attribute(
        &mut nodes,
        "FACE_ID_2001",
        &[9, 9, 1, 1],
        1100,
        10,
        &hop_copy(2),
    );
    int_list_attribute(
        &mut nodes,
        "FACE_ID_2001",
        &[9, 9, 1, 1],
        1200,
        210,
        &hop_copy(3),
    );
    nodes.stream_body()
}

fn partition_block(kind: u32, index: usize, body: &[u8]) -> Vec<u8> {
    use crate::test_support::container::make_block;
    use crate::test_support::parasolid::{parasolid_with_body, BODY_SCHEMA, PARTITION_DESCRIPTION};
    make_block(
        kind,
        &format!("Contents/Config-{index}-Partition"),
        &parasolid_with_body(PARTITION_DESCRIPTION, BODY_SCHEMA, body),
    )
}

/// Distance of a plane from the axis through (0, 5, 0) along z, and whether
/// its normal is perpendicular to that axis.
fn plane_rows(
    faces: &[cadmpeg_ir::topology::Face],
    surfaces: &[cadmpeg_ir::geometry::Surface],
    also: &[cadmpeg_ir::geometry::Surface],
) -> Vec<(f64, cadmpeg_ir::ids::ShellId)> {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    faces
        .iter()
        .map(|face| {
            let surface = surfaces
                .iter()
                .chain(also)
                .find(|surface| surface.id == face.surface);
            let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) =
                surface.map(|surface| &surface.geometry)
            else {
                panic!("face {} is not a plane", face.id);
            };
            let normal = *plane.frame().axis().as_raw();
            let axis = Point3::new(0.0, 5.0, 0.0);
            let distance = axis.vector_from(plane.origin().get()).dot(normal).abs();
            assert!(
                normal.z.abs() <= 1e-6 && normal.cross(Vector3::new(0.0, 0.0, 1.0)).norm() > 0.5,
                "normal {normal:?} is parallel to the axis"
            );
            (distance, face.shell.clone())
        })
        .collect()
}

fn close(got: f64, want: f64) -> bool {
    (got - want).abs() <= 1e-4
}

#[test]
fn copies_of_the_current_bodies_keep_the_axis_when_another_bodys_list_does_not() {
    use cadmpeg_ir::attributes::AttributeTarget;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::test_support::container::{make_block, native_envelope_fixture, outer_header};
    use crate::test_support::history::resolved_feature_classes_with_ids;

    let mut source = outer_header();
    source.extend(partition_block(0x20, 0, &stored_partition()));
    source.extend(partition_block(0x21, 1, &current_partition()));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Bracket">
    <Configuration Name="First" SourceIndex="0"/>
    <Configuration Name="Second" SourceIndex="1"/>
    <Feature Name="CirPattern1" Type="CirPattern" id="30"><Dimension Name="D1">2</Dimension><Dimension Name="D3">360deg</Dimension></Feature>
</Keywords>"#,
    ));
    source.extend(make_block(
        0x44,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[]),
    ));
    let mut lane = resolved_feature_classes_with_ids(&[("moCirPattern_c", "CirPattern1", 30)]);
    lane.extend(authored_temporary_axis(
        [0.0, 0.005, 0.0],
        [0.0, 0.0, 1.0],
        true,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-1-ResolvedFeatures",
        &lane,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<swSolidWorks><swModel swConfigurationName="Second"/></swSolidWorks>"#,
    ));
    let decoded = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .expect("the part decodes");
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 2, "the active configuration");
    let mut current = plane_rows(&ir.geometry.faces, &ir.geometry.surfaces, &[]);
    assert_eq!(current.len(), 2);
    assert_ne!(
        current[0].1, current[1].1,
        "the current copies share no shell"
    );
    current.sort_by(|left, right| left.0.total_cmp(&right.0));
    assert!(
        close(current[0].0, 10.0) && close(current[1].0, 10.0),
        "{current:?}"
    );
    let [evaluation] = ir.design.evaluations.as_slice() else {
        panic!("one stored configuration: {:#?}", ir.design.evaluations);
    };
    let stored = &evaluation
        .content
        .as_ref()
        .expect("the stored configuration has records")
        .delta
        .records;
    assert_eq!(stored.bodies.len(), 1);
    let mut other = plane_rows(&stored.faces, &stored.surfaces, &ir.geometry.surfaces);
    assert_eq!(other.len(), 2);
    assert_eq!(
        other[0].1, other[1].1,
        "the other body's copies share a shell"
    );
    other.sort_by(|left, right| left.0.total_cmp(&right.0));
    assert!(
        close(other[0].0, 20.0) && close(other[1].0, 40.0),
        "{other:?}"
    );
    let stored_faces = stored
        .faces
        .iter()
        .map(|face| &face.id)
        .collect::<std::collections::HashSet<_>>();
    assert!(
        ir.model.attributes.iter().any(|attribute| {
            let on_stored_face = matches!(
                &attribute.target.entity,
                AttributeTarget::Face(face) if stored_faces.contains(face)
            );
            attribute.name.starts_with("FACE_ID_2001.")
                && attribute.values.len() > 7
                && on_stored_face
        }),
        "the other body keeps a longer face list"
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("CirPattern1"))
        .expect("the circular pattern");
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern");
    };
    let PatternLayout::Circular(layout) = &pattern.layout else {
        panic!("the layout is circular");
    };
    let axis = layout
        .axis
        .resolved
        .as_ref()
        .expect("the axis keeps its value");
    assert_eq!(axis.origin, point(0.0, 5.0, 0.0));
    assert_eq!(*axis.direction.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    assert!(stored_axis_point(pattern).is_none());
    assert!(super::noted(
        &decoded.report().losses,
        SldprtLossCode::DesignPatternAxisContradicted
    )
    .is_none());
}

/// The seed targets of `Pattern1`, and whether the copy-identity loss and the
/// copy-face loss are charged for it. Sketch1 (source 8) and Boss1 (source 12)
/// precede the pattern (source 30). `hops` are the wrapped face lists.
/// `walked` is the archive seed list, `stated` its `Seeds` property. The
/// copy-identity roster is Boss1 then Sketch1 when `copies` holds, and the
/// circular identity roster is Boss1 when `identity` holds.
fn face_roster(
    class: &str,
    dimensions: &[(&str, &str)],
    hops: &[Vec<u32>],
    walked: Option<&[&str]>,
    stated: Option<&str>,
    copies: bool,
    identity: bool,
) -> (Vec<PickTarget>, bool, bool, bool, FeatureId, FeatureId) {
    use crate::brep::attrib::NativeIdentity;
    use cadmpeg_ir::ids::FaceId;

    let dimensions = dimensions
        .iter()
        .map(|(name, text)| [r#"<Dimension Name=""#, name, r#"">"#, text, "</Dimension>"].concat())
        .collect::<String>();
    let property = stated
        .map(|value| format!(r#" Seeds="{value}""#))
        .unwrap_or_default();
    let history = format!(
        r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"/><Feature Name="Boss1" id="12"/><Feature Name="Pattern1" id="30"{property}>{dimensions}</Feature></Keywords>"#
    );
    let ir = part_with_history(
        history.as_bytes(),
        &[
            ("moProfileFeature_c", "Sketch1", 8),
            ("moProfileFeature_c", "Boss1", 12),
            (class, "Pattern1", 30),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let feature = |name: &str| {
        native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|feature| feature.name == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let sketch = feature("Sketch1");
    let boss = feature("Boss1");
    let pattern_record = feature("Pattern1");
    let mut operands = PatternOperands::default();
    if copies {
        operands.copied_seeds.extend([boss, sketch]);
    }
    if identity {
        operands.seeds.push(boss);
    }
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let mut held = WalkedPatterns::default();
    if let Some(names) = walked {
        held.insert(
            native.feature_input_lanes[0].id.clone(),
            vec![SeedList {
                at: 40,
                pattern: Some("Pattern1".into()),
                seeds: names.iter().map(|name| Some((*name).to_owned())).collect(),
                parameters: Vec::new(),
                axis: None,
                body_sources: None,
                body_carrier: None,
                axis_line: false,
                axis_reference: None,
                axis_entity: None,
                directions: [None, None],
                mirror_plane: None,
                reverse: None,
                other_sources: false,
            }],
        );
    }
    objects.witnessed.patterns = &held;
    objects.patterns.insert(pattern_record.id.clone(), operands);
    let wrapped = hops
        .iter()
        .enumerate()
        .map(|(index, values)| NativeIdentity {
            target: FaceId::mint(format!("sldprt:test:face#copy{index}")).unwrap(),
            values: values.clone(),
        })
        .collect::<Vec<_>>();
    let persistent = super::super::Persistent {
        faces: &[],
        wrapped: Box::leak(wrapped.into_boxed_slice()),
        bodies: &[],
    };
    let datums = crate::resolved_features::datums::Datums::default();
    let read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &native.feature_histories,
        )
        .unwrap(),
        ..Default::default()
    };
    let (timeline, _, typed) =
        super::typed_timeline_with_ids(&ir, &native, None, objects, &read, None, persistent);
    let feature = timeline_feature(&timeline, "Pattern1");
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("expected pattern")
    };
    let Picks::Named(picks) = &seeds(pattern).picks else {
        panic!("the seeds are named");
    };
    let targets = picks
        .as_slice()
        .iter()
        .map(|pick| pick.target.clone())
        .collect();
    let loss = |code: SldprtLossCode| {
        super::noted(&typed.operations, code)
            .is_some_and(|note| note.message.contains(feature.id.as_str()))
    };
    (
        targets,
        loss(SldprtLossCode::DesignPatternSeedsFromCopies),
        loss(SldprtLossCode::DesignPatternSeedsFromCopyFaces),
        loss(SldprtLossCode::DesignPatternSeedsPartlyNamed),
        timeline_feature(&timeline, "Sketch1").id.clone(),
        timeline_feature(&timeline, "Boss1").id.clone(),
    )
}

#[test]
fn copy_faces_name_the_one_seed_the_copy_identities_over_name() {
    let linear = [57, 30, 200, 0, 1, 0, 74, 8, 100, 0, 1];
    let mirror = [59, 30, 1, 0, 72, 8, 100, 0, 1];
    let mirror_indexed = [132, 30, 1, 0, 0, 72, 8, 100, 0, 1];
    let cases = [
        (
            "moLPattern_c",
            &linear[..],
            &[("D1", "3"), ("D3", "10")][..],
        ),
        ("moMirrorPattern_c", &mirror[..], &[][..]),
        ("moMirrorPattern_c", &mirror_indexed[..], &[][..]),
    ];
    for (class, hop, dimensions) in cases {
        let (seeds, copies_loss, face_loss, partly, sketch, boss) =
            face_roster(class, dimensions, &[hop.to_vec()], None, None, true, false);
        assert_eq!(seeds, vec![PickTarget::FeatureResult(sketch.clone())]);
        assert!(!seeds.contains(&PickTarget::FeatureResult(boss)));
        assert!(!copies_loss);
        assert!(face_loss);
        assert!(!partly);
    }
}

#[test]
fn a_walked_seed_list_names_the_seeds_ahead_of_the_copy_faces() {
    let hop = vec![57, 30, 200, 0, 1, 0, 74, 8, 100, 0, 1];
    let (seeds, copies_loss, face_loss, partly, sketch, boss) = face_roster(
        "moLPattern_c",
        &[("D1", "3"), ("D3", "10")],
        &[hop],
        Some(&["Boss1"]),
        None,
        true,
        false,
    );
    assert_eq!(seeds, vec![PickTarget::FeatureResult(boss)]);
    assert!(!seeds.contains(&PickTarget::FeatureResult(sketch)));
    assert!(!copies_loss);
    assert!(!face_loss);
    assert!(!partly);
}

#[test]
fn copy_faces_name_seeds_in_the_order_they_first_name_them() {
    let hops = [
        vec![57, 30, 200, 0, 1, 0, 74, 8, 100, 0, 1],
        vec![57, 30, 201, 0, 0, 1, 74, 12, 100, 0, 2],
    ];
    let (seeds, copies_loss, face_loss, partly, sketch, boss) = face_roster(
        "moLPattern_c",
        &[("D1", "3"), ("D3", "10")],
        &hops,
        None,
        None,
        true,
        false,
    );
    assert_eq!(
        seeds,
        vec![
            PickTarget::FeatureResult(sketch),
            PickTarget::FeatureResult(boss),
        ]
    );
    assert!(!copies_loss);
    assert!(face_loss);
    assert!(!partly);
}

#[test]
fn the_seed_reference_of_a_circular_pattern_names_it_ahead_of_its_copy_faces() {
    let hops = [
        vec![52, 30, 200, 0, 1, 74, 8, 100, 0, 1],
        vec![124, 30, 200, 0, 1, 0, 74, 8, 100, 0, 1],
    ];
    for hop in hops {
        let (seeds, copies_loss, face_loss, partly, sketch, boss) = face_roster(
            "moCirPattern_c",
            &[("D1", "4"), ("D3", "360°")],
            &[hop],
            None,
            None,
            false,
            true,
        );
        assert_eq!(seeds, vec![PickTarget::FeatureResult(boss)]);
        assert!(!seeds.contains(&PickTarget::FeatureResult(sketch)));
        assert!(!copies_loss);
        assert!(!face_loss);
        assert!(!partly);
    }
}

#[test]
fn a_stated_seed_roster_keeps_the_copy_faces_out() {
    let hop = vec![57, 30, 200, 0, 1, 0, 74, 8, 100, 0, 1];
    let (seeds, copies_loss, face_loss, partly, sketch, boss) = face_roster(
        "moLPattern_c",
        &[("D1", "3"), ("D3", "10")],
        &[hop],
        None,
        Some("12"),
        true,
        false,
    );
    assert_eq!(seeds, vec![PickTarget::FeatureResult(boss)]);
    assert!(!seeds.contains(&PickTarget::FeatureResult(sketch)));
    assert!(!copies_loss);
    assert!(!face_loss);
    assert!(!partly);
}

#[test]
fn a_copy_face_that_names_no_single_feature_charges_the_partial_roster() {
    let hops = [
        vec![57, 30, 200, 0, 1, 0, 74, 8, 100, 0, 1],
        vec![57, 30, 201, 0, 0, 1, 74, 99, 100, 0, 2],
    ];
    let (seeds, copies_loss, face_loss, partly, sketch, boss) = face_roster(
        "moLPattern_c",
        &[("D1", "3"), ("D3", "10")],
        &hops,
        None,
        None,
        true,
        false,
    );
    assert_eq!(seeds, vec![PickTarget::FeatureResult(sketch)]);
    assert!(!seeds.contains(&PickTarget::FeatureResult(boss)));
    assert!(!copies_loss);
    assert!(face_loss);
    assert!(partly);
}

mod sketch;
