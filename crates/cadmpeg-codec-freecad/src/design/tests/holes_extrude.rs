// SPDX-License-Identifier: Apache-2.0
//! Design holes-extrude transfer unit tests.

use crate::test_support::feature_of;
use crate::test_support::test_archive::{archive, assert_valid_document, decode_document};
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_PARAMETER_VALUE: f64 = 1.0e-12;
const EPS_ANGLE: f64 = 1.0e-12;
const EPS_AXIS_COMPONENT: f64 = 1.0e-12;

#[test]
pub(crate) fn transfers_branch_complete_threaded_counterdrill_hole() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::{
        DepthTo, HoleBottom, HoleHead, HolePositions, HoleShape, ThreadLength,
    };
    use cadmpeg_ir::design::ops::shared::Limit;
    use cadmpeg_ir::design::options::{Hand, NativeOption};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Sketcher::SketchObject" name="Locations" id="1"/>
 <Object type="PartDesign::Hole" name="Hole" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Locations"><Properties Count="2">
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
 <Object name="Hole"><Properties Count="26">
  <Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property>
  <Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="7"/></Property>
  <Property name="Diameter" type="App::PropertyLength"><Float value="6.8"/></Property>
  <Property name="HoleCutType" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="HoleCutDiameter" type="App::PropertyLength"><Float value="12"/></Property>
  <Property name="HoleCutDepth" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="HoleCutCountersinkAngle" type="App::PropertyAngle"><Float value="90"/></Property>
  <Property name="DepthType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="DrillPoint" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="DrillPointAngle" type="App::PropertyAngle"><Float value="118"/></Property>
  <Property name="DrillForDepth" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Tapered" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="TaperedAngle" type="App::PropertyAngle"><Float value="60"/></Property>
  <Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="ThreadSize" type="App::PropertyEnumeration"><Integer value="1" CustomEnum="true"/><CustomEnumList count="2"><Enum value="M6"/><Enum value="M8"/></CustomEnumList></Property>
  <Property name="ThreadClass" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="6H"/></CustomEnumList></Property>
  <Property name="Threaded" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="ModelThread" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="CosmeticThread" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="ThreadPitch" type="App::PropertyLength"><Float value="1.25"/></Property>
  <Property name="ThreadDiameter" type="App::PropertyLength"><Float value="8"/></Property>
  <Property name="ThreadDirection" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="ThreadDepthType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="ThreadDepth" type="App::PropertyLength"><Float value="12"/></Property>
  <Property name="UseCustomThreadClearance" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("hole");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Hole"))
        .unwrap();
    let Operation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let HolePositions::Points { points, centers } = &hole.positions else {
        panic!("positions")
    };
    assert!(
        matches!(&points.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id.as_str().ends_with("#Locations"))))
    );
    assert_eq!(centers.as_ref().unwrap().len(), 3);
    assert!(matches!(hole.extent, Some(Limit::ThroughAll)));
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore")
    };
    assert!(matches!(bore.head, Some(HoleHead::Counterdrill { .. })));
    assert!(matches!(
        bore.bottom,
        Some(HoleBottom::DrillPoint {
            depth_to: Some(DepthTo::Tip),
            ..
        })
    ));
    assert!(bore.taper.is_some());
    assert!(matches!(
        hole.native_options.get("fcstd:AllowMultiFace"),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    ));
    assert!(
        hole.direction
            .as_ref()
            .unwrap()
            .resolved
            .as_ref()
            .unwrap()
            .as_raw()
            .z
            < 0.0
    );
    let thread = hole.thread.as_ref().unwrap();
    let standard = thread.standard.as_ref().unwrap();
    assert_eq!(standard.standard.as_str(), "ISO metric");
    assert!(matches!(&standard.size, Some(Dimension::Literal(value)) if value.as_str() == "M8"));
    assert_eq!(standard.class.as_ref().unwrap().as_str(), "6H");
    assert_eq!(thread.hand, Some(Hand::Left));
    assert!(matches!(thread.modeled, Some(Dimension::Literal(true))));
    assert!(matches!(thread.length, Some(ThreadLength::Blind(_))));
    assert!(matches!(
        hole.native_options.get("fcstd:CosmeticThread"),
        Some(NativeOption::Bool(Dimension::Literal(false)))
    ));
    for (name, expected) in [
        ("HoleCutDiameter", 12.0),
        ("HoleCutDepth", 2.0),
        ("HoleCutCountersinkAngle", std::f64::consts::FRAC_PI_2),
        ("ThreadDepth", 12.0),
    ] {
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner
                    == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                        feature.id.clone(),
                    ))
                    && parameter
                        .name
                        .as_ref()
                        .is_some_and(|actual| actual.as_str() == name)
            })
            .unwrap();
        assert!(
            matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE),
            "{name}"
        );
    }
    let reversed = archive(&document.replace(r#"Count="26">"#, r#"Count="27"><Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>"#));
    let reversed = FcstdCodec
        .decode(&mut Cursor::new(reversed), &DecodeOptions::default())
        .expect("reversed hole");
    let feature = reversed
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Hole"))
        .unwrap();
    let Operation::Hole(hole) = &feature.definition.operation else {
        panic!("reversed hole")
    };
    assert!(
        hole.direction
            .as_ref()
            .unwrap()
            .resolved
            .as_ref()
            .unwrap()
            .as_raw()
            .z
            > 0.0
    );
    assert_eq!(
        crate::test_support::non_component_losses(result.report()).len(),
        1
    );
    assert_eq!(
        crate::test_support::non_component_losses(result.report())[0].code,
        crate::loss::FreecadLossCode::FeatureOperandNotTransferred
            .note("")
            .code
    );
    let findings = cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .findings;
    assert!(
        findings
            .iter()
            .all(|finding| finding.check != cadmpeg_ir::report::check::Check::GeometricConsistency),
        "{findings:#?}"
    );
}

#[test]
fn uses_only_direct_custom_hole_enumeration_labels() {
    fn retains_thread_size_property(
        result: &cadmpeg_ir::codec::DecodeResult,
        raw_value: &str,
    ) -> bool {
        result
            .ir()
            .native
            .namespace_any("fcstd")
            .and_then(|namespace| {
                namespace
                    .arena_as::<crate::native::PropertyRecord>("properties")
                    .ok()
            })
            .is_some_and(|properties| {
                properties.iter().any(|property| {
                    property.name == "ThreadSize" && property.xml.text().contains(raw_value)
                })
            })
    }

    let hole_document = |type_name: &str, value: &str| {
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Locations" id="1"/><Object type="PartDesign::Hole" name="Hole" id="2"/></Objects>
<ObjectData Count="2"><Object name="Locations"><Properties Count="0"/></Object><Object name="Hole"><Properties Count="7"><Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property><Property name="Diameter" type="App::PropertyLength"><Float value="6"/></Property><Property name="Depth" type="App::PropertyLength"><Float value="25"/></Property><Property name="DrillPointAngle" type="App::PropertyAngle"><Float value="118"/></Property><Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="Threaded" type="App::PropertyBool"><Bool value="true"/></Property><Property name="ThreadSize" type="{type_name}">{value}</Property></Properties></Object></ObjectData></Document>"#,
        )
    };
    let decode = |type_name: &str, value: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(&hole_document(type_name, value))),
                &DecodeOptions::default(),
            )
            .expect("hole enumeration label document")
    };
    let cases = [
        (
            "valid direct custom list",
            "App::PropertyEnumeration",
            r#"<Integer value="1" CustomEnum="true"/><CustomEnumList count="2"><Enum value="M6"/><Enum value="M8"/></CustomEnumList>"#,
            Some("M8"),
            false,
        ),
        (
            "non-custom enumeration",
            "App::PropertyEnumeration",
            r#"<Integer value="0"/>"#,
            None,
            false,
        ),
        (
            "missing custom marker",
            "App::PropertyEnumeration",
            r#"<Integer value="0"/><CustomEnumList count="1"><Enum value="M6"/></CustomEnumList>"#,
            None,
            true,
        ),
        (
            "invalid custom marker",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="false"/><CustomEnumList count="1"><Enum value="M6"/></CustomEnumList>"#,
            None,
            true,
        ),
        (
            "missing custom list",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/>"#,
            None,
            true,
        ),
        (
            "nested enum is not a leaf",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="2"><Wrapper><Enum value="wrong"/></Wrapper><Enum value="M8"/></CustomEnumList>"#,
            None,
            true,
        ),
        (
            "count mismatch",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="2"><Enum value="M6"/></CustomEnumList>"#,
            None,
            true,
        ),
        (
            "uppercase label attribute",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum Value="M6"/></CustomEnumList>"#,
            None,
            true,
        ),
        (
            "out of range index",
            "App::PropertyEnumeration",
            r#"<Integer value="2" CustomEnum="true"/><CustomEnumList count="2"><Enum value="M6"/><Enum value="M8"/></CustomEnumList>"#,
            None,
            true,
        ),
        (
            "wrong runtime type",
            "App::PropertyInteger",
            r#"<Integer value="0"><Enum value="wrong"/></Integer>"#,
            None,
            false,
        ),
    ];

    for (case, type_name, value, expected, damaged) in cases {
        let result = decode(type_name, value);
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, "Hole"))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Hole(hole) =
            &feature.definition.operation
        else {
            panic!("{case}: expected typed hole")
        };
        let size = hole
            .thread
            .as_ref()
            .and_then(|thread| thread.standard.as_ref())
            .and_then(|standard| standard.size.as_ref());
        let designation = match size {
            Some(cadmpeg_ir::design::dimension::Dimension::Literal(value)) => Some(value.as_str()),
            None => None,
            _ => panic!("{case}: unexpected bound designation"),
        };
        assert_eq!(designation, expected, "{case}: label selection");
        let losses = crate::test_support::non_component_losses(result.report());
        let unreadable = crate::test_support::charged_properties(
            &result,
            "metadata.persistence-payload-unresolved",
        );
        let named: &[&str] = if damaged { &["Hole/ThreadSize"] } else { &[] };
        assert_eq!(unreadable, named, "{case}");
        assert_eq!(losses.len(), named.len(), "{case}");
        assert!(
            retains_thread_size_property(&result, value),
            "{case}: native property was not retained"
        );
    }
}

