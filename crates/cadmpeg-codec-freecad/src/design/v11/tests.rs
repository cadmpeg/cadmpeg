// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{FeatureOperation, FuzzyTolerance, OperationFamily};
use cadmpeg_ir::design::ops::assembly::{Place, PlacementBase};
use cadmpeg_ir::design::ops::body::ScaleFactors;
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_ir::design::projection::restated::Restater;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::test_support::test_archive::{archive, archive_entries, assert_valid_document};
use crate::FcstdCodec;

mod joints;

const DESIGN_HISTORY: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/design_history.FCStd"
));
const FUZZY_STORED: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/named_constraint_1.1.4_N10a.FCStd"
));
const CORE_OPERATIONS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/core_operations.FCStd"
));
const BINARY_EXACT_SHAPE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/binary_exact_shape.FCStd"
));

fn decode(bytes: &[u8], depth: DecodeDepth) -> CadIr {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                depth,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    decoded.ir().clone()
}

fn root_bodies(ir: &CadIr) -> BTreeSet<String> {
    ir.model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap()
        .bodies
        .iter()
        .map(|body| body.as_str().to_owned())
        .collect()
}

fn feature(id: &str) -> Member {
    Member::Feature(cadmpeg_ir::features::FeatureId::mint(id).unwrap())
}

const GROUP: &str = "fcstd:design:container#document:group";

/// The CADIR write of `ir` read back, and each record id an `arena.omitted`
/// loss of the write names.
pub(super) fn cadir_round_trip(ir: &CadIr) -> (CadIr, BTreeSet<String>) {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
    let plan = CadirEncoder.plan(EncodeInput::new(ir, None)).unwrap();
    let omitted = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "arena.omitted")
        .filter_map(|loss| loss.message.split_once("omitted: "))
        .flat_map(|(_, ids)| ids.split(", ").map(str::to_owned))
        .collect();
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded).unwrap();
    let written = CadIr::from_json(std::str::from_utf8(&encoded).unwrap()).unwrap();
    (written, omitted)
}

/// The members of the scope's root `Group`.
fn group_members(ir: &CadIr) -> BTreeSet<Member> {
    let Some(Container::Unordered {
        kind: UnorderedKind::Group,
        members,
        ..
    }) = ir
        .design
        .containers
        .iter()
        .find(|container| container.id().as_str() == GROUP)
    else {
        panic!("{:?}", ir.design.containers);
    };
    assert!(ir.design.scopes[0]
        .roots
        .iter()
        .any(|root| root.as_str() == GROUP));
    members.clone()
}

#[test]
fn a_partdesign_body_is_an_ordered_body_container_at_its_tip() {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(DESIGN_HISTORY), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let design = &ir.design;
    let [scope] = design.scopes.as_slice() else {
        panic!("one scope: {:?}", design.scopes);
    };
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(scope.definition, root.id);
    let body = design
        .containers
        .iter()
        .find(|container| container.id().as_str() == "fcstd:design:container#Body")
        .unwrap();
    let Container::Ordered {
        kind,
        members,
        rollback,
        ..
    } = body
    else {
        panic!("{body:?}");
    };
    assert_eq!(*kind, OrderedKind::Body);
    assert_eq!(
        members.as_slice(),
        [
            "fcstd:design:feature#PadSketch",
            "fcstd:design:feature#Pad",
            "fcstd:design:feature#PocketSketch",
            "fcstd:design:feature#Pocket",
            "fcstd:design:feature#Fillet",
        ]
        .map(feature)
    );
    assert_eq!(*rollback, Some(Rollback::End));
    assert_eq!(scope.roots.as_slice(), [body.id().clone()]);
    assert_eq!(design.containers.len(), 1);
    let [current] = scope.current.as_slice() else {
        panic!("{:?}", scope.current);
    };
    assert_eq!(
        current.at,
        Position::After(feature("fcstd:design:feature#Fillet"))
    );
    assert_eq!(current.bodies, root.bodies);
    assert!(current.bodies[0]
        .as_str()
        .starts_with("fcstd:model:body#Body:Shape:"));
    let sketch = design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#PadSketch")
        .unwrap();
    let FeatureOperation::Sketch(sketch) = &sketch.definition.operation else {
        panic!("{:?}", sketch.definition.operation);
    };
    assert_eq!(sketch.as_str(), "fcstd:design:sketch#PadSketch");
    assert!(design.sketches.iter().any(|record| record.id == *sketch));
}

#[test]
fn pad_and_pocket_state_their_profiles_and_bound_extents() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let ir = decode(DESIGN_HISTORY, DecodeDepth::Design);
    for (name, sketch_name, length, reversed) in [
        ("Pad", "PadSketch", 10.0, false),
        ("Pocket", "PocketSketch", 6.0, true),
    ] {
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap();
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("{name}: {:?}", feature.definition.operation);
        };
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("{name}: {:?}", extrude.profile);
        };
        assert!(
            matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id.as_str() == format!("fcstd:design:sketch#{sketch_name}")))
        );
        assert!(
            matches!(extrude.direction, Some(ExtrudeDirection::ProfileNormal { reversed: Some(Dimension::Literal(value)) }) if value == reversed)
        );
        let Some(Span::Between { start, end }) = &extrude.span else {
            panic!("{name}: {:?}", extrude.span);
        };
        assert!(matches!(start.as_ref(), Limit::AtOrigin));
        let Limit::Amount(Dimension::Parameter(parameter)) = end.as_ref() else {
            panic!("{name}: {end:?}");
        };
        let parameter = ir
            .design
            .parameters
            .iter()
            .find(|value| value.id == *parameter)
            .unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some("Length")
        );
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(value)) if (value.get() - length).abs() < 1e-9)
        );
        match name {
            "Pad" => assert!(matches!(extrude.output.boolean, Some(Boolean::NewBody))),
            _ => assert!(matches!(
                extrude.output.boolean,
                Some(Boolean::Apply {
                    op: BooleanOp::Cut,
                    ..
                })
            )),
        }
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn patterns_preserve_nonuniform_and_composite_runs() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{CompositeStage, PatternLayout, Spacing};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="3"><Object type="PartDesign::Feature" name="Seed"/><Object type="PartDesign::LinearPattern" name="Custom"/><Object type="PartDesign::LinearPattern" name="TwoAxis"/></Objects><ObjectData Count="3"><Object name="Seed"><Properties Count="0"/></Object>
<Object name="Custom"><Properties Count="6"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="Offset" type="App::PropertyLength"><Float value="5"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property><Property name="Spacings" type="App::PropertyFloatList"><FloatList file="Spacings"/></Property></Properties></Object>
<Object name="TwoAxis"><Properties Count="7"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="4"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property><Property name="Direction2" type="App::PropertyVector"><PropertyVector valueX="0" valueY="1" valueZ="0"/></Property><Property name="Length2" type="App::PropertyLength"><Float value="6"/></Property><Property name="Occurrences2" type="App::PropertyIntegerConstraint"><Integer value="3"/></Property></Properties></Object></ObjectData></Document>"#;
    let mut spacings = Vec::new();
    spacings.extend_from_slice(&2_u32.to_le_bytes());
    for value in [2.0_f64, 7.0] {
        spacings.extend_from_slice(&value.to_le_bytes());
    }
    let ir = decode(
        &archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Spacings", &spacings),
        ]),
        DecodeDepth::Design,
    );
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap()
            .definition
            .operation
    };
    let FeatureOperation::Pattern(pattern) = operation("#Custom") else {
        panic!("custom")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    let Spacing::List(intervals) = &layout.first.run.spacing else {
        panic!("intervals")
    };
    assert!(
        matches!(intervals.as_slice(), [Dimension::Literal(a), Dimension::Literal(b)] if a.get() == 2.0 && b.get() == 7.0)
    );
    let FeatureOperation::Pattern(pattern) = operation("#TwoAxis") else {
        panic!("two-axis")
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Composite(stages) if matches!(stages.as_slice(), [CompositeStage::Linear(_), CompositeStage::Linear(_)]))
    );
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);

    let mut uniform = Vec::new();
    uniform.extend_from_slice(&2_u32.to_le_bytes());
    for value in [5.0_f64, 5.0] {
        uniform.extend_from_slice(&value.to_le_bytes());
    }
    let ir = decode(
        &archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("Spacings", &uniform),
        ]),
        DecodeDepth::Design,
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Custom"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    assert!(
        matches!(layout.first.run.spacing, Spacing::Pitch { pitch: Dimension::Literal(value), .. } if value.get() == 5.0)
    );
}

