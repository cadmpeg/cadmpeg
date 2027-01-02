// SPDX-License-Identifier: Apache-2.0
//! What each lowered operation and constraint states, and what the report
//! names where `PartDesign` or `Sketcher` has no form.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    PlaneValue, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Driver, Feature, FeatureOperation, FuzzyTolerance};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, DepthTo, Hole, HoleBottom, HolePositions, HoleShape, SeriesStage,
    StageHole, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{Limit, MirrorLayout, PatternLayout, Span};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, Operand, PlanarCurve, SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::ops::swept::{ExtrudeDraft, Revolve};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, SolidOutput, SymmetricMeasure,
    Targets, Thickness, ThinWall,
};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, InteriorAngle, Length, PositiveLength, SlopeAngle};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::{Codec, DecodeOptions};
use cadmpeg_test_support::design::{
    construction, cube, entity_id, extrude, feature_id, frame, picked, point, polygon,
    push_constraint, push_extrusion, push_feature, push_length, push_sketch, sketch_id,
    unread_offset,
};

use super::super::write;
use super::reports;
use crate::builder::FcstdDocumentBuilder;
use crate::loss::FreecadLossCode;

/// A 20 x 10 rectangle on the XY plane, extruded 10 mm. The sides `base-0` to
/// `base-3` run counterclockwise from the origin.
fn plate() -> CadIr {
    let mut ir = cube();
    push_rectangle(&mut ir, "base", [0.0, 0.0], [20.0, 10.0]);
    push_extrusion(&mut ir, "pad", "base", Boolean::NewBody, 10.0);
    ir
}

fn push_rectangle(ir: &mut CadIr, key: &str, low: [f64; 2], high: [f64; 2]) {
    let sides = polygon(&[low, [high[0], low[1]], high, [low[0], high[1]]]);
    push_sketch(ir, key, frame(UnitVector3::Z_AXIS), sides);
}

fn archive(ir: &CadIr) -> (Vec<u8>, Vec<LossNote>) {
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut losses = Vec::new();
    write(ir, &mut builder, &mut losses, BTreeSet::new())
        .expect("design writes")
        .expect("the design has a solid feature");
    (builder.archive_bytes().expect("archive writes"), losses)
}

fn document(ir: &CadIr) -> (String, Vec<LossNote>) {
    let (bytes, losses) = archive(ir);
    (document_text(bytes), losses)
}

fn document_text(bytes: Vec<u8>) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip reads");
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("Document.xml").expect("document"),
        &mut text,
    )
    .expect("utf-8");
    text
}

fn read_back(ir: &CadIr) -> CadIr {
    crate::FcstdCodec
        .decode(&mut Cursor::new(archive(ir).0), &DecodeOptions::default())
        .expect("the written document reads")
        .ir()
        .clone()
}

fn holds(text: &str, type_name: &str) -> bool {
    text.contains(&format!(r#"type="{type_name}""#))
}

/// The `attribute` of the value of the property `name` of the one object of
/// `type_name`.
fn property(text: &str, type_name: &str, name: &str, attribute: &str) -> Option<String> {
    let xml = roxmltree::Document::parse(text).expect("Document.xml parses");
    let named = |tag: &'static str| {
        xml.descendants()
            .filter(move |node| node.tag_name().name() == tag)
    };
    let objects = named("Object")
        .filter(|node| node.attribute("type") == Some(type_name))
        .filter_map(|node| node.attribute("name"))
        .collect::<Vec<_>>();
    let [object] = objects.as_slice() else {
        panic!("{type_name} objects: {objects:?}");
    };
    named("Property")
        .filter(|node| {
            node.attribute("name") == Some(name)
                && node.ancestors().any(|owner| {
                    owner.tag_name().name() == "Object" && owner.attribute("name") == Some(*object)
                })
        })
        .find_map(|node| node.first_element_child()?.attribute(attribute))
        .map(str::to_owned)
}

/// `Type`, `First`, `FirstPos` and `Second` of each constraint row.
fn rows(text: &str) -> Vec<[i64; 4]> {
    let xml = roxmltree::Document::parse(text).expect("Document.xml parses");
    xml.descendants()
        .filter(|node| node.tag_name().name() == "Constrain")
        .map(|node| {
            ["Type", "First", "FirstPos", "Second"].map(|key| {
                node.attribute(key)
                    .and_then(|value| value.parse().ok())
                    .unwrap_or_else(|| panic!("the row states {key}"))
            })
        })
        .collect()
}

fn constraint_expressions(text: &str) -> Vec<String> {
    let xml = roxmltree::Document::parse(text).expect("Document.xml parses");
    xml.descendants()
        .filter(|node| {
            node.tag_name().name() == "Expression"
                && node
                    .attribute("path")
                    .is_some_and(|path| path.starts_with("Constraints["))
        })
        .filter_map(|node| node.attribute("expression").map(str::to_owned))
        .collect()
}

fn side(index: usize) -> Operand<cadmpeg_ir::design::ops::sketch::Planar> {
    Operand::Entity(entity_id(&format!("base-{index}")))
}

fn length(value: f64) -> Dimension<Length> {
    Dimension::Literal(Length::new(value).expect("a length"))
}

fn angle(value: f64) -> Dimension<Angle> {
    Dimension::Literal(Angle::new(value).expect("an angle"))
}

fn thickness() -> Thickness {
    Thickness::Symmetric(Dimension::Literal(
        PositiveLength::new(1.0).expect("a length"),
    ))
}

fn solid(boolean: Boolean) -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(boolean),
        ..SolidOutput::new()
    }
}