#[test]
fn resolves_deprecated_fcstd_hole_cut_indices() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::{HoleHead, HoleShape};
    let document = r#"<Document SchemaVersion="4" FileVersion="1" ProgramVersion="0.18R4">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Locations"/><Object type="PartDesign::Hole" name="Hole"/></Objects>
<ObjectData Count="2">
 <Object name="Locations"><Properties Count="0"/></Object>
 <Object name="Hole"><Properties Count="8">
  <Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property>
  <Property name="Diameter" type="App::PropertyLength"><Float value="4.4"/></Property>
  <Property name="HoleCutType" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="HoleCutDiameter" type="App::PropertyLength"><Float value="6"/></Property>
  <Property name="HoleCutDepth" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="DepthType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="DrillPoint" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("legacy hole");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Hole"))
        .unwrap();
    let Operation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore")
    };
    assert!(matches!(
        &bore.head,
        Some(HoleHead::Counterbore {
            diameter: Some(Dimension::Parameter(_)),
            depth: Some(Dimension::Parameter(_))
        })
    ));
    for (name, expected) in [("HoleCutDiameter", 6.0), ("HoleCutDepth", 5.0)] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature.id.clone())) && parameter.name.as_ref().is_some_and(|actual| actual.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == expected)));
    }
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
}