#[test]
fn patterns_state_seeds_runs_and_reference_geometry() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::body::PatternSeeds;
    use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="6"><Object type="PartDesign::Feature" name="Seed"/><Object type="PartDesign::Plane" name="Plane"/><Object type="PartDesign::LinearPattern" name="Linear"/><Object type="PartDesign::PolarPattern" name="Polar"/><Object type="PartDesign::Mirrored" name="Mirror"/><Object type="PartDesign::Scaled" name="Scale"/></Objects><ObjectData Count="6">
<Object name="Seed"><Properties Count="0"/></Object><Object name="Plane"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Linear"><Properties Count="4"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="12"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="4"/></Property></Properties></Object>
<Object name="Polar"><Properties Count="4"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property></Properties></Object>
<Object name="Mirror"><Properties Count="2"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="Plane" count="1"><Sub value=""/></LinkSub></Property></Properties></Object>
<Object name="Scale"><Properties Count="3"><Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property><Property name="Factor" type="App::PropertyFloat"><Float value="2"/></Property><Property name="Occurrences" type="App::PropertyInteger"><Integer value="3"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap()
            .definition
            .operation
    };
    for name in ["#Linear", "#Polar", "#Mirror", "#Scale"] {
        let FeatureOperation::Pattern(pattern) = operation(name) else {
            panic!("{name}")
        };
        let PatternSeeds::Features { features, .. } = &pattern.seeds else {
            panic!("seeds")
        };
        assert!(
            matches!(&features.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Seed")))
        );
    }
    let FeatureOperation::Pattern(pattern) = operation("#Linear") else {
        unreachable!()
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    assert!(matches!(
        layout.first.run.spacing,
        Spacing::Span {
            count: Dimension::Parameter(_),
            span: Dimension::Parameter(_)
        }
    ));
    let FeatureOperation::Pattern(pattern) = operation("#Polar") else {
        unreachable!()
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Circular(layout) if matches!(layout.angular.spacing, Spacing::Span { count: Dimension::Parameter(_), span: Dimension::Parameter(_) }))
    );
    let FeatureOperation::Pattern(pattern) = operation("#Mirror") else {
        unreachable!()
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Mirror(layout) if !layout.plane.inputs.is_empty())
    );
    let FeatureOperation::Pattern(pattern) = operation("#Scale") else {
        unreachable!()
    };
    assert!(
        matches!(&pattern.layout, PatternLayout::Scale(layout) if matches!(layout.factor, Dimension::Parameter(_)))
    );
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);

    let offset_mode = document.replace(
        "<Object name=\"Linear\"><Properties Count=\"4\">",
        "<Object name=\"Linear\"><Properties Count=\"6\"><Property name=\"Mode\" type=\"App::PropertyEnumeration\"><Integer value=\"1\"/></Property><Property name=\"Offset\" type=\"App::PropertyLength\"><Float value=\"4\"/></Property>",
    );
    let ir = decode(&archive(&offset_mode), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Linear"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear")
    };
    let Spacing::Pitch {
        pitch: Dimension::Parameter(id),
        ..
    } = &layout.first.run.spacing
    else {
        panic!("offset pitch")
    };
    assert_eq!(
        ir.design
            .parameters
            .iter()
            .find(|p| p.id == *id)
            .unwrap()
            .name
            .as_ref()
            .unwrap()
            .as_str(),
        "Offset"
    );
}

#[test]
fn hole_states_counterdrill_thread_and_depth() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::{
        DepthTo, HoleBottom, HoleHead, HolePositions, HoleShape, ThreadLength,
    };
    use cadmpeg_ir::design::ops::shared::Limit;
    use cadmpeg_ir::design::options::Hand;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Locations"/><Object type="PartDesign::Hole" name="Hole"/></Objects><ObjectData Count="2">