fn negated<T>(dimension: &Dimension<T>) -> Dimension<T> {
    let Dimension::Parameter(id) = dimension else {
        panic!("the dimension reads a parameter");
    };
    Dimension::Negated(id.clone())
}

fn assert_left_out(ir: &CadIr, type_name: &str) {
    let (text, losses) = document(ir);
    assert!(!holds(&text, type_name), "{type_name} is written");
    assert!(
        reports(&losses, FreecadLossCode::WriterFeatureNotTransferred),
        "{losses:#?}"
    );
}

// Holes.

fn drilled(edit: impl FnOnce(&mut Hole)) -> CadIr {
    drilled_at(vec![PlanarCurve::Point(point(5.0, 5.0))], edit)
}

/// The plate with a hole at the centers of `curves`.
fn drilled_at(curves: Vec<PlanarCurve>, edit: impl FnOnce(&mut Hole)) -> CadIr {
    let mut ir = plate();
    push_sketch(&mut ir, "centers", frame(UnitVector3::Z_AXIS), curves);
    let mut hole = Hole {
        extent: Some(Limit::Amount(length(4.0))),
        ..Hole::new(
            HolePositions::Points {
                points: picked(PickTarget::Sketch(sketch_id("centers"))),
                centers: None,
            },
            HoleShape::Bore(Bore {
                diameter: Some(Dimension::Literal(
                    PositiveLength::new(3.0).expect("a diameter"),
                )),
                ..Bore::new()
            }),
        )
    };
    edit(&mut hole);
    push_feature(&mut ir, "drill", FeatureOperation::Hole(Box::new(hole)));
    ir
}

#[test]
fn a_hole_reads_back_at_the_points_of_its_sketch() {
    let ir = drilled(|_| {});
    let (text, losses) = document(&ir);
    assert_eq!(
        property(&text, "PartDesign::Hole", "BaseProfileType", "value").as_deref(),
        Some("1")
    );
    assert!(!reports(
        &losses,
        FreecadLossCode::WriterFeatureNotTransferred
    ));
    let back = read_back(&ir);
    let centers = back
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Hole(hole) => match &hole.positions {
                HolePositions::Points { centers, .. } => centers.clone(),
                _ => None,
            },
            _ => None,
        })
        .expect("the hole reads its centers");
    assert_eq!(centers, BTreeSet::from([CenterSource::Points]));
}

fn circle(u: f64, v: f64) -> PlanarCurve {
    PlanarCurve::Circle {
        center: point(u, v),
        radius: PositiveLength::new(1.0).expect("a radius"),
    }
}

fn arc(u: f64, v: f64) -> PlanarCurve {
    PlanarCurve::Arc {
        center: point(u, v),
        radius: PositiveLength::new(1.0).expect("a radius"),
        start: Angle::new(0.0).expect("an angle"),
        end: Angle::new(1.0).expect("an angle"),
    }
}

fn read_hole(ir: &CadIr) -> Hole {
    let back = read_back(ir);
    let hole = (back.design.features.iter()).find_map(|feature| {
        if let FeatureOperation::Hole(hole) = &feature.definition.operation {
            Some(hole.as_ref().clone())
        } else {
            None
        }
    });
    hole.expect("the hole reads back")
}

#[test]
fn a_hole_stands_at_the_centers_that_it_selects() {
    use CenterSource::{Arcs, Circles, Points};
    for (sources, bits) in [
        (vec![Points], "1"),
        (vec![Circles], "2"),
        (vec![Arcs], "4"),
        (vec![Circles, Arcs], "6"),
    ] {
        let sources = BTreeSet::from_iter(sources);
        let curves = vec![
            PlanarCurve::Point(point(5.0, 5.0)),
            circle(8.0, 5.0),
            arc(12.0, 5.0),
        ];
        let ir = drilled_at(curves, |hole| {
            if let HolePositions::Points { centers, .. } = &mut hole.positions {
                *centers = Some(sources.clone());
            }
        });
        let (text, losses) = document(&ir);
        assert_eq!(
            property(&text, "PartDesign::Hole", "BaseProfileType", "value").as_deref(),
            Some(bits)
        );
        assert!(
            !reports(&losses, FreecadLossCode::WriterFeatureNotTransferred),
            "{losses:#?}"
        );
        let HolePositions::Points { centers, .. } = read_hole(&ir).positions else {
            panic!("the hole reads its centers");
        };
        assert_eq!(centers, Some(sources));
    }
}