#[test]
pub(crate) fn transfers_non_default_extrusion_termination_branches() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::{ExtrudeDirection, HoleDraft};
    use cadmpeg_ir::design::options::{Boolean, BooleanOp as DesignBoolean};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="9">
  <Object type="Sketcher::SketchObject" name="Sketch" id="1"/>
  <Object type="PartDesign::Pad" name="ToLast" id="2"/>
  <Object type="PartDesign::Pad" name="ToFirst" id="3"/>
  <Object type="PartDesign::Pad" name="ToFace" id="4"/>
  <Object type="PartDesign::Pad" name="ToShape" id="5"/>
  <Object type="PartDesign::Pocket" name="ThroughAll" id="6"/>
  <Object type="PartDesign::Pad" name="Symmetric" id="7"/>
  <Object type="Part::Extrusion" name="PartExtrusion" id="8"/>
  <Object type="Part::Extrusion" name="NegativeProfileNormal" id="9"/>
</Objects>
<ObjectData Count="9">
  <Object name="Sketch"><Properties Count="0"/></Object>
  <Object name="ToLast"><Properties Count="2">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  </Properties></Object>
  <Object name="ToFirst"><Properties Count="2">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Type" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  </Properties></Object>
  <Object name="ToFace"><Properties Count="4">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Type" type="App::PropertyEnumeration"><Integer value="3"/></Property>
    <Property name="UpToFace" type="App::PropertyLinkSub"><LinkSub value="PartExtrusion" count="1"><Sub value="Face1"/></LinkSub></Property>
    <Property name="Offset" type="App::PropertyDistance"><Float value="2.5"/></Property>
  </Properties></Object>
  <Object name="ToShape"><Properties Count="3">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Type" type="App::PropertyEnumeration"><Integer value="5"/></Property>
    <Property name="UpToShape" type="App::PropertyLinkSub"><LinkSub value="PartExtrusion" count="1"><Sub value="Face2"/></LinkSub></Property>
  </Properties></Object>
  <Object name="ThroughAll"><Properties Count="2">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  </Properties></Object>
  <Object name="Symmetric"><Properties Count="5">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Length" type="App::PropertyLength"><Float value="12"/></Property>
    <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
    <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
    <Property name="TaperAngle" type="App::PropertyAngle"><Float value="5"/></Property>
  </Properties></Object>
  <Object name="PartExtrusion"><Properties Count="12">
    <Property name="Base" type="App::PropertyLink"><Link value="Sketch"/></Property>
 <Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="2" valueZ="0"/></Property>
    <Property name="LengthFwd" type="App::PropertyLength"><Float value="7"/></Property>
    <Property name="LengthRev" type="App::PropertyLength"><Float value="3"/></Property>
    <Property name="TaperAngle" type="App::PropertyAngle"><Float value="2"/></Property>
    <Property name="TaperAngleRev" type="App::PropertyAngle"><Float value="4"/></Property>
    <Property name="DirMode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
    <Property name="DirLink" type="App::PropertyLinkSub"><LinkSub value="Sketch" count="1"><Sub value="Edge1"/></LinkSub></Property>
    <Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
    <Property name="FaceMakerClass" type="App::PropertyString"><String value="Part::FaceMakerUnified"/></Property>
    <Property name="FaceMakerMode" type="App::PropertyEnumeration"><Integer value="4"/></Property>
    <Property name="InnerWireTaper" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  </Properties></Object>
  <Object name="NegativeProfileNormal"><Properties Count="6">
    <Property name="Base" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="DirMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
    <Property name="LengthFwd" type="App::PropertyLength"><Float value="5"/></Property>
    <Property name="LengthRev" type="App::PropertyLength"><Float value="-1"/></Property>
    <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
    <Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
  </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("extrusion termination branches");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let extrude = |name: &str| {
        let Operation::Extrude(extrude) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        extrude
    };
    for name in ["ToLast", "ToFirst", "ToFace", "ToShape", "ThroughAll"] {
        let Some(Span::Between { end, .. }) = &extrude(name).span else {
            panic!("{name}")
        };
        match (name, end.as_ref()) {
            ("ToLast", Limit::Last)
            | ("ToFirst", Limit::Next)
            | ("ToFace" | "ToShape", Limit::ToGeometry { .. })
            | ("ThroughAll", Limit::ThroughAll) => (),
            _ => panic!("{name}: {end:?}"),
        }
    }
    assert!(matches!(
        extrude("ThroughAll").output.boolean,
        Some(Boolean::Apply {
            op: DesignBoolean::Cut,
            ..
        })
    ));
    let symmetric = extrude("Symmetric");
    assert!(matches!(
        symmetric.span,
        Some(Span::Symmetric {
            amount: Some(_),
            ..
        })
    ));
    assert!(matches!(
        symmetric.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true))
        })
    ));
    assert!(symmetric.draft.as_ref().unwrap().end.is_some());
    let part = extrude("PartExtrusion");
    assert!(
        matches!(&part.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().y == 1.0 && !direction.inputs.is_empty())
    );
    assert!(
        matches!(&part.span, Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::Amount(_)) && matches!(end.as_ref(), Limit::Amount(_)))
    );
    let draft = part.draft.as_ref().unwrap();
    assert!(draft.end.is_some() && draft.start.is_some());
    assert!(matches!(draft.holes, Some(HoleDraft::WithOuter)));
    assert!(matches!(part.output.boolean, Some(Boolean::NewBody)));
    let negative = extrude("NegativeProfileNormal");
    assert!(matches!(
        negative.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true))
        })
    ));
    assert!(
        matches!(&negative.span, Some(Span::Between { start, end }) if matches!((start.as_ref(), end.as_ref()), (Limit::Amount(_), Limit::Amount(_))))
    );
    for (owner, name, expected) in [
        ("ToFace", "Offset", 2.5),
        ("Symmetric", "Length", 12.0),
        ("Symmetric", "TaperAngle", 5_f64.to_radians()),
        ("PartExtrusion", "LengthFwd", 7.0),
        ("PartExtrusion", "LengthRev", 3.0),
        ("PartExtrusion", "TaperAngle", 2_f64.to_radians()),
        ("PartExtrusion", "TaperAngleRev", 4_f64.to_radians()),
        ("NegativeProfileNormal", "LengthFwd", 5.0),
        ("NegativeProfileNormal", "LengthRev", -1.0),
    ] {
        let parameter = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner
                    == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                        feature(owner).id.clone(),
                    ))
                    && parameter
                        .name
                        .as_ref()
                        .is_some_and(|value| value.as_str() == name)
            })
            .unwrap();
        assert!(
            matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE),
            "{owner}.{name}"
        );
    }
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (owner, name, selector) in [
        ("ToFace", "UpToFace", "Face1"),
        ("ToShape", "UpToShape", "Face2"),
        ("PartExtrusion", "DirLink", "Edge1"),
    ] {
        let property = properties
            .iter()
            .find(|property| {
                property.owner.ends_with(&format!("#{owner}")) && property.name == name
            })
            .unwrap();
        assert_eq!(
            property.links()[0].as_ref().unwrap().subelements(),
            [selector]
        );
    }
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#PartExtrusion")
            && property.name == "FaceMakerClass"
            && property.xml.text().contains("Part::FaceMakerUnified")));
}