<Object name="Locations"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Hole"><Properties Count="19"><Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property><Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="7"/></Property><Property name="Diameter" type="App::PropertyLength"><Float value="6.8"/></Property><Property name="HoleCutType" type="App::PropertyEnumeration"><Integer value="3"/></Property><Property name="HoleCutDiameter" type="App::PropertyLength"><Float value="12"/></Property><Property name="HoleCutDepth" type="App::PropertyLength"><Float value="2"/></Property><Property name="HoleCutCountersinkAngle" type="App::PropertyAngle"><Float value="90"/></Property><Property name="DepthType" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="DrillPoint" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="DrillPointAngle" type="App::PropertyAngle"><Float value="118"/></Property><Property name="DrillForDepth" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Tapered" type="App::PropertyBool"><Bool value="true"/></Property><Property name="TaperedAngle" type="App::PropertyAngle"><Float value="60"/></Property><Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="ThreadSize" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="M8"/></CustomEnumList></Property><Property name="Threaded" type="App::PropertyBool"><Bool value="true"/></Property><Property name="ThreadPitch" type="App::PropertyLength"><Float value="1.25"/></Property><Property name="ThreadDirection" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="ThreadDepthType" type="App::PropertyEnumeration"><Integer value="0"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Hole"))
        .unwrap();
    let FeatureOperation::Hole(value) = &feature.definition.operation else {
        panic!("hole")
    };
    let HolePositions::Points { points, centers } = &value.positions else {
        panic!("positions")
    };
    assert!(
        matches!(&points.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(id) if id.as_str().ends_with("#Locations")))
    );
    assert_eq!(centers.as_ref().unwrap().len(), 3);
    assert!(matches!(value.extent, Some(Limit::ThroughAll)));
    let HoleShape::Bore(bore) = &value.shape else {
        panic!("bore")
    };
    assert!(matches!(bore.diameter, Some(Dimension::Parameter(_))));
    assert!(matches!(bore.head, Some(HoleHead::Counterdrill { .. })));
    assert!(matches!(
        bore.bottom,
        Some(HoleBottom::DrillPoint {
            depth_to: Some(DepthTo::Tip),
            ..
        })
    ));
    assert!(
        matches!(bore.taper, Some(Dimension::Literal(angle)) if (angle.get() - 30f64.to_radians()).abs() < 1e-9)
    );
    let thread = value.thread.as_ref().unwrap();
    assert_eq!(thread.hand, Some(Hand::Left));
    assert!(matches!(thread.length, Some(ThreadLength::Full)));
    assert!(thread.standard.as_ref().unwrap().size.is_some());
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
    let clearance = document
        .replace("Count=\"19\">", "Count=\"21\"><Property name=\"Depth\" type=\"App::PropertyLength\"><Float value=\"10\"/></Property><Property name=\"Reversed\" type=\"App::PropertyBool\"><Bool value=\"true\"/></Property>")
        .replace("name=\"BaseProfileType\" type=\"App::PropertyInteger\"><Integer value=\"7\"", "name=\"BaseProfileType\" type=\"App::PropertyInteger\"><Integer value=\"2\"")
        .replace("name=\"HoleCutType\" type=\"App::PropertyEnumeration\"><Integer value=\"3\"", "name=\"HoleCutType\" type=\"App::PropertyEnumeration\"><Integer value=\"0\"")
        .replace("name=\"DepthType\" type=\"App::PropertyEnumeration\"><Integer value=\"1\"", "name=\"DepthType\" type=\"App::PropertyEnumeration\"><Integer value=\"0\"")
        .replace("name=\"Threaded\" type=\"App::PropertyBool\"><Bool value=\"true\"", "name=\"Threaded\" type=\"App::PropertyBool\"><Bool value=\"false\"")
        .replace("name=\"Tapered\" type=\"App::PropertyBool\"><Bool value=\"true\"", "name=\"Tapered\" type=\"App::PropertyBool\"><Bool value=\"false\"");
    let ir = decode(&archive(&clearance), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Hole"))
        .unwrap();
    let FeatureOperation::Hole(value) = &feature.definition.operation else {
        panic!("clearance hole")
    };
    assert!(value.standard.is_some() && value.thread.is_none());
    assert!(matches!(
        value.extent,
        Some(Limit::Amount(Dimension::Parameter(_)))
    ));
    assert!(
        matches!(&value.shape, HoleShape::Bore(bore) if matches!(bore.head, Some(HoleHead::Plain)) && bore.taper.is_none())
    );
    assert!(
        value
            .direction
            .as_ref()
            .unwrap()
            .resolved
            .unwrap()
            .as_raw()
            .z
            > 0.0
    );
    let blank = document.replace("<Enum value=\"M8\"/>", "<Enum value=\"\"/>");
    let ir = decode(&archive(&blank), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Hole"))
        .unwrap();
    let FeatureOperation::Hole(value) = &feature.definition.operation else {
        panic!("hole")
    };
    assert!(matches!(
        value
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:ThreadSize")),
        Some(cadmpeg_ir::design::options::NativeOption::Blank(_))
    ));
}

#[test]
fn draft_states_faces_neutral_plane_pull_and_angle() {
    use cadmpeg_ir::design::construction::{InputReference, Relation};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::DraftAngle;
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="Part::Box" name="Base"/><Object type="PartDesign::Plane" name="Neutral"/><Object type="PartDesign::Line" name="Pull"/><Object type="PartDesign::Draft" name="Draft"/></Objects><ObjectData Count="4">
<Object name="Base"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property></Properties></Object>
<Object name="Neutral"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Pull"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476"/></Property></Properties></Object>
<Object name="Draft"><Properties Count="5"><Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1 Face3"/></LinkSub></Property><Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="Neutral" count="1"><Sub value=""/></LinkSub></Property><Property name="PullDirection" type="App::PropertyLinkSub"><LinkSub value="Pull" count="1"><Sub value=""/></LinkSub></Property><Property name="Angle" type="App::PropertyAngle"><Float value="5"/></Property><Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Draft"))
        .unwrap();
    let FeatureOperation::Draft(value) = &feature.definition.operation else {
        panic!("draft")
    };
    assert_eq!(value.sets.len(), 1);
    let faces = value.sets[0].faces.as_ref().unwrap();
    assert!(faces
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|n| n.ends_with(":Base")));
    assert!(matches!(
        &value.sets[0].angle,
        Some(DraftAngle::One(Dimension::Negated(_)))
    ));
    let plane = value.neutral.as_ref().unwrap();
    assert!(
        matches!(&plane.inputs[0].reference, Some(InputReference::Picks(picks)) if picks.native.as_ref().unwrap().iter().any(|n| n.ends_with(":NeutralPlane")))
    );
    let pull = value.pull.as_ref().unwrap();
    assert!(
        matches!(&pull.inputs[0].role, Some(role) if matches!(role.relation, Relation::Parallel))
    );
    assert!((pull.resolved.unwrap().as_raw().y + 1.0).abs() < 1e-9);
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn body_boolean_uses_input_target_and_keeps_tool_selection() {
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="PartDesign::Body" name="Body"/><Object type="Part::Feature" name="Base"/><Object type="Part::Feature" name="Tool"/><Object type="PartDesign::Boolean" name="Boolean"/></Objects><ObjectData Count="4">
<Object name="Body"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Base"/><Link value="Boolean"/></LinkList></Property></Properties></Object>
<Object name="Base"><Properties Count="0"/></Object><Object name="Tool"><Properties Count="0"/></Object>
<Object name="Boolean"><Properties Count="3"><Property name="BaseFeature" type="App::PropertyLink"><Link value="Base"/></Property><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Tool"/></LinkList></Property><Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Boolean"))
        .unwrap();
    let FeatureOperation::Combine(value) = &feature.definition.operation else {
        panic!("boolean")
    };
    assert_eq!(value.op, Some(BooleanOp::Cut));
    let target = value.target.as_ref().unwrap();
    assert!(matches!(target.at, Anchor::Input));
    assert!(matches!(value.tools.at, Anchor::Current));
    assert!(
        matches!(&target.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Base")))
    );
    assert!(
        matches!(&value.tools.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#Tool")))
    );
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn boolean_combines_state_target_and_ordered_tools() {
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let box_properties = r#"<Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>"#;
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="5"><Object type="Part::Box" name="A"/><Object type="Part::Box" name="B"/><Object type="Part::Box" name="C"/><Object type="Part::Cut" name="Cut"/><Object type="Part::MultiFuse" name="Fuse"/></Objects><ObjectData Count="5">
<Object name="A"><Properties Count="3">{box_properties}</Properties></Object><Object name="B"><Properties Count="3">{box_properties}</Properties></Object><Object name="C"><Properties Count="3">{box_properties}</Properties></Object>
<Object name="Cut"><Properties Count="2"><Property name="Base" type="App::PropertyLink"><Link value="A"/></Property><Property name="Tool" type="App::PropertyLink"><Link value="B"/></Property></Properties></Object>
<Object name="Fuse"><Properties Count="1"><Property name="Shapes" type="App::PropertyLinkList"><LinkList count="3"><Link value="A"/><Link value="C"/><Link value="B"/></LinkList></Property></Properties></Object></ObjectData></Document>"#
    );
    let ir = decode(&archive(&document), DecodeDepth::Design);
    for (name, op, expected) in [
        ("#Cut", BooleanOp::Cut, vec!["#B"]),
        ("#Fuse", BooleanOp::Join, vec!["#A", "#C", "#B"]),
    ] {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap();
        let FeatureOperation::Combine(value) = &feature.definition.operation else {
            panic!("{name}")
        };
        assert_eq!(value.op, Some(op));
        assert_eq!(value.tools_after, Some(ToolDisposition::Kept));
        if name == "#Cut" {
            let Picks::Named(target) = &value.target.as_ref().unwrap().picks else {
                panic!("target")
            };
            assert!(
                matches!(&target.as_slice()[0].target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#A"))
            );
        } else {
            assert!(value.target.is_none());
        }
        let Picks::Named(tools) = &value.tools.picks else {
            panic!("tools")
        };
        assert_eq!(tools.as_slice().len(), expected.len());
        for (picked, suffix) in tools.as_slice().iter().zip(expected) {
            assert!(
                matches!(&picked.target, PickTarget::FeatureResult(id) if id.as_str().ends_with(suffix))
            );
        }
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn primitive_shapes_preserve_their_released_forms() {
    use cadmpeg_ir::design::ops::swept::PrimitiveShape;
    use std::fmt::Write as _;
    let shapes = [
        ("Cylinder", "Radius=2 Height=5 Angle=180"),
        ("Cone", "Radius1=3 Radius2=0 Height=6 Angle=270"),
        ("Sphere", "Radius=4 Angle1=-60 Angle2=60 Angle3=180"),
        (
            "Ellipsoid",
            "Radius1=4 Radius2=3 Radius3=2 Angle1=-60 Angle2=60 Angle3=180",
        ),
        (
            "Torus",
            "Radius1=8 Radius2=2 Angle1=-60 Angle2=60 Angle3=180",
        ),
        ("Prism", "Polygon=6 Circumradius=3 Height=5"),
        (
            "Wedge",
            "Xmin=0 Ymin=0 Zmin=0 X2min=1 Z2min=1 Xmax=4 Ymax=5 Zmax=6 X2max=3 Z2max=4",
        ),
    ];
    let mut objects = String::new();
    let mut data = String::new();
    for (name, values) in shapes {
        write!(objects, "<Object type=\"Part::{name}\" name=\"{name}\"/>").unwrap();
        write!(data, "<Object name=\"{name}\"><Properties>").unwrap();
        for entry in values.split_whitespace() {
            let (key, value) = entry.split_once('=').unwrap();
            if key == "Polygon" {
                write!(data, "<Property name=\"{key}\" type=\"App::PropertyInteger\"><Integer value=\"{value}\"/></Property>").unwrap();
            } else {
                let kind = if key.starts_with("Angle") {
                    "Angle"
                } else {
                    "Length"
                };
                write!(data, "<Property name=\"{key}\" type=\"App::Property{kind}\"><Float value=\"{value}\"/></Property>").unwrap();
            }
        }
        data.push_str("</Properties></Object>");
    }
    let document = format!("<Document SchemaVersion=\"4\" FileVersion=\"1\"><Objects>{objects}</Objects><ObjectData>{data}</ObjectData></Document>");
    let ir = decode(&archive(&document), DecodeDepth::Design);
    for (name, _) in shapes {
        let feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(&format!("#{name}")))
            .unwrap();
        let FeatureOperation::Primitive(value) = &feature.definition.operation else {
            panic!("{name}")
        };
        assert!(matches!(
            (name, &value.shape),
            ("Cylinder", PrimitiveShape::Cylinder { .. })
                | ("Cone", PrimitiveShape::Cone { .. })
                | ("Sphere", PrimitiveShape::Sphere { .. })
                | ("Ellipsoid", PrimitiveShape::Ellipsoid { .. })
                | ("Torus", PrimitiveShape::Torus { .. })
                | ("Prism", PrimitiveShape::Prism { .. })
                | ("Wedge", PrimitiveShape::Wedge { .. })
        ));
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn primitives_and_lofts_state_released_operands() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::swept::{PrimitiveShape, SectionForm};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="Sketcher::SketchObject" name="S1"/><Object type="Sketcher::SketchObject" name="S2"/><Object type="Part::Box" name="Box"/><Object type="Part::Loft" name="Loft"/></Objects>
<ObjectData Count="4"><Object name="S1"><Properties Count="0"/></Object><Object name="S2"><Properties Count="0"/></Object>
<Object name="Box"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="20"/></Property><Property name="Height" type="App::PropertyLength"><Float value="30"/></Property></Properties></Object>
<Object name="Loft"><Properties Count="4"><Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="S1"/><Link value="S2"/></LinkList></Property><Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Ruled" type="App::PropertyBool"><Bool value="true"/></Property><Property name="MaxDegree" type="App::PropertyInteger"><Integer value="7"/></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str().ends_with(name))
            .unwrap()
            .definition
            .operation
    };
    let FeatureOperation::Primitive(value) = operation("#Box") else {
        panic!("box")
    };
    let PrimitiveShape::Box { size } = &value.shape else {
        panic!("box dimensions")
    };
    for (amount, expected) in size.iter().zip([10.0, 20.0, 30.0]) {
        let actual = match amount {
            Dimension::Literal(value) => value.get(),
            Dimension::Parameter(id) => match ir
                .design
                .parameters
                .iter()
                .find(|p| p.id == *id)
                .unwrap()
                .value
            {
                Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => value.get(),
                _ => panic!("missing size"),
            },
            Dimension::Negated(_) => panic!("unexpected sign"),
        };
        assert_eq!(actual, expected);
    }
    let FeatureOperation::Loft(value) = operation("#Loft") else {
        panic!("loft")
    };
    assert_eq!(value.sections.len(), 2);
    for (section, suffix) in value.sections.iter().zip(["#S1", "#S2"]) {
        let SectionForm::Profile(selection) = &section.form else {
            panic!("section")
        };
        assert!(
            matches!(&selection.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(id) if id.as_str().ends_with(suffix)))
        );
    }
    assert!(matches!(value.shape.ruled, Some(Dimension::Literal(true))));
    let Some(Dimension::Parameter(degree)) = &value.shape.max_degree else {
        panic!("max degree")
    };
    assert!(matches!(
        ir.design
            .parameters
            .iter()
            .find(|p| p.id == *degree)
            .unwrap()
            .value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Integer(7))
    ));
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn part_extrusion_states_both_lengths() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="9">
<Property name="Base" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
<Property name="LengthFwd" type="App::PropertyLength"><Float value="6"/></Property>
<Property name="LengthRev" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
<Property name="TaperAngle" type="App::PropertyAngle"><Float value="5"/></Property>
<Property name="TaperAngleRev" type="App::PropertyAngle"><Float value="3"/></Property>
<Property name="InnerWireTaper" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="FaceMakerClass" type="App::PropertyString"><String value="Part::FaceMakerUnified"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = &ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Extrusion"))
        .unwrap()
        .definition
        .operation;
    let FeatureOperation::Extrude(value) = operation else {
        panic!("{operation:?}")
    };
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("{:?}", value.span)
    };
    assert!(matches!(
        value.draft.as_ref().and_then(|d| d.holes.as_ref()),
        Some(cadmpeg_ir::design::ops::swept::HoleDraft::WithRegion)
    ));
    assert!(value
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("fcstd:FaceMakerClass")));
    for (limit, expected) in [(start.as_ref(), 2.0), (end.as_ref(), 6.0)] {
        let Limit::Amount(amount) = limit else {
            panic!("{limit:?}")
        };
        let number = match amount {
            Dimension::Literal(value) => value.get(),
            Dimension::Parameter(id) => match ir
                .design
                .parameters
                .iter()
                .find(|p| p.id == *id)
                .unwrap()
                .value
            {
                Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) => value.get(),
                _ => panic!("missing length"),
            },
            Dimension::Negated(_) => panic!("{amount:?}"),
        };
        assert_eq!(number, expected);
    }
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);
}