#[test]
fn a_hole_without_a_center_is_left_out() {
    assert_left_out(
        &drilled_at(vec![circle(8.0, 5.0)], |_| {}),
        "PartDesign::Hole",
    );
}

#[test]
fn a_hole_at_one_of_two_circles_is_left_out() {
    let at_first = |curves| {
        drilled_at(curves, |hole| {
            hole.positions = HolePositions::Points {
                points: picked(PickTarget::SketchEntity(entity_id("centers-0"))),
                centers: None,
            };
        })
    };
    let (text, _) = document(&at_first(vec![circle(5.0, 5.0)]));
    assert!(holds(&text, "PartDesign::Hole"));
    assert_left_out(
        &at_first(vec![circle(5.0, 5.0), circle(8.0, 5.0)]),
        "PartDesign::Hole",
    );
}

#[test]
fn a_hole_drills_to_the_side_that_its_direction_states() {
    let toward = |x: f64, z: f64| {
        drilled(|hole| {
            let direction = UnitVector3::new(Vector3::new(x, 0.0, z)).expect("a direction");
            hole.direction = Some(construction(Vec::new(), Some(direction)));
        })
    };
    for (z, reversed) in [(1.0, "true"), (-1.0, "false")] {
        let ir = toward(0.0, z);
        let (text, losses) = document(&ir);
        assert_eq!(
            property(&text, "PartDesign::Hole", "Reversed", "value").as_deref(),
            Some(reversed)
        );
        assert!(!reports(
            &losses,
            FreecadLossCode::WriterDesignReadingAssumed
        ));
        let resolved = (read_hole(&ir).direction).and_then(|direction| direction.resolved);
        let read = Vector3::from(resolved.expect("the direction reads back"));
        assert!((read.z - z).abs() < 1e-9, "{read:?}");
    }
    assert_left_out(&toward(0.6, 0.8), "PartDesign::Hole");
    let (_, losses) = document(&drilled(|_| {}));
    assert!(reports(
        &losses,
        FreecadLossCode::WriterDesignReadingAssumed
    ));
}

#[test]
fn a_hole_keeps_the_end_from_which_its_depth_is_measured() {
    for (depth_to, stated) in [(DepthTo::Tip, "true"), (DepthTo::Shoulder, "false")] {
        let ir = drilled(|hole| {
            let HoleShape::Bore(bore) = &mut hole.shape else {
                panic!("the hole is a bore");
            };
            bore.bottom = Some(HoleBottom::DrillPoint {
                angle: Some(Dimension::Literal(
                    InteriorAngle::new(2.0).expect("an angle"),
                )),
                depth_to: Some(depth_to),
            });
        });
        let (text, _) = document(&ir);
        assert_eq!(
            property(&text, "PartDesign::Hole", "DrillForDepth", "value").as_deref(),
            Some(stated)
        );
    }
}

#[test]
fn the_view_shows_the_body_and_the_last_feature_of_a_history() {
    let ir = drilled(|_| {});
    let mut bytes = Vec::new();
    crate::FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the history is written")
        .write_to(&mut bytes)
        .expect("the archive writes");
    let names = |type_name: &str| {
        let text = document_text(bytes.clone());
        let xml = roxmltree::Document::parse(&text).expect("Document.xml parses");
        let objects = xml.descendants().filter(|node| {
            node.tag_name().name() == "Object" && node.attribute("type") == Some(type_name)
        });
        let names = objects.filter_map(|node| node.attribute("name").map(str::to_owned));
        names.collect::<Vec<_>>()
    };
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).expect("zip reads");
    let mut view = String::new();
    let mut entry = zip.by_name("GuiDocument.xml").expect("a view");
    std::io::Read::read_to_string(&mut entry, &mut view).expect("utf-8");
    let view = roxmltree::Document::parse(&view).expect("GuiDocument.xml parses");
    let shown = |name: &str| {
        let provider = view.descendants().find(|node| {
            node.tag_name().name() == "ViewProvider" && node.attribute("name") == Some(name)
        });
        provider.is_some_and(|provider| {
            (provider.descendants()).any(|node| node.attribute("value") == Some("true"))
        })
    };
    for type_name in ["PartDesign::Body", "PartDesign::Hole"] {
        let names = names(type_name);
        assert_eq!(names.len(), 1, "{type_name}");
        assert!(shown(&names[0]), "{type_name}");
    }
}