#[test]
fn derives_extrusion_direction_from_a_non_sketch_profile_frame() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Part2DObjectPython" name="Profile"/><Object type="PartDesign::Pocket" name="Pocket"/></Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0.7071067811865476" Q2="0" Q3="0.7071067811865476"/></Property></Properties></Object>
 <Object name="Pocket"><Properties Count="3"><Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="5"/></Property><Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("non-sketch profile extrusion");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Pocket"))
        .unwrap();
    let Operation::Extrude(extrude) = &feature.definition.operation else {
        panic!("pocket")
    };
    assert!(matches!(
        extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true))
        })
    ));
    assert!(matches!(
        extrude.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    assert!(extrude
        .profile
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|id| id.ends_with(":Profile")));
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#Profile")
            && property.name == "Placement"
            && property.xml.text().contains("0.7071067811865476")));
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn transfers_part_extrusion_symmetric_direction_magnitude() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::options::BodyForm;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Extrusion" name="Extrusion" id="2"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Extrusion"><Properties Count="6">
  <Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property>
 <Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="12"/></Property>
  <Property name="DirMode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Symmetric" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="3"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("symmetric Part extrusion");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Extrusion"))
        .unwrap();
    let Operation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { start, end }) if [start, end].iter().all(|limit| {
            matches!(limit.as_ref(), Limit::Amount(Dimension::Literal(length)) if length.get() == 6.0)
        }))
    );
    assert_eq!(extrude.output.body, Some(BodyForm::Sheet));
    let draft = extrude.draft.as_ref().unwrap();
    assert!(draft.start.is_none() && draft.end.is_some());
    assert!(result.ir().design.parameters.iter().any(|parameter| parameter.name.as_ref().is_some_and(|name| name.as_str() == "TaperAngle") && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 3_f64.to_radians()).abs() < EPS_ANGLE)));
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
}