#[test]
fn two_sided_pad_binds_each_positive_extent() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::parameter::ParameterValue;

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Pad" name="Pad"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Pad"><Properties Count="9">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="SideType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
<Property name="Length" type="App::PropertyLength"><Float value="6"/></Property>
<Property name="Length2" type="App::PropertyLength"><Float value="2"/></Property>
<Property name="UseCustomVector" type="App::PropertyBool"><Bool value="true"/></Property>
<Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property>
<Property name="Type2" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="TaperAngle" type="App::PropertyAngle"><Float value="5"/></Property>
<Property name="TaperAngle2" type="App::PropertyAngle"><Float value="3"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = &ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#Pad")
        .unwrap()
        .definition
        .operation;
    let FeatureOperation::Extrude(value) = operation else {
        panic!("{operation:?}");
    };
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("{:?}", value.span);
    };
    for (limit, name, expected) in [
        (start.as_ref(), "Length2", 2.0),
        (end.as_ref(), "Length", 6.0),
    ] {
        let Limit::Amount(Dimension::Parameter(id)) = limit else {
            panic!("{limit:?}");
        };
        let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(name)
        );
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(value)) if value.get() == expected)
        );
    }
    let draft = value.draft.as_ref().expect("two-sided draft");
    for (angle, name) in [(&draft.end, "TaperAngle"), (&draft.start, "TaperAngle2")] {
        let Some(Dimension::Negated(id)) = angle else {
            panic!("{angle:?}");
        };
        let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(name)
        );
    }
}

#[test]
fn revolution_keeps_axis_and_two_bound_angles() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::parameter::ParameterValue;

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Revolution" name="Sweep"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Sweep"><Properties Count="6">
<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
<Property name="Axis" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="2"/></Property>
<Property name="Type" type="App::PropertyEnumeration"><Integer value="4"/></Property>
<Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>
<Property name="Angle2" type="App::PropertyAngle"><Float value="45"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Sweep")
        .unwrap();
    let FeatureOperation::Revolve(value) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let axis = value
        .axis
        .as_ref()
        .and_then(|axis| axis.resolved.as_ref())
        .unwrap();
    assert_eq!(
        axis.origin.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(cadmpeg_ir::math::Vector3::from(axis.direction).z, 1.0);
    let Some(Span::Between { start, end }) = &value.span else {
        panic!("{:?}", value.span);
    };
    for (limit, name, degrees) in [
        (start.as_ref(), "Angle2", 45.0_f64),
        (end.as_ref(), "Angle", 90.0_f64),
    ] {
        let Limit::Amount(Dimension::Parameter(id)) = limit else {
            panic!("{limit:?}");
        };
        let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
        assert_eq!(
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            Some(name)
        );
        assert!(
            matches!(parameter.value, Some(ParameterValue::Number(v)) if (v.get() - degrees.to_radians()).abs() < 1e-12)
        );
    }
}

#[test]
fn part_revolution_float_angle_binds_as_an_angle() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Quantity, ValueKind};
    let ir = decode(CORE_OPERATIONS, DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Revolution")
        .unwrap();
    let FeatureOperation::Revolve(value) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let Some(Span::Symmetric {
        amount: Dimension::Parameter(id),
        ..
    }) = &value.span
    else {
        panic!("{:?}", value.span);
    };
    let parameter = ir.design.parameters.iter().find(|p| p.id == *id).unwrap();
    assert_eq!(parameter.kind, ValueKind::Quantity(Quantity::ANGLE));
    assert!(
        matches!(parameter.value, Some(ParameterValue::Number(v)) if (v.get() - 225.0_f64.to_radians()).abs() < 1e-12)
    );
    let definition = serde_json::to_value(&parameter.definition).unwrap();
    assert_eq!(definition["value"]["value"]["text"], "225[deg]");
}