#[test]
fn a_product_and_the_body_of_its_history_have_an_origin_each() {
    let ir = drilled(|_| {});
    let mut bytes = Vec::new();
    crate::FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .expect("the history and the product are written")
        .write_to(&mut bytes)
        .expect("the archive writes");
    let text = document_text(bytes);
    assert_eq!(
        text.matches(r#"type="App::Origin""#).count(),
        ir.model.product_definitions.len() + 1
    );
    assert!(holds(&text, "PartDesign::Hole"));
}

#[test]
fn a_hole_reports_each_part_that_it_leaves_out() {
    let started = drilled(|hole| {
        hole.start = Some(picked(PickTarget::Feature(feature_id("pad"))));
    });
    let staged = drilled(|hole| {
        hole.series = vec![SeriesStage {
            parts: picked(PickTarget::Feature(feature_id("pad"))),
            hole: StageHole::PartFeature(feature_id("pad")),
        }];
    });
    let threaded = drilled(|hole| hole.thread = Some(ThreadSpec::new()));
    let tapered = drilled(|hole| {
        let HoleShape::Bore(bore) = &mut hole.shape else {
            panic!("the hole is a bore");
        };
        bore.taper = Some(Dimension::Literal(SlopeAngle::new(0.1).expect("a slope")));
    });
    for (ir, part) in [
        (started, "start face"),
        (staged, "series stages"),
        (threaded, "thread"),
        (tapered, "wall taper"),
    ] {
        let (text, losses) = document(&ir);
        assert!(holds(&text, "PartDesign::Hole"));
        let code = FreecadLossCode::WriterFeatureNotTransferred.note("").code;
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == code && loss.message.contains(part)),
            "{losses:#?}"
        );
    }
}

// What a feature states beside its operands.

fn feature<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Feature {
    let id = feature_id(key);
    (ir.design.features.iter_mut())
        .find(|feature| feature.id == id)
        .expect("the feature is there")
}

fn reports_part(losses: &[LossNote], part: &str) -> bool {
    let code = FreecadLossCode::WriterFeatureNotTransferred.note("").code;
    (losses.iter()).any(|loss| loss.code == code && loss.message.contains(part))
}

#[test]
fn the_loops_of_a_profile_state_whether_it_has_several_faces() {
    let quarter = || Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(angle(QUARTER))),
    };
    for (loops, written, reported) in [
        (None, "true", false),
        (Some(LoopNesting::Alternate), "true", false),
        (Some(LoopNesting::OneLevel), "false", false),
        (Some(LoopNesting::EveryLevel), "false", true),
    ] {
        let mut pad = plate();
        extrude(&mut pad, "pad").loops = loops;
        let mut revolution = turned(Boolean::NewBody, quarter());
        let operation = &mut feature(&mut revolution, "turn").definition.operation;
        let FeatureOperation::Revolve(revolve) = operation else {
            panic!("the feature is a revolution");
        };
        revolve.loops = loops;
        for (ir, type_name) in [
            (pad, "PartDesign::Pad"),
            (revolution, "PartDesign::Revolution"),
        ] {
            let (text, losses) = document(&ir);
            let stated = property(&text, type_name, "AllowMultiFace", "value");
            assert_eq!(stated.as_deref(), Some(written), "{type_name} {loops:?}");
            assert_eq!(reports_part(&losses, "inside the holes"), reported);
        }
    }
    let mut independent = plate();
    extrude(&mut independent, "pad").loops = Some(LoopNesting::Independent);
    assert_left_out(&independent, "PartDesign::Pad");
}

#[test]
fn a_feature_keeps_the_treatment_of_its_result() {
    let explicit = PositiveLength::new(0.25).expect("a tolerance");
    for (tolerance, written) in [
        (None, None),
        (Some(FuzzyTolerance::KernelDefault), Some("0")),
        (Some(FuzzyTolerance::Automatic), Some("-1")),
        (
            Some(FuzzyTolerance::Explicit(Dimension::Literal(explicit))),
            Some("0.25"),
        ),
    ] {
        let mut ir = plate();
        let definition = &mut feature(&mut ir, "pad").definition;
        definition.refine = Some(false);
        definition.fuzzy_tolerance = tolerance.clone();
        let (text, _) = document(&ir);
        let stated = |name: &str| property(&text, "PartDesign::Pad", name, "value");
        assert_eq!(stated("Refine").as_deref(), Some("false"));
        assert_eq!(stated("FuzzyTolerance").as_deref(), written);
        let read = read_back(&ir);
        let pad = (read.design.features.iter())
            .find(|feature| matches!(feature.definition.operation, FeatureOperation::Extrude(_)))
            .expect("the pad reads back");
        assert_eq!(pad.definition.refine, Some(false));
        assert_eq!(pad.definition.fuzzy_tolerance, tolerance);
    }
    let (text, _) = document(&plate());
    assert_eq!(property(&text, "PartDesign::Pad", "Refine", "value"), None);
}