#[test]
fn preserves_linkless_partdesign_extrusion_profile_and_direction() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::Span;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::selection::Picks;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="PartDesign::Pad" name="Pad" id="1"/></Objects>
<ObjectData Count="1"><Object name="Pad"><Properties Count="4">
 <Property name="Sketch" type="App::PropertyLink"><Link value=""/></Property>
 <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
 <Property name="Midplane" type="App::PropertyBool"><Bool value="false"/></Property>
 <Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = decode_document(document).expect("linkless pad");
    let feature = feature_of(result.ir(), "Pad");
    let Operation::Extrude(extrude) = &feature.definition.operation else {
        panic!("pad")
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert!(extrude
        .profile
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|id| id.ends_with(":Sketch")));
    assert!(matches!(
        extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false))
        })
    ));
    assert!(matches!(extrude.span, Some(Span::Between { .. })));
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn rejects_ambiguous_profile_carriers_without_selecting_a_sketch() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::selection::Picks;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Sketcher::SketchObject" name="SketchA" id="1"/>
 <Object type="Sketcher::SketchObject" name="SketchB" id="2"/>
 <Object type="PartDesign::Pad" name="MultipleTargets" id="3"/>
 <Object type="PartDesign::Pad" name="CompetingAliases" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="SketchA"><Properties Count="0"/></Object>
 <Object name="SketchB"><Properties Count="0"/></Object>
 <Object name="MultipleTargets"><Properties Count="2">
  <Property name="Profile" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="SketchA" sub=""/><Link obj="SketchB" sub=""/></LinkSubList></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
 </Properties></Object>
 <Object name="CompetingAliases"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="SketchA"/></Property>
  <Property name="Sketch" type="App::PropertyLink"><Link value="SketchB"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = decode_document(document).expect("ambiguous profile carriers");
    for name in ["MultipleTargets", "CompetingAliases"] {
        let feature = feature_of(result.ir(), name);
        let Operation::Extrude(extrude) = &feature.definition.operation else {
            panic!("{name}")
        };
        assert!(matches!(extrude.profile.picks, Picks::Unread));
        assert!(extrude
            .profile
            .native
            .as_ref()
            .unwrap()
            .iter()
            .any(|id| id.ends_with(":Profile")));
    }
    assert!(crate::test_support::non_component_losses(result.report()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn transfers_partdesign_mixed_extrusion_side_controls() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::options::LoopNesting;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="Part::Box" name="Target" id="2"/>
 <Object type="PartDesign::Pad" name="Mixed" id="3"/>
 <Object type="PartDesign::Pocket" name="Symmetric" id="4"/>
 <Object type="PartDesign::Pad" name="LegacyTwoLengths" id="5"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
</Objects>
<ObjectData Count="5">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Target"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Mixed"><Properties Count="15">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="SideType" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="-5"/></Property>
  <Property name="Type2" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="UpToShape2" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Target" sub="Face2"/></LinkSubList></Property>
 <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="3" valueZ="0"/></Property>
  <Property name="UseCustomVector" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Profile" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="2"/></Property>
  <Property name="TaperAngle2" type="App::PropertyAngle"><Float value="-3"/></Property>
  <Property name="Offset" type="App::PropertyDistance"><Float value="1"/></Property>
  <Property name="Offset2" type="App::PropertyDistance"><Float value="-2"/></Property>
  <Property name="AlongSketchNormal" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Symmetric"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="SideType" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Offset" type="App::PropertyDistance"><Float value="0.5"/></Property>
 </Properties></Object>
    <Object name="LegacyTwoLengths"><Properties Count="5">
    <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
    <Property name="Type" type="App::PropertyEnumeration"><Integer value="4"/></Property>
    <Property name="Length" type="App::PropertyLength"><Float value="6"/></Property>
    <Property name="Length2" type="App::PropertyLength"><Float value="2"/></Property>
    <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
    </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("mixed extrusion controls");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let extrude = |name: &str| {
        let Operation::Extrude(extrude) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        extrude
    };
    let mixed = extrude("Mixed");
    assert!(
        matches!(&mixed.span, Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::ToGeometry { .. }) && matches!(end.as_ref(), Limit::Amount(_)))
    );
    assert!(
        matches!(&mixed.direction, Some(ExtrudeDirection::Along { direction, lengths_along_normal: Some(Dimension::Literal(false)) }) if direction.resolved.as_ref().unwrap().as_raw().y == 1.0 && !direction.inputs.is_empty())
    );
    assert_eq!(mixed.loops, Some(LoopNesting::Alternate));
    assert!(
        mixed.draft.as_ref().unwrap().start.is_none()
            && mixed.draft.as_ref().unwrap().end.is_some()
    );
    let symmetric = extrude("Symmetric");
    assert!(
        matches!(&symmetric.span, Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::ThroughAll) && matches!(end.as_ref(), Limit::ThroughAll))
    );
    let legacy = extrude("LegacyTwoLengths");
    assert!(
        matches!(&legacy.span, Some(Span::Between { start, end }) if matches!(start.as_ref(), Limit::Amount(_)) && matches!(end.as_ref(), Limit::Amount(_)))
    );
    for (owner, name, expected) in [
        ("Mixed", "Length", -5.0),
        ("Mixed", "TaperAngle", 2_f64.to_radians()),
        ("Mixed", "TaperAngle2", -3_f64.to_radians()),
        ("LegacyTwoLengths", "Length", 6.0),
        ("LegacyTwoLengths", "Length2", 2.0),
    ] {
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|value| value.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PARAMETER_VALUE)), "{owner}.{name}");
    }
    let properties = result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (name, selector) in [("ReferenceAxis", "Edge1"), ("UpToShape2", "Face2")] {
        let property = properties
            .iter()
            .find(|property| property.owner.ends_with("#Mixed") && property.name == name)
            .unwrap();
        assert_eq!(
            property.links()[0].as_ref().unwrap().subelements(),
            [selector]
        );
    }
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn transfers_sketch_pad_and_pocket_design_history() {
    use cadmpeg_ir::design::container::{Container, Rollback};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::sketch::{SketchPlane, SketchRelation};
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    use cadmpeg_ir::design::refs::Member;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4" Dependencies="1">
  <ObjectDeps Name="Body" Count="0"/>
  <ObjectDeps Name="Sketch" Count="0"/>
  <ObjectDeps Name="Pad" Count="1"><Dep Name="Sketch"/></ObjectDeps>
  <ObjectDeps Name="Pocket" Count="2"><Dep Name="Pad"/><Dep Name="Sketch"/></ObjectDeps>
  <Object type="PartDesign::Body" name="Body" id="1"/>
  <Object type="Sketcher::SketchObject" name="Sketch" id="1"/>
  <Object type="PartDesign::Pad" name="Pad" id="2"/>
  <Object type="PartDesign::Pocket" name="Pocket" id="3"/>
</Objects>
<ObjectData Count="4">
  <Object name="Body"><Properties Count="2">
    <Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Sketch"/><Link value="Pad"/><Link value="Pocket"/></LinkList></Property>
    <Property name="Tip" type="App::PropertyLink"><Link value="Pocket"/></Property>
  </Properties></Object>
  <Object name="Sketch"><Properties Count="3">
    <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="4">
      <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="10" EndY="0"/><Construction value="0"/></Geometry>
      <Geometry type="Part::GeomLineSegment"><LineSegment StartX="10" StartY="0" EndX="10" EndY="5"/><Construction value="0"/></Geometry>
      <Geometry type="Part::GeomLineSegment"><LineSegment StartX="10" StartY="5" EndX="0" EndY="5"/><Construction value="0"/></Geometry>
      <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="5" EndX="0" EndY="0"/><Construction value="0"/></Geometry>
    </GeometryList></Property>
    <Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="2">
      <Constrain Type="2" First="0" FirstPos="0"/>
      <Constrain Name="Width" Type="7" Value="10" IsDriving="1" First="0" FirstPos="1" Second="1" SecondPos="1"/>
    </ConstraintList></Property>
    <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476"/></Property>
  </Properties></Object>
  <Object name="Pad"><Properties Count="2">
    <Property name="Sketch" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  </Properties></Object>
  <Object name="Pocket"><Properties Count="4">
    <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
    <Property name="Length" type="App::PropertyLength"><Float value="2.5"/></Property>
    <Property name="Suppressed" type="App::PropertyBool"><Bool value="true"/></Property>
    <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="Length" expression="Pad.Length / 4"/></ExpressionEngine></Property>
  </Properties></Object>
</ObjectData>
</Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("design history");
    let design = &result.ir().design;
    let [sketch] = design.sketches.as_slice() else {
        panic!("sketch")
    };
    assert_eq!(
        design
            .sketch_entities
            .iter()
            .filter(|entity| matches!(
                entity.definition,
                cadmpeg_ir::design::ops::sketch::EntityDefinition::Free(
                    cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { .. }
                )
            ))
            .count(),
        4
    );
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("sketch plane")
    };
    let frame = plane.resolved.as_ref().unwrap();
    assert_eq!(frame.origin.get().x, 1.0);
    assert!((frame.z_axis.as_raw().y + 1.0).abs() < EPS_AXIS_COMPONENT);
    assert_eq!(design.sketch_constraints.len(), 2);
    assert!(design
        .sketch_constraints
        .iter()
        .any(|constraint| matches!(constraint.relation, SketchRelation::Horizontal { .. })));
    assert!(design
        .sketch_constraints
        .iter()
        .any(|constraint| matches!(constraint.relation, SketchRelation::Distance { .. })));
    let feature = |name: &str| {
        design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let pad = feature("Pad");
    let pocket = feature("Pocket");
    let body = design
        .containers
        .iter()
        .find(|container| container.id().as_str() == "fcstd:design:container#Body")
        .unwrap();
    let Container::Ordered {
        members, rollback, ..
    } = body
    else {
        panic!("body")
    };
    assert!(
        matches!(members.as_slice(), [Member::Feature(first), Member::Feature(second), Member::Feature(third)] if first == &sketch.owner && second == &pad.id && third == &pocket.id)
    );
    assert_eq!(*rollback, Some(Rollback::End));
    assert_eq!(pocket.suppressed, Some(Dimension::Literal(true)));
    let parameter = |id: &cadmpeg_ir::design::ids::FeatureId| {
        design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner
                    == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                        id.clone(),
                    ))
                    && parameter
                        .name
                        .as_ref()
                        .is_some_and(|name| name.as_str() == "Length")
            })
            .unwrap()
    };
    let pad_length = parameter(&pad.id);
    let pocket_length = parameter(&pocket.id);
    let expression = cadmpeg_core::serde_erase::json::to_value(&pocket_length.definition).unwrap();
    assert_eq!(expression["value"]["value"]["text"], "$0 / 4");
    assert_eq!(
        expression["value"]["value"]["refs"][0]["target"]["value"],
        pad_length.id.as_str()
    );
    for (feature, parameter, expected) in [(pad, pad_length, 10.0), (pocket, pocket_length, 2.5)] {
        let Operation::Extrude(extrude) = &feature.definition.operation else {
            panic!("extrusion")
        };
        assert!(
            matches!(&extrude.profile.picks, Picks::Named(picks) if matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id == &sketch.id)))
        );
        assert!(
            matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::Amount(Dimension::Parameter(id)) if id == &parameter.id))
        );
        assert!(
            matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == expected)
        );
    }
    let Operation::Extrude(pad_op) = &pad.definition.operation else {
        panic!("unexpected branch")
    };
    assert!(matches!(pad_op.output.boolean, Some(Boolean::NewBody)));
    let Operation::Extrude(pocket_op) = &pocket.definition.operation else {
        panic!("unexpected branch")
    };
    assert!(matches!(
        pocket_op.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    let native_findings = crate::test_support::validate_native(result.ir());
    assert!(native_findings.is_empty(), "{native_findings:#?}");
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    let design_findings = validation
        .findings
        .iter()
        .filter(|finding| {
            finding
                .entity
                .as_deref()
                .is_some_and(|entity| entity.starts_with("fcstd:design:"))
        })
        .collect::<Vec<_>>();
    assert!(design_findings.is_empty(), "{design_findings:#?}");
}

#[test]
fn bool_selector_accepts_numeric_and_mixed_case_booleans() {
    // FreeCAD `App::PropertyBool::Restore` (`src/App/PropertyStandard.cpp`)
    // sets true only for exact `"true"`; `"1"` reads false.
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decodes");
    let pad = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Pad"))
        .expect("Pad");
    let Operation::Extrude(extrude) = &pad.definition.operation else {
        panic!("expected Extrude, got {:?}", pad.definition.operation);
    };
    assert!(
        matches!(
            &extrude.direction,
            Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(false))
            })
        ),
        "Reversed=1 reads false under PropertyBool::Restore, got {:?}",
        extrude.direction
    );
}