#[test]
fn fillet_and_chamfer_keep_edge_names_and_bound_sizes() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize};
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Box" name="Base"/><Object type="PartDesign::Fillet" name="Fillet"/><Object type="PartDesign::Chamfer" name="Chamfer"/></Objects>
<ObjectData Count="3">
<Object name="Base"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property></Properties></Object>
<Object name="Fillet"><Properties Count="2"><Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge1"/></LinkSub></Property><Property name="Radius" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
<Object name="Chamfer"><Properties Count="2"><Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Edge2"/></LinkSub></Property><Property name="Size" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let operation = |name: &str| {
        &ir.design
            .features
            .iter()
            .find(|f| f.id.as_str() == format!("fcstd:design:feature#{name}"))
            .unwrap()
            .definition
            .operation
    };
    let FeatureOperation::Fillet(fillet) = operation("Fillet") else {
        panic!("fillet");
    };
    let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
        panic!("{:?}", fillet.sets);
    };
    assert!(
        matches!(&edges.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Native { within: Some(NativeOwner::Feature(id)) } if id.as_str().ends_with("#Base")) && matches!(&pick.native, Some(name) if matches!(&name.value, NativeNameValue::Text(text) if text.as_str() == "Edge1"))))
    );
    assert!(matches!(
        &section.size,
        Some(FilletSize::Radius(Dimension::Parameter(_)))
    ));
    let FeatureOperation::Chamfer(chamfer) = operation("Chamfer") else {
        panic!("chamfer");
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("{:?}", chamfer.sets);
    };
    assert!(
        matches!(&set.edges.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Native { within: Some(NativeOwner::Feature(id)) } if id.as_str().ends_with("#Base")) && matches!(&pick.native, Some(name) if matches!(&name.value, NativeNameValue::Text(text) if text.as_str() == "Edge2"))))
    );
    assert!(matches!(
        &set.size,
        Some(ChamferSize::Distance(Dimension::Parameter(_)))
    ));
}

#[test]
fn part_fillet_keeps_the_order_of_stored_edge_indices() {
    use crate::test_support::test_archive::rewrite_entry;
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::selection::Picks;

    let bytes = rewrite_entry(CORE_OPERATIONS, "Edges", |_| {
        let mut bytes = 2_u32.to_le_bytes().to_vec();
        for index in [2_i32, 1_i32] {
            bytes.extend_from_slice(&index.to_le_bytes());
            bytes.extend_from_slice(&2.0_f64.to_le_bytes());
            bytes.extend_from_slice(&2.0_f64.to_le_bytes());
        }
        bytes
    });
    let ir = decode(&bytes, DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#PartFillet")
        .unwrap();
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
        panic!("{:?}", fillet.sets);
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("{edges:?}");
    };
    let names = picks
        .as_slice()
        .iter()
        .map(|pick| match &pick.native.as_ref().unwrap().value {
            NativeNameValue::Text(name) => name.as_str(),
            other => panic!("{other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(names, ["Edge2", "Edge1"]);
}

#[test]
fn compound_keeps_ordered_distinct_links_as_tools() {
    use cadmpeg_ir::design::ops::shared::ToolDisposition;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Box" name="A"/><Object type="Part::Box" name="B"/><Object type="Part::Compound" name="Compound"/></Objects>
<ObjectData Count="3"><Object name="A"><Properties Count="0"/></Object><Object name="B"><Properties Count="0"/></Object>
<Object name="Compound"><Properties Count="1"><Property name="Links" type="App::PropertyLinkList"><LinkList count="3"><Link value="B"/><Link value="A"/><Link value="B"/></LinkList></Property></Properties></Object></ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let feature = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "fcstd:design:feature#Compound")
        .unwrap();
    let FeatureOperation::Combine(value) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    assert!(value.target.is_none());
    assert!(matches!(value.op, Some(BooleanOp::Compound)));
    assert!(matches!(value.tools_after, Some(ToolDisposition::Kept)));
    let Picks::Named(picks) = &value.tools.picks else {
        panic!("{:?}", value.tools);
    };
    assert!(
        matches!(picks.as_slice(), [a, b] if matches!(&a.target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#B")) && matches!(&b.target, PickTarget::FeatureResult(id) if id.as_str().ends_with("#A")))
    );
}

/// The Body container restates the Body's model feature with its children as
/// members, its `Tip` as the rollback and its bodies as the current state.
/// A container has no name, so the Body's name is stated in part, and a
/// CADIR write charges it on the omitted model features.
#[test]
fn the_body_container_restates_the_body_feature_without_its_name() {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};

    let decoded = FcstdCodec
        .decode(&mut Cursor::new(DESIGN_HISTORY), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    let container = Restater::Record("fcstd:design:container#Body".to_owned());
    let restated = ir
        .model
        .features
        .iter()
        .filter_map(|feature| {
            let restating = ir.model.restated().get(feature.id.as_str())?;
            let cut = restating.cut_by(|by| by == &container)?;
            Some((feature.id.as_str(), cut))
        })
        .collect::<Vec<_>>();
    let [(body, cut)] = restated.as_slice() else {
        panic!("one Body feature: {restated:?}");
    };
    assert!(cut.contains("name"), "{cut:?}");
    assert!(!cut.contains("definition"), "{cut:?}");
    assert!(!cut.contains("outputs"), "{cut:?}");

    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("the CADIR writer drops what it cannot write");
    let charged = plan
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "arena.omitted")
        .find_map(|loss| {
            let (_, part) = loss.message.split_once(" stated in part: ")?;
            let (_, fields) = part.split_once(&format!("{body} ("))?;
            fields.split_once(')').map(|(fields, _)| fields.to_owned())
        })
        .expect("the write charges the Body as stated in part");
    assert!(
        charged.split(", ").any(|field| field == "name"),
        "{charged}"
    );
}

#[test]
fn a_tip_before_the_last_member_rolls_the_body_back() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
 <Object type="Part::Feature" name="Second" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="First"/><Link value="Second"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
 <Object name="Second"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let Some(Container::Ordered { rollback, .. }) = ir
        .design
        .containers
        .iter()
        .find(|container| container.id().as_str() == "fcstd:design:container#Body")
    else {
        panic!("{:?}", ir.design.containers);
    };
    assert_eq!(
        *rollback,
        Some(Rollback::Before(feature("fcstd:design:feature#Second")))
    );
    assert_eq!(
        ir.design.scopes[0].current[0].at,
        Position::After(feature("fcstd:design:feature#First"))
    );
}

#[test]
fn a_geometry_decode_states_the_root_and_no_design() {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(DESIGN_HISTORY),
            &DecodeOptions {
                depth: cadmpeg_core::decode::DecodeDepth::Geometry,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let ir = decoded.ir();
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.features.is_empty());
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(root.bodies.len(), 1);
}

#[test]
fn an_object_of_a_document_with_no_body_is_a_member_of_the_root_group() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Stored" id="1"/></Objects>
<ObjectData Count="1"><Object name="Stored"><Properties Count="0"/></Object></ObjectData>
</Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("{:?}", ir.design.scopes);
    };
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|definition| definition.is_root() && definition.id == scope.definition));
    assert_eq!(
        scope
            .roots
            .iter()
            .map(cadmpeg_ir::design::ids::ContainerId::as_str)
            .collect::<Vec<_>>(),
        [GROUP]
    );
    assert_eq!(
        group_members(&ir),
        BTreeSet::from([feature("fcstd:design:feature#Stored")])
    );
    assert!(matches!(
        ir.design.features[0].definition.operation,
        FeatureOperation::Stored { .. }
    ));
    let (written, omitted) = cadir_round_trip(&ir);
    assert!(
        !omitted.contains("fcstd:design:feature#Stored"),
        "{omitted:?}"
    );
    assert_eq!(written.design.features, ir.design.features);
    assert_eq!(written.design.containers, ir.design.containers);
}

#[test]
fn a_body_with_no_member_states_no_scope_and_no_container() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="PartDesign::Body" name="Body" id="1"/></Objects>
<ObjectData Count="1"><Object name="Body"><Properties Count="1">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="0"/></Property>
</Properties></Object></ObjectData>
</Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    assert!(ir.design.scopes.is_empty(), "{:?}", ir.design.scopes);
    assert!(ir.design.containers.is_empty());
}