#[test]
fn a_placed_or_conditional_feature_is_left_out() {
    let mut placed = plate();
    feature(&mut placed, "pad").placement =
        Some(Box::new(construction::<kinds::Frame>(Vec::new(), None)));
    assert_left_out(&placed, "PartDesign::Pad");

    let mut conditional = plate();
    let shown: Dimension<Length> = push_length(&mut conditional, "pad", "shown", 1.0);
    let Dimension::Parameter(id) = shown else {
        panic!("the dimension reads a parameter");
    };
    feature(&mut conditional, "pad").suppressed = Some(Dimension::Parameter(id));
    assert_left_out(&conditional, "PartDesign::Pad");
}

#[test]
fn a_written_feature_reports_what_its_object_does_not_hold() {
    let mut ir = plate();
    let pad = feature(&mut ir, "pad");
    pad.unstated = Some(Unstated::Members);
    pad.driven_by = Some(Driver::Feature(feature_id("other")));
    let pad = extrude(&mut ir, "pad");
    let integer = |value| NativeOption::Integer(Dimension::Literal(value));
    pad.native_options
        .insert(cadmpeg_ir::codec_name!("fcstd:InnerWireTaper"), integer(1));
    pad.source_settings
        .insert(cadmpeg_ir::codec_name!("sldprt:Merge"), integer(2));
    let (text, losses) = document(&ir);
    assert!(holds(&text, "PartDesign::Pad"));
    assert!(reports(
        &losses,
        FreecadLossCode::WriterDesignReadingAssumed
    ));
    assert!(reports_part(&losses, "the feature that drives it"));
    assert!(reports_part(
        &losses,
        "its settings fcstd:InnerWireTaper, sldprt:Merge"
    ));

    let mut ir = plate();
    extrude(&mut ir, "pad")
        .native_options
        .insert(cadmpeg_ir::codec_name!("fcstd:InnerWireTaper"), integer(0));
    let (_, losses) = document(&ir);
    assert!(!reports_part(&losses, "its settings"), "{losses:#?}");
}

// Extrusions.

#[test]
fn only_an_unread_length_is_a_start_offset() {
    let offset = |ir: &CadIr| {
        let (text, losses) = document(ir);
        let offset = property(&text, "PartDesign::Pad", "StartOffset", "value");
        assert_eq!(
            offset.is_some(),
            reports(&losses, FreecadLossCode::WriterDesignReadingAssumed)
        );
        offset
    };

    let mut symmetric = plate();
    let depth = push_length(&mut symmetric, "pad", "depth", 10.0);
    extrude(&mut symmetric, "pad").span = Some(Span::symmetric(depth, SymmetricMeasure::Total));
    assert_eq!(offset(&symmetric), None);

    let mut turned = plate();
    let _: Dimension<Length> = push_length(&mut turned, "pad", "turn", 1.0);
    turned
        .design
        .parameters
        .last_mut()
        .expect("the parameter is there")
        .kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    assert_eq!(offset(&turned), None);

    let mut raised = plate();
    let _: Dimension<Length> = push_length(&mut raised, "pad", "start", 2.0);
    assert_eq!(offset(&raised).as_deref(), Some("2"));
}

#[test]
fn an_extrusion_without_a_pad_form_is_left_out() {
    let mut drafted = plate();
    extrude(&mut drafted, "pad").draft = Some(ExtrudeDraft::new());
    let mut thin = plate();
    extrude(&mut thin, "pad").output.body = Some(BodyForm::Thin(ThinWall::new(thickness())));
    let mut sheet = plate();
    extrude(&mut sheet, "pad").output.body = Some(BodyForm::Sheet);
    for ir in [drafted, thin, sheet] {
        assert_left_out(&ir, "PartDesign::Pad");
    }
}