#[test]
fn expression_on_placement_rotation_angle_emits_parameter() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="1">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0.7071067811865475" Q3="0.7071067811865475" A="1.5707963267948966" Ox="0" Oy="0" Oz="1"/></Property>
 </Properties></Object>
 <Object name="Pad"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="0"/></Property>
  <Property name="ExpressionEngine" type="App::PropertyExpressionEngine"><ExpressionEngine count="1"><Expression path="TaperAngle" expression="Profile.Placement.Rotation.Angle"/></ExpressionEngine></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decodes");
    assert!(
        result.ir().design.parameters.iter().any(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Placement.Rotation.Angle")
        }),
        "{:?}",
        result.ir().design.parameters
    );
}

#[test]
fn unreadable_reversed_flag_on_draft_and_thickness_keeps_operation_native() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="Base" id="1"/>
 <Object type="PartDesign::Thickness" name="Shell" id="2"/>
 <Object type="PartDesign::Draft" name="Draft" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Base"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Shell"><Properties Count="3">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="maybe"/></Property>
 </Properties></Object>
 <Object name="Draft"><Properties Count="4">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face2"/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="5"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="maybe"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decodes");
    for name in ["Shell", "Draft"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .expect(name);
        assert!(
            matches!(feature.definition.operation, Operation::Native { .. }),
            "{name} should stay native, got {:?}",
            feature.definition.operation
        );
    }
}