#[test]
fn a_body_freecad_marks_touched_is_stale() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Body" name="Body" id="1" Touched="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let stale = decode(&archive(document), DecodeDepth::Design);
    assert_eq!(
        stale.design.scopes[0].current[0].status,
        EvaluationStatus::Stale
    );
    let current = decode(
        &archive(&document.replace(r#" Touched="1""#, "")),
        DecodeDepth::Design,
    );
    assert_eq!(
        current.design.scopes[0].current[0].status,
        EvaluationStatus::Current
    );
}

#[test]
fn a_body_placement_is_its_container_placement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Body"><Properties Count="3">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="0" Pz="5" Q0="0" Q1="0" Q2="ROTATION" Q3="ROTATION"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
</ObjectData></Document>"#;
    let body_placement = |ir: &CadIr| {
        let Some(Container::Ordered { placement, .. }) = ir
            .design
            .containers
            .iter()
            .find(|container| container.id().as_str() == "fcstd:design:container#Body")
        else {
            panic!("{:?}", ir.design.containers);
        };
        placement.clone()
    };
    // A quarter turn about z: x maps to y, y to -x.
    let turned = decode(
        &archive(&document.replace("ROTATION", &std::f64::consts::FRAC_1_SQRT_2.to_string())),
        DecodeDepth::Design,
    );
    let placement = body_placement(&turned).expect("a stored placement");
    assert!(placement.inputs.is_empty());
    assert!(matches!(
        placement.after.as_slice(),
        [cadmpeg_ir::design::construction::PostStep::Fixed(_)]
    ));
    let frame = placement.resolved.as_ref().expect("a resolved frame");
    let near = |actual: [f64; 3], expected: [f64; 3]| {
        actual
            .iter()
            .zip(expected)
            .all(|(actual, expected)| (actual - expected).abs() < 1e-9)
    };
    let origin = frame.origin.get();
    assert!(near([origin.x, origin.y, origin.z], [10.0, 0.0, 5.0]));
    let axis = |axis: cadmpeg_ir::units::UnitVector3| {
        let axis = cadmpeg_ir::math::Vector3::from(axis);
        [axis.x, axis.y, axis.z]
    };
    assert!(near(axis(frame.x_axis), [0.0, 1.0, 0.0]));
    assert!(near(axis(frame.y_axis), [-1.0, 0.0, 0.0]));
    assert!(near(axis(frame.z_axis), [0.0, 0.0, 1.0]));
    let (written, _) = cadir_round_trip(&turned);
    assert_eq!(body_placement(&written), Some(placement));
    let identity = decode(
        &archive(
            &document
                .replace(r#"Q2="ROTATION" Q3="ROTATION""#, r#"Q2="0" Q3="1""#)
                .replace(r#"Px="10" Py="0" Pz="5""#, r#"Px="0" Py="0" Pz="0""#),
        ),
        DecodeDepth::Design,
    );
    // A stored identity with no binding is absent (§2.4).
    assert_eq!(body_placement(&identity), None);
}

#[test]
fn a_part_feature_states_its_placement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Compound" name="Compound" id="1"/></Objects>
<ObjectData Count="1"><Object name="Compound"><Properties Count="1">
 <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="PX" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let placement = |ir: &CadIr| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == "fcstd:design:feature#Compound")
            .unwrap_or_else(|| panic!("{:?}", ir.design.features))
            .placement
            .clone()
    };
    let moved = decode(&archive(&document.replace("PX", "4")), DecodeDepth::Design);
    let stated = placement(&moved).expect("the feature's Placement");
    assert!(stated.inputs.is_empty());
    let origin = stated
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [4.0, 0.0, 0.0]);
    let (written, _) = cadir_round_trip(&moved);
    assert_eq!(written.design.features, moved.design.features);
    // A stored identity with no binding is absent (§2.4).
    let identity = decode(&archive(&document.replace("PX", "0")), DecodeDepth::Design);
    assert_eq!(placement(&identity), None);
}

#[test]
fn a_part_section_states_its_placement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="First" id="1"/>
 <Object type="Part::Box" name="Second" id="2"/>
 <Object type="Part::Section" name="Section" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="First"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Second"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Section"><Properties Count="3">
  <Property name="Base" type="App::PropertyLink"><Link value="First"/></Property>
  <Property name="Tool" type="App::PropertyLink"><Link value="Second"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="3" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let section = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#Section")
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    assert!(matches!(
        section.definition.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Curve
        }
    ));
    // A section applies its `Placement` to its result (§5.10).
    let origin = section
        .placement
        .as_ref()
        .expect("the section's Placement")
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [0.0, 3.0, 0.0]);
}

#[test]
fn a_multitransform_stage_is_no_feature() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="Base" id="2"/>
 <Object type="PartDesign::LinearPattern" name="Stage" id="3"/>
 <Object type="PartDesign::MultiTransform" name="Pattern" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Base"/><Link value="Stage"/><Link value="Pattern"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pattern"/></Property>
 </Properties></Object>
 <Object name="Base"><Properties Count="0"/></Object>
 <Object name="Stage"><Properties Count="0"/></Object>
 <Object name="Pattern"><Properties Count="1">
  <Property name="Transformations" type="App::PropertyLinkList"><LinkList count="1"><Link value="Stage"/></LinkList></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first() else {
        panic!("{:?}", ir.design.containers);
    };
    assert_eq!(
        members.as_slice(),
        ["fcstd:design:feature#Base", "fcstd:design:feature#Pattern"].map(feature)
    );
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.id.as_str() != "fcstd:design:feature#Stage"));
}

#[test]
fn refine_and_fuzzy_tolerance_are_stated_where_stored() {
    let pad = |ir: &CadIr| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == "fcstd:design:feature#Pad")
            .unwrap()
            .definition
            .clone()
    };
    let refine_only = pad(&decode(DESIGN_HISTORY, DecodeDepth::Design));
    assert!(refine_only.refine.is_some());
    assert_eq!(refine_only.fuzzy_tolerance, None);
    let both = pad(&decode(FUZZY_STORED, DecodeDepth::Design));
    assert!(both.refine.is_some());
    assert!(matches!(
        both.fuzzy_tolerance,
        Some(FuzzyTolerance::KernelDefault | FuzzyTolerance::Automatic)
    ));
}

#[test]
fn a_native_kind_uses_the_codec_id() {
    let FeatureOperation::Native { kind, .. } = super::native("PartDesign::FeatureBase") else {
        panic!();
    };
    assert_eq!(kind.as_str(), "fcstd:PartDesign::FeatureBase");
}

#[test]
fn a_parameter_with_an_empty_expression_is_stated_with_its_stored_value() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Pad"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pad"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="2">
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="EXPRESSION"/></ExpressionEngine></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="20.0000000000000000"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    for text in ["", "  "] {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document.replace("EXPRESSION", text))),
                &DecodeOptions::default(),
            )
            .unwrap();
        let ir = decoded.ir();
        assert_valid_document(ir);
        let length = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Pad:Length")
            .unwrap_or_else(|| panic!("{:?}", ir.design.parameters));
        let wire = json::to_value(&length.definition).unwrap();
        assert_eq!(wire["value"]["kind"], "neutral", "{wire}");
        assert_eq!(wire["value"]["value"]["text"], "20[mm]", "{wire}");
        let empty = crate::loss::FreecadLossCode::ParameterExpressionEmpty.note("");
        assert_eq!(empty.code.to_string(), "fcstd/parameter.expression-empty");
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == empty.code
                    && loss.message.contains("fcstd:design:parameter#Pad:Length")),
            "{:?}",
            decoded.report().losses
        );
    }
}

#[test]
fn a_scoped_root_owns_its_current_states_and_unproduced_shapes_at_every_depth() {
    let design = decode(CORE_OPERATIONS, DecodeDepth::Design);
    let [scope] = design.design.scopes.as_slice() else {
        panic!("{:?}", design.design.scopes);
    };
    let current = scope
        .current
        .iter()
        .flat_map(|state| &state.bodies)
        .map(|body| body.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    let unproduced = scope
        .unproduced
        .iter()
        .map(|body| body.as_str().to_owned())
        .collect::<BTreeSet<_>>();
    assert!(!unproduced.is_empty());
    assert!(current.is_disjoint(&unproduced));
    let root = root_bodies(&design);
    assert_eq!(root, &current | &unproduced);
    // A Body member's shape is a state of its Body, which an evaluation
    // states, or the `Tip`'s repeat of the current state: no body of the
    // geometry (§5.4).
    assert!(design
        .geometry
        .bodies
        .iter()
        .all(|body| !body.id.as_str().starts_with("fcstd:model:body#Hole:Shape:")));
    let owners = design
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies)
        .map(|body| body.as_str().to_owned())
        .collect::<Vec<_>>();
    let mut listed = owners.clone();
    listed.sort();
    listed.dedup();
    assert_eq!(listed.len(), owners.len());
    assert!(design
        .geometry
        .bodies
        .iter()
        .all(|body| owners.contains(&body.id.as_str().to_owned())));
    assert_eq!(
        root_bodies(&decode(CORE_OPERATIONS, DecodeDepth::Geometry)),
        root
    );
}