#[test]
fn a_cut_acts_on_the_body_its_targets_name() {
    let cut = |target: Option<Targets>| {
        let mut ir = plate();
        push_rectangle(&mut ir, "other", [40.0, 0.0], [50.0, 10.0]);
        push_extrusion(&mut ir, "boss", "other", Boolean::NewBody, 10.0);
        push_rectangle(&mut ir, "slot", [42.0, 2.0], [44.0, 4.0]);
        let boolean = Boolean::Apply {
            op: BooleanOp::Cut,
            targets: target,
        };
        push_extrusion(&mut ir, "cut", "slot", boolean, 5.0);
        ir
    };
    let result = |key: &str| {
        Some(Targets::Selected(picked(PickTarget::FeatureResult(
            feature_id(key),
        ))))
    };
    for target in [None, result("boss")] {
        let (text, losses) = document(&cut(target));
        assert!(holds(&text, "PartDesign::Pocket"));
        assert!(losses.is_empty(), "{losses:#?}");
    }
    assert_left_out(&cut(result("pad")), "PartDesign::Pocket");
    assert_left_out(&cut(Some(Targets::All)), "PartDesign::Pocket");

    let unread = cut(Some(Targets::unread(
        cadmpeg_ir::design::selection::Anchor::Input,
    )));
    let (text, losses) = document(&unread);
    assert!(holds(&text, "PartDesign::Pocket"));
    assert!(reports(
        &losses,
        FreecadLossCode::WriterDesignReadingAssumed
    ));
}

// Revolutions.

const QUARTER: f64 = std::f64::consts::FRAC_PI_2;
const EIGHTH: f64 = std::f64::consts::FRAC_PI_4;

/// The plate with a square turned about the model Y axis, by `span`.
fn turned(boolean: Boolean, span: Span<Angle>) -> CadIr {
    let mut ir = plate();
    push_rectangle(&mut ir, "ring", [5.0, 2.0], [8.0, 5.0]);
    let axis = AxisValue {
        origin: FinitePoint3::ZERO,
        direction: UnitVector3::Y_AXIS,
    };
    let revolve = Revolve {
        axis: Some(construction(Vec::new(), Some(axis))),
        span: Some(span),
        ..Revolve::new(
            picked(PickTarget::Sketch(sketch_id("ring"))),
            solid(boolean),
        )
    };
    push_feature(
        &mut ir,
        "turn",
        FeatureOperation::Revolve(Box::new(revolve)),
    );
    ir
}

/// The angles of a span: against the axis, along it, and the total of a
/// symmetric one.
fn angles(ir: &CadIr, span: &Span<Angle>) -> (Option<f64>, Option<f64>, Option<f64>) {
    let amount = |amount: &Dimension<Angle>| match amount {
        Dimension::Literal(value) => value.get(),
        Dimension::Parameter(id) => ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == *id)
            .and_then(|parameter| match &parameter.value {
                Some(ParameterValue::Number(value)) => Some(value.get()),
                _ => None,
            })
            .expect("the parameter holds a number"),
        Dimension::Negated(_) => panic!("an angle reads back without a sign"),
    };
    let limit = |limit: &Limit<Angle>| match limit {
        Limit::Amount(value) => Some(amount(value)),
        Limit::AtOrigin => None,
        other => panic!("the limit is an angle: {other:?}"),
    };
    match span {
        Span::Between { start, end } => (limit(start), limit(end), None),
        Span::Symmetric {
            amount: Some(total),
            measure: Some(SymmetricMeasure::Total),
            ..
        } => (None, None, Some(amount(total))),
        other @ Span::Symmetric { .. } => panic!("the span states its total: {other:?}"),
    }
}

#[test]
fn a_revolution_and_a_groove_read_back_their_angles() {
    let cut = || Boolean::Apply {
        op: BooleanOp::Cut,
        targets: None,
    };
    let join = || Boolean::Apply {
        op: BooleanOp::Join,
        targets: None,
    };
    for (boolean, type_name) in [
        (join(), "PartDesign::Revolution"),
        (cut(), "PartDesign::Groove"),
    ] {
        for (span, mode, midplane, expected) in [
            (
                Span::one_side(Limit::Amount(angle(QUARTER))),
                "0",
                "false",
                (None, Some(QUARTER), None),
            ),
            (
                Span::between(Limit::Amount(angle(EIGHTH)), Limit::Amount(angle(QUARTER))),
                "4",
                "false",
                (Some(EIGHTH), Some(QUARTER), None),
            ),
            (
                Span::symmetric(angle(EIGHTH), SymmetricMeasure::PerSide),
                "0",
                "true",
                (None, None, Some(QUARTER)),
            ),
        ] {
            let ir = turned(boolean.clone(), span);
            let (text, _) = document(&ir);
            let stated = |name: &str| property(&text, type_name, name, "value");
            assert_eq!(stated("Type").as_deref(), Some(mode));
            assert_eq!(stated("Midplane").as_deref(), Some(midplane));
            assert_eq!(stated("SideType"), None);

            let back = read_back(&ir);
            let revolve = back
                .design
                .features
                .iter()
                .find_map(|feature| match &feature.definition.operation {
                    FeatureOperation::Revolve(revolve) => Some(revolve),
                    _ => None,
                })
                .expect("the revolution reads back");
            assert_eq!(
                angles(&back, revolve.span.as_ref().expect("the span reads")),
                expected
            );
            let axis = revolve
                .axis
                .as_ref()
                .and_then(|axis| axis.resolved.as_ref());
            assert_eq!(axis.map(|axis| axis.direction), Some(UnitVector3::Y_AXIS));
        }
    }
}