#[test]
fn pad_up_to_last_with_taper_has_no_draft() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
 <Object type="PartDesign::Pad" name="Pad" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="TaperAngle" type="App::PropertyAngle"><Float value="5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decodes");
    let pad = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Pad"))
        .expect("Pad");
    let Operation::Extrude(extrude) = &pad.definition.operation else {
        panic!("expected Extrude, got {:?}", pad.definition.operation);
    };
    assert!(
        extrude.draft.is_none(),
        "UpToLast pad should have no draft: {:?}",
        extrude.draft
    );
}

#[test]
fn midplane_pad_and_pocket_keep_non_length_terminations() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="10">
 <Object type="Sketcher::SketchObject" name="Sketch" id="1"/>
 <Object type="Part::Box" name="Target" id="2"/>
 <Object type="PartDesign::Pad" name="PadLast" id="3"/>
 <Object type="PartDesign::Pad" name="PadFirst" id="4"/>
 <Object type="PartDesign::Pad" name="PadFace" id="5"/>
 <Object type="PartDesign::Pad" name="PadShape" id="6"/>
 <Object type="PartDesign::Pocket" name="PocketAll" id="7"/>
 <Object type="PartDesign::Pocket" name="PocketFirst" id="8"/>
 <Object type="PartDesign::Pocket" name="PocketFace" id="9"/>
 <Object type="PartDesign::Pocket" name="PocketShape" id="10"/>