#[test]
fn a_group_member_shape_is_its_current_state() {
    let ir = decode(BINARY_EXACT_SHAPE, DecodeDepth::Design);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("{:?}", ir.design.scopes);
    };
    let carrier = feature("fcstd:design:feature#BinaryCarrier");
    assert_eq!(group_members(&ir), BTreeSet::from([carrier.clone()]));
    let [state] = scope.current.as_slice() else {
        panic!("{:?}", scope.current);
    };
    assert_eq!(state.at, Position::After(carrier));
    let bodies = root_bodies(&ir);
    assert!(!bodies.is_empty());
    assert_eq!(
        state
            .bodies
            .iter()
            .map(|body| body.as_str().to_owned())
            .collect::<BTreeSet<_>>(),
        bodies
    );
    assert!(scope.unproduced.is_empty(), "{:?}", scope.unproduced);
    let (written, omitted) = cadir_round_trip(&ir);
    assert!(
        !omitted.contains("fcstd:design:feature#BinaryCarrier"),
        "{omitted:?}"
    );
    assert_eq!(written.design.scopes, ir.design.scopes);
}

#[test]
fn objects_outside_a_body_are_group_members_with_their_parameters() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="PartDesign::Body" name="Body" id="1"/>
 <Object type="Part::Feature" name="First" id="2"/>
 <Object type="Part::Box" name="Box" id="3"/>
 <Object type="Spreadsheet::Sheet" name="Sheet" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="First"/></Property>
 </Properties></Object>
 <Object name="First"><Properties Count="0"/></Object>
 <Object name="Box"><Properties Count="1">
  <Property name="Length" type="App::PropertyLength"><Float value="10.0000000000000000"/></Property>
 </Properties></Object>
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let [scope] = ir.design.scopes.as_slice() else {
        panic!("{:?}", ir.design.scopes);
    };
    assert_eq!(scope.roots.len(), 2, "{:?}", scope.roots);
    assert!(ir.design.containers.iter().any(|container| matches!(
        container,
        Container::Ordered { kind: OrderedKind::Body, members, .. }
            if members.as_slice() == [feature("fcstd:design:feature#First")]
    )));
    assert_eq!(
        group_members(&ir),
        BTreeSet::from(["fcstd:design:feature#Box", "fcstd:design:feature#Sheet"].map(feature))
    );
    let operation = |id: &str| {
        ir.design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == id)
            .unwrap_or_else(|| panic!("{:?}", ir.design.features))
            .definition
            .operation
            .clone()
    };
    assert_eq!(
        operation("fcstd:design:feature#Sheet"),
        FeatureOperation::Spreadsheet(
            cadmpeg_ir::spreadsheets::SpreadsheetId::mint("fcstd:design:spreadsheet#Sheet")
                .unwrap()
        )
    );
    let length = ir
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == "fcstd:design:parameter#Box:Length")
        .unwrap_or_else(|| panic!("{:?}", ir.design.parameters));
    assert_eq!(
        length.owner,
        Some(ParameterOwner::Feature(
            cadmpeg_ir::features::FeatureId::mint("fcstd:design:feature#Box").unwrap()
        ))
    );
    let (written, omitted) = cadir_round_trip(&ir);
    for id in [
        "fcstd:design:feature#Box",
        "fcstd:design:feature#Sheet",
        "fcstd:design:parameter#Box:Length",
    ] {
        assert!(!omitted.contains(id), "{id}: {omitted:?}");
    }
    assert_eq!(written.design.features, ir.design.features);
    assert_eq!(written.design.parameters, ir.design.parameters);
}

#[test]
fn a_spreadsheet_is_a_feature_naming_its_sheet_record() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Spreadsheet::Sheet" name="Sheet" id="1"/></Objects>
<ObjectData Count="1">
 <Object name="Sheet"><Properties Count="2">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="3">
   <Cell address="A1" alias="w" content="12mm"/>
   <Cell address="A2" content="=w * 2"/>
   <Cell address="C1" content="'Title" rowSpan="1" colSpan="2"/>
  </Cells></Property>
  <Property name="columnWidths" type="Spreadsheet::PropertyColumnWidths"><ColumnInfo Count="1"><Column name="C" width="140"/></ColumnInfo></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let ir = decode(&archive(document), DecodeDepth::Design);
    let [sheet] = ir.design.spreadsheets.as_slice() else {
        panic!("{:?}", ir.design.spreadsheets);
    };
    assert_eq!(sheet.id.as_str(), "fcstd:design:spreadsheet#Sheet");
    let cells = sheet
        .cells()
        .iter()
        .map(|cell| (cell.address.a1(), cell.parameter.as_str().to_owned()))
        .collect::<Vec<_>>();
    let cell = |address: &str| format!("fcstd:design:parameter#Sheet:cell:{address}");
    assert_eq!(
        cells,
        ["A1", "A2", "C1"].map(|address| (address.to_owned(), cell(address)))
    );
    assert_eq!(sheet.column_widths().len(), 1);
    assert_eq!(sheet.column_widths()[0].pixels, 140);
    assert_eq!(sheet.merged_ranges().len(), 1);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == "fcstd:design:feature#Sheet")
        .unwrap();
    assert_eq!(
        feature.definition.operation,
        FeatureOperation::Spreadsheet(sheet.id.clone())
    );
    let (written, omitted) = cadir_round_trip(&ir);
    for id in [
        "fcstd:design:spreadsheet#Sheet".to_owned(),
        cell("A1"),
        cell("A2"),
        cell("C1"),
    ] {
        assert!(!omitted.contains(&id), "{id}: {omitted:?}");
    }
    assert_eq!(written.design.spreadsheets, ir.design.spreadsheets);
    assert_eq!(written.design.parameters, ir.design.parameters);
}

/// The `Place` feature of link `Instance`, a member of the root `Group`.
fn instance_place(ir: &CadIr) -> Place {
    let instance = feature("fcstd:design:feature#Instance");
    assert!(group_members(ir).contains(&instance));
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| Member::Feature(feature.id.clone()) == instance)
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    assert_eq!(feature.name.as_deref(), Some("Instance"));
    let FeatureOperation::Place(place) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == place.occurrence)
        .unwrap_or_else(|| panic!("{:?}", ir.model.occurrences));
    assert_eq!(
        occurrence.name.as_deref(),
        Some("fcstd:native:object#Instance")
    );
    (**place).clone()
}