#[test]
fn a_datum_line_already_holds_the_reversal_of_its_axis() {
    let mut ir = turned(
        Boolean::NewBody,
        Span::one_side(Limit::Amount(angle(QUARTER))),
    );
    let revolve = ir
        .design
        .features
        .iter_mut()
        .find_map(|feature| match &mut feature.definition.operation {
            FeatureOperation::Revolve(revolve) => Some(revolve),
            _ => None,
        })
        .expect("the revolution is there");
    revolve.axis.as_mut().expect("an axis").inputs = vec![ConstructionInput {
        reversed: Some(true),
        reference: Some(InputReference::Picks(picked(PickTarget::Principal {
            entity: PrincipalEntity::YAxis,
            container: None,
        }))),
        ..ConstructionInput::new()
    }];
    let (text, _) = document(&ir);
    let stated = |name: &str, key: &str| property(&text, "PartDesign::Revolution", name, key);
    assert_eq!(stated("Reversed", "value").as_deref(), Some("false"));
    assert_eq!(stated("Axis", "valueY").as_deref(), Some("1"));
}

#[test]
fn a_thin_or_sheet_revolution_is_left_out() {
    for body in [BodyForm::Thin(ThinWall::new(thickness())), BodyForm::Sheet] {
        let mut ir = turned(
            Boolean::NewBody,
            Span::one_side(Limit::Amount(angle(QUARTER))),
        );
        for feature in &mut ir.design.features {
            if let FeatureOperation::Revolve(revolve) = &mut feature.definition.operation {
                revolve.output.body = Some(body.clone());
            }
        }
        assert_left_out(&ir, "PartDesign::Revolution");
    }
}

// Planes.

fn coincident(target: PickTarget) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(picked(target))),
        ..ConstructionInput::new()
    }
}

fn xy_plane() -> PickTarget {
    PickTarget::Principal {
        entity: PrincipalEntity::XyPlane,
        container: None,
    }
}

fn plane_at(height: f64) -> PlaneValue {
    PlaneValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, height)).expect("a point"),
        normal: UnitVector3::Z_AXIS,
        x_axis: UnitVector3::X_AXIS,
    }
}

/// The plane 5 mm above the XY plane.
fn raised_plane() -> Construction<kinds::Plane> {
    let offset = ConstructionInput {
        reference: Some(InputReference::Picks(picked(xy_plane()))),
        ..unread_offset(length(5.0), None)
    };
    construction(vec![offset], Some(plane_at(5.0)))
}

fn push_datum(ir: &mut CadIr, key: &str, plane: Construction<kinds::Plane>) {
    push_feature(
        ir,
        key,
        FeatureOperation::Datum(Box::new(Datum::new(DatumElement::Plane(plane)))),
    );
}

fn mirrored(plane: Construction<kinds::Plane>) -> CadIr {
    let mut ir = plate();
    push_datum(&mut ir, "raised", raised_plane());
    let pattern = Pattern::new(
        PatternSeeds::Features {
            features: picked(PickTarget::FeatureResult(feature_id("pad"))),
            method: None,
        },
        PatternLayout::Mirror(MirrorLayout::new(plane)),
        PatternInstances::Implicit(Vec::new()),
    );
    push_feature(
        &mut ir,
        "mirror",
        FeatureOperation::Pattern(Box::new(pattern)),
    );
    ir
}

#[test]
fn a_mirror_takes_a_principal_plane_only_where_nothing_moves_it() {
    let (text, _) = document(&mirrored(construction(vec![coincident(xy_plane())], None)));
    assert!(!holds(&text, "PartDesign::Plane"));
    assert_eq!(
        property(&text, "PartDesign::Mirrored", "MirrorPlane", "value").as_deref(),
        Some("XY_Plane")
    );

    let picked_datum = coincident(PickTarget::Datum {
        feature: feature_id("raised"),
        part: None,
    });
    for plane in [raised_plane(), construction(vec![picked_datum], None)] {
        let (text, _) = document(&mirrored(plane));
        assert_eq!(
            property(&text, "PartDesign::Plane", "AttachmentOffset", "Pz").as_deref(),
            Some("5")
        );
    }
}

#[test]
fn an_offset_datum_plane_is_not_held_as_a_principal_plane() {
    let mut principal = plate();
    push_datum(
        &mut principal,
        "origin",
        construction(vec![coincident(xy_plane())], None),
    );
    let mut raised = plate();
    push_datum(&mut raised, "raised", raised_plane());
    for (ir, lost) in [(principal, false), (raised, true)] {
        let (_, losses) = document(&ir);
        assert_eq!(
            reports(&losses, FreecadLossCode::WriterFeatureNotTransferred),
            lost
        );
    }
}