</Objects>
<ObjectData Count="10">
 <Object name="Sketch"><Properties Count="0"/></Object>
 <Object name="Target"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="PadLast"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="PadFirst"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="PadFace"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UpToFace" type="App::PropertyLinkSub"><LinkSub value="Target" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="PadShape"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UpToShape" type="App::PropertyLinkSub"><LinkSub value="Target" count="1"><Sub value="Face2"/></LinkSub></Property>
 </Properties></Object>
 <Object name="PocketAll"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="PocketFirst"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="PocketFace"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UpToFace" type="App::PropertyLinkSub"><LinkSub value="Target" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="PocketShape"><Properties Count="4">
  <Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="5"/></Property>
  <Property name="Midplane" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UpToShape" type="App::PropertyLinkSub"><LinkSub value="Target" count="1"><Sub value="Face2"/></LinkSub></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("decodes");
    let extrude = |name: &str| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap();
        let Operation::Extrude(extrude) = &feature.definition.operation else {
            panic!("{name}");
        };
        extrude
    };
    assert!(
        matches!(
            &extrude("PocketAll").span,
            Some(Span::Between { start, end })
                if matches!(start.as_ref(), Limit::ThroughAll)
                    && matches!(end.as_ref(), Limit::ThroughAll)
        ),
        "PocketAll: {:?}",
        extrude("PocketAll").span
    );
    for (name, expected) in [
        ("PadLast", "last"),
        ("PadFirst", "next"),
        ("PadFace", "geometry"),
        ("PadShape", "geometry"),
        ("PocketFirst", "next"),
        ("PocketFace", "geometry"),
        ("PocketShape", "geometry"),
    ] {
        let span = &extrude(name).span;
        let Some(Span::Symmetric {
            amount: None,
            measure: None,
            limit: Some(limit),
        }) = span
        else {
            panic!("{name}: expected symmetric limit, got {span:?}");
        };
        match (expected, limit.as_ref()) {
            ("last", Limit::Last)
            | ("next", Limit::Next)
            | ("geometry", Limit::ToGeometry { .. }) => {}
            _ => panic!("{name}: unexpected limit {limit:?}"),
        }
    }
}

mod remaining;