#[test]
fn an_app_link_is_a_place_feature_of_the_group() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="App::Part" name="Product" id="1"/>
 <Object type="Part::Feature" name="Prototype" id="2"/>
 <Object type="App::Link" name="Instance" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Product"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Prototype"/></LinkList></Property></Properties></Object>
 <Object name="Prototype"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="1" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="Instance"><Properties Count="4">
  <Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Prototype"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="6" Pz="7" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="ScaleVector" type="App::PropertyVector"><PropertyVector valueX="2" valueY="3" valueZ="4"/></Property>
  <Property name="LinkTransform" type="App::PropertyBool"><Bool value="FOLLOWS"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let parent = decode(
        &archive(&document.replace("FOLLOWS", "false")),
        DecodeDepth::Design,
    );
    let place = instance_place(&parent);
    assert_eq!(place.base, Some(PlacementBase::Parent));
    let placement = place.placement.as_ref().expect("the link's Placement");
    assert!(placement.inputs.is_empty());
    let origin = placement
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [5.0, 6.0, 7.0]);
    let Some(ScaleFactors::PerAxis {
        factors,
        frame: None,
    }) = &place.scale
    else {
        panic!("{:?}", place.scale);
    };
    assert_eq!(
        factors.clone().map(|factor| match factor {
            cadmpeg_ir::design::dimension::Dimension::Literal(value) => value.get(),
            other => panic!("{other:?}"),
        }),
        [2.0, 3.0, 4.0]
    );
    assert!(place.constraints.is_empty());
    // A Place has no result of its own (§5.3).
    assert!(parent.design.scopes[0]
        .current
        .iter()
        .all(|state| state.at != Position::After(feature("fcstd:design:feature#Instance"))));
    let (written, _) = cadir_round_trip(&parent);
    assert_eq!(written.design.features, parent.design.features);

    // The object `Prototype` has an occurrence of its own in `Product`.
    let follows = decode(
        &archive(&document.replace("FOLLOWS", "true")),
        DecodeDepth::Design,
    );
    let place = instance_place(&follows);
    assert_eq!(place.base, Some(PlacementBase::OwnOccurrence));
    assert!(place.placement.is_some());

    // At the identity with no scale, a placement under the parent is
    // absent (§2.4); one after the object's own occurrence is stated
    // (§6.7).
    let at_identity = document
        .replace(r#"Px="5" Py="6" Pz="7""#, r#"Px="0" Py="0" Pz="0""#)
        .replace(
            r#"<PropertyVector valueX="2" valueY="3" valueZ="4"/>"#,
            r#"<PropertyVector valueX="1" valueY="1" valueZ="1"/>"#,
        );
    let place = instance_place(&decode(
        &archive(&at_identity.replace("FOLLOWS", "false")),
        DecodeDepth::Design,
    ));
    assert_eq!(
        (place.placement, place.base, place.scale),
        (None, None, None)
    );
    let place = instance_place(&decode(
        &archive(&at_identity.replace("FOLLOWS", "true")),
        DecodeDepth::Design,
    ));
    assert_eq!(place.base, Some(PlacementBase::OwnOccurrence));
    assert!(place.placement.is_some());
    assert_eq!(place.scale, None);
    // A stated scale keeps the identity placement under the parent: `scale`
    // is stated only with a `placement` (§6.7).
    let place = instance_place(&decode(
        &archive(
            &document
                .replace(r#"Px="5" Py="6" Pz="7""#, r#"Px="0" Py="0" Pz="0""#)
                .replace("FOLLOWS", "false"),
        ),
        DecodeDepth::Design,
    ));
    assert_eq!(place.base, Some(PlacementBase::Parent));
    let origin = place
        .placement
        .as_ref()
        .expect("the link's identity Placement")
        .resolved
        .as_ref()
        .expect("a resolved frame")
        .origin
        .get();
    assert_eq!([origin.x, origin.y, origin.z], [0.0, 0.0, 0.0]);
    let Some(ScaleFactors::PerAxis {
        factors,
        frame: None,
    }) = &place.scale
    else {
        panic!("{:?}", place.scale);
    };
    assert_eq!(
        factors.clone().map(|factor| match factor {
            cadmpeg_ir::design::dimension::Dimension::Literal(value) => value.get(),
            other => panic!("{other:?}"),
        }),
        [2.0, 3.0, 4.0]
    );
}

#[test]
fn a_link_that_follows_an_object_with_no_own_occurrence_is_a_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="App::Link" name="Instance" id="1"/></Objects>
<ObjectData Count="1"><Object name="Instance"><Properties Count="3">
 <Property name="LinkedObject" type="App::PropertyXLink"><XLink file="other.FCStd" name="Prototype"/></Property>
 <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="6" Pz="7" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 <Property name="LinkTransform" type="App::PropertyBool"><Bool value="true"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    let place = instance_place(ir);
    assert_eq!(
        (place.placement, place.base, place.scale),
        (None, None, None)
    );
    let unresolved = crate::loss::FreecadLossCode::FeatureLinkPlacementUnresolved.note("");
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unresolved.code && loss.message.contains("Instance")),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn a_joint_with_a_connector_that_names_no_object_is_a_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Assembly::AssemblyObject" name="Assembly" id="1"/>
 <Object type="Part::Feature" name="BracketShape" id="2"/>
 <Object type="App::Link" name="Bracket" id="3"/>
 <Object type="App::FeaturePython" name="Broken" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Assembly"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="Bracket"/><Link value="Broken"/></LinkList></Property></Properties></Object>
 <Object name="BracketShape"><Properties Count="0"/></Object>
 <Object name="Bracket"><Properties Count="1"><Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="BracketShape"/></Property></Properties></Object>
 <Object name="Broken"><Properties Count="3">
  <Property name="JointType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Fixed"/></CustomEnumList></Property>
  <Property name="Reference1" type="App::PropertyXLinkSub"><XLink file="" name="Bracket"/></Property>
  <Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name=""/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert!(
        ir.design
            .features
            .iter()
            .all(|feature| feature.name.as_deref() != Some("Broken")),
        "{:?}",
        ir.design.features
    );
    let unresolved = crate::loss::FreecadLossCode::FeatureJointUnresolved.note("");
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unresolved.code && loss.message.contains("Broken")),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn an_app_link_array_places_its_elements_in_one_feature() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Prototype"/><Object type="App::Link" name="Instance"/></Objects>
<ObjectData Count="2"><Object name="Prototype"><Properties Count="0"/></Object>
<Object name="Instance"><Properties Count="5">
<Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Prototype"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="ShowElement" type="App::PropertyBool"><Bool value="false"/></Property>
<Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property>
<Property name="PlacementList" type="App::PropertyPlacementList"><PlacementList file="placements"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let mut placements = 2_u32.to_le_bytes().to_vec();
    for x in [1.0_f64, 2.0] {
        placements.extend(
            [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
                .into_iter()
                .flat_map(f64::to_le_bytes),
        );
    }
    let ir = decode(
        &archive_entries(&[
            ("Document.xml", document.as_bytes()),
            ("placements", &placements),
        ]),
        DecodeDepth::Design,
    );
    let instance = feature("fcstd:design:feature#Instance");
    assert!(group_members(&ir).contains(&instance));
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| Member::Feature(feature.id.clone()) == instance)
        .unwrap_or_else(|| panic!("{:?}", ir.design.features));
    let FeatureOperation::PlaceSet(set) = &feature.definition.operation else {
        panic!("{:?}", feature.definition.operation);
    };
    let elements = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.native_ref.as_deref() == Some("fcstd:native:object#Instance")
        })
        .map(|occurrence| occurrence.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(elements.len(), 2);
    assert_eq!(set.occurrences, elements);
    let (written, _) = cadir_round_trip(&ir);
    assert_eq!(written.design.features, ir.design.features);

    // An array of one element is a `Place` that states only its occurrence
    // (§6.7).
    let mut placement = 1_u32.to_le_bytes().to_vec();
    placement.extend(
        [1.0_f64, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]
            .into_iter()
            .flat_map(f64::to_le_bytes),
    );
    let one = decode(
        &archive_entries(&[
            (
                "Document.xml",
                document
                    .replace(r#"<Integer value="2"/>"#, r#"<Integer value="1"/>"#)
                    .as_bytes(),
            ),
            ("placements", &placement),
        ]),
        DecodeDepth::Design,
    );
    let place = instance_place(&one);
    assert_eq!(
        (place.placement, place.base, place.scale),
        (None, None, None)
    );
}

#[test]
fn missing_unreadable_and_empty_tip_have_distinct_rollback() {
    let template = r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="PartDesign::Body" name="Body" id="1"/><Object type="Part::Feature" name="First" id="2"/></Objects><ObjectData Count="2"><Object name="Body"><Properties><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="First"/></LinkList></Property>TIP</Properties></Object><Object name="First"><Properties Count="0"/></Object></ObjectData></Document>"#;
    for (tip, empty) in [
        ("", false),
        (
            r#"<Property name="Tip" type="App::PropertyLink"><Link/></Property>"#,
            false,
        ),
        (
            r#"<Property name="Tip" type="App::PropertyLink"><Link value=""/></Property>"#,
            true,
        ),
    ] {
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&template.replace("TIP", tip))),
                &DecodeOptions::default(),
            )
            .unwrap();
        let ir = decoded.ir();
        let Container::Ordered { id, rollback, .. } = ir
            .design
            .containers
            .iter()
            .find(|c| c.id().as_str() == "fcstd:design:container#Body")
            .unwrap()
        else {
            panic!("body")
        };
        if empty {
            assert_eq!(
                *rollback,
                Some(Rollback::Before(feature("fcstd:design:feature#First")))
            );
            assert_eq!(
                ir.design.scopes[0].current[0].at,
                Position::Start(id.clone())
            );
        } else {
            assert_eq!(*rollback, None);
            assert_eq!(
                ir.design.scopes[0].current[0].at,
                Position::After(Member::Container(id.clone()))
            );
        }
        if tip.contains("<Link/>") {
            assert!(decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string().contains("persistence")));
        }
    }
}