#[test]
fn a_sketch_without_a_solved_frame_takes_the_solved_plane_it_picks() {
    let on = |input: ConstructionInput| {
        let mut ir = cube();
        push_datum(&mut ir, "raised", raised_plane());
        push_rectangle(&mut ir, "base", [0.0, 0.0], [20.0, 10.0]);
        push_extrusion(&mut ir, "pad", "base", Boolean::NewBody, 10.0);
        ir.design.sketches[0].plane = SketchPlane::Placed(Box::new(construction::<kinds::Frame>(
            vec![input],
            None::<FrameValue>,
        )));
        ir
    };
    let ir = on(coincident(PickTarget::Datum {
        feature: feature_id("raised"),
        part: None,
    }));
    let (text, losses) = document(&ir);
    assert_eq!(
        property(&text, "Sketcher::SketchObject", "Placement", "Pz").as_deref(),
        Some("5")
    );
    assert!(reports(
        &losses,
        FreecadLossCode::WriterDesignReadingAssumed
    ));

    let ir = on(ConstructionInput {
        reference: Some(InputReference::Picks(picked(xy_plane()))),
        ..unread_offset(length(5.0), None)
    });
    let (text, losses) = document(&ir);
    assert!(!holds(&text, "Sketcher::SketchObject"));
    assert!(reports(
        &losses,
        FreecadLossCode::WriterFeatureNotTransferred
    ));
}

// Constraints.

fn constrained(relation: SketchRelation<cadmpeg_ir::design::ops::sketch::Planar>) -> CadIr {
    let mut ir = plate();
    push_constraint(&mut ir, "base", "relation", relation);
    ir
}

fn distance(
    a: usize,
    b: usize,
    value: Dimension<Length>,
) -> SketchRelation<cadmpeg_ir::design::ops::sketch::Planar> {
    SketchRelation::Distance {
        a: side(a),
        b: side(b),
        along: None,
        doubled: None,
        sides: None,
        value,
    }
}

#[test]
fn a_line_on_an_axis_holds_both_ends() {
    let (text, losses) = document(&constrained(SketchRelation::Collinear {
        a: side(0),
        b: Operand::Frame(PrincipalEntity::XAxis),
    }));
    assert_eq!(rows(&text), [[13, 0, 1, -1], [13, 0, 2, -1]]);
    assert!(losses.is_empty(), "{losses:#?}");
}

#[test]
fn a_distance_between_lines_holds_them_parallel() {
    let (text, losses) = document(&constrained(distance(0, 2, length(10.0))));
    assert_eq!(rows(&text), [[6, 0, 1, 2], [4, 0, 0, 2]]);
    assert!(losses.is_empty(), "{losses:#?}");

    // The first end of side 0 is 20 mm from side 1, which it is square to.
    let (text, losses) = document(&constrained(distance(0, 1, length(20.0))));
    assert!(rows(&text).is_empty());
    assert!(reports(
        &losses,
        FreecadLossCode::WriterSketchConstraintNotTransferred
    ));
}

#[test]
fn a_constraint_binds_to_its_parameter_with_the_sign_of_its_value() {
    // From side 0 to side 1 is a quarter turn counterclockwise.
    for (from, to, negate, expected) in [
        (0, 1, false, "Parameters.turn_base"),
        (0, 1, true, "-(-Parameters.turn_base)"),
        (1, 0, false, "-(Parameters.turn_base)"),
        (1, 0, true, "-Parameters.turn_base"),
    ] {
        let mut ir = plate();
        let turn = push_length::<Angle>(&mut ir, "base", "turn", QUARTER);
        ir.design
            .parameters
            .last_mut()
            .expect("the parameter is there")
            .kind = Some(ValueKind::Quantity(Quantity::ANGLE));
        push_constraint(
            &mut ir,
            "base",
            "angle",
            SketchRelation::Angle {
                between: AngleOperands::Between([side(from), side(to)]),
                sector: None,
                value: if negate { negated(&turn) } else { turn },
            },
        );
        let (text, _) = document(&ir);
        assert_eq!(constraint_expressions(&text), [expected]);
    }

    for (negate, expected) in [
        (false, "Parameters.gap_base"),
        (true, "-(-Parameters.gap_base)"),
    ] {
        let mut ir = plate();
        let gap = push_length(&mut ir, "base", "gap", 10.0);
        let value = if negate { negated(&gap) } else { gap };
        push_constraint(&mut ir, "base", "distance", distance(0, 2, value));
        let (text, _) = document(&ir);
        assert_eq!(constraint_expressions(&text), [expected]);
    }
}
