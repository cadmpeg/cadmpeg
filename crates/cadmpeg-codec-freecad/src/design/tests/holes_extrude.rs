// SPDX-License-Identifier: Apache-2.0
//! Design holes-extrude transfer unit tests.

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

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
        .find(|feature| feature.name.as_deref() == Some("Hole"))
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
            matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12),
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
        .find(|feature| feature.name.as_deref() == Some("Hole"))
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
    assert_eq!(result.report().losses.len(), 1);
    assert_eq!(
        result.report().losses[0].code,
        crate::loss::FreecadLossCode::FeatureOperandNotTransferred
            .note("")
            .code
    );
    let findings = cadmpeg_ir::validate_neutral(result.ir(), Vec::new())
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
fn distinguishes_absent_and_malformed_hole_enumerations() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::{
        CenterSource, HoleBottom, HoleHead, HolePositions, HoleShape,
    };
    use cadmpeg_ir::design::ops::shared::Limit;
    let hole_document = |target: &str, type_name: &str, value: &str| {
        let property = if target.is_empty() {
            String::new()
        } else {
            format!(r#"<Property name="{target}" type="{type_name}">{value}</Property>"#)
        };
        let thread_type = if target == "ThreadType" || target.is_empty() {
            String::new()
        } else {
            r#"<Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#
                .to_owned()
        };
        let properties = format!("{thread_type}{property}");
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Locations" id="1"/><Object type="PartDesign::Hole" name="Hole" id="2"/></Objects>
<ObjectData Count="2"><Object name="Locations"><Properties Count="0"/></Object><Object name="Hole"><Properties Count="{count}"><Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property><Property name="Diameter" type="App::PropertyLength"><Float value="6"/></Property><Property name="Depth" type="App::PropertyLength"><Float value="25"/></Property><Property name="DrillPointAngle" type="App::PropertyAngle"><Float value="118"/></Property>{properties}</Properties></Object></ObjectData></Document>"#,
            count = 4 + properties.matches("<Property ").count(),
        )
    };
    let decode = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("hole enumeration document")
    };

    let absent = decode(&hole_document("", "", ""));
    let feature = absent
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Hole"))
        .unwrap();
    let Operation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let HolePositions::Points {
        centers: Some(centers),
        ..
    } = &hole.positions
    else {
        panic!("centers")
    };
    assert_eq!(
        centers.iter().copied().collect::<Vec<_>>(),
        [CenterSource::Circles, CenterSource::Arcs]
    );
    assert!(matches!(
        hole.extent,
        Some(Limit::Amount(Dimension::Parameter(_)))
    ));
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore")
    };
    assert!(matches!(bore.head, Some(HoleHead::Plain)));
    assert!(matches!(bore.bottom, Some(HoleBottom::DrillPoint { .. })));
    assert!(hole.thread.is_none() && hole.standard.is_none());
    assert!(absent.ir().design.parameters.iter().any(|parameter| parameter.name.as_ref().is_some_and(|name| name.as_str() == "Depth") && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 25.0)));
    assert!(absent.report().losses.is_empty());

    let malformed_values = [
        ("App::PropertyEnumeration", r#"<Integer value="bad"/>"#),
        ("App::PropertyString", r#"<String value="0"/>"#),
        ("App::PropertyInteger", r#"<Integer value="0"/>"#),
        (
            "App::PropertyEnumeration",
            r#"<Wrapper><Integer value="0"/></Wrapper>"#,
        ),
        (
            "App::PropertyEnumeration",
            r#"<Integer value="0"/><Integer value="1"/>"#,
        ),
        ("App::PropertyEnumeration", r#"<Integer value="-1"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="99"/>"#),
    ];
    for target in [
        "ThreadType",
        "HoleCutType",
        "DepthType",
        "DrillPoint",
        "ThreadDepthType",
        "ThreadDirection",
    ] {
        for (type_name, value) in malformed_values {
            let result = decode(&hole_document(target, type_name, value));
            let feature = result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| feature.name.as_deref() == Some("Hole"))
                .unwrap();
            assert!(
                matches!(&feature.definition.operation, Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Hole")
            );
            crate::test_support::assert_native_feature_losses(
                &result,
                &["Hole"],
                "feature.native-kind-retained",
                false,
            );
        }
    }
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
            .namespace("fcstd")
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
        ),
        (
            "non-custom enumeration",
            "App::PropertyEnumeration",
            r#"<Integer value="0"/>"#,
            None,
        ),
        (
            "missing custom marker",
            "App::PropertyEnumeration",
            r#"<Integer value="0"/><CustomEnumList count="1"><Enum value="M6"/></CustomEnumList>"#,
            None,
        ),
        (
            "invalid custom marker",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="false"/><CustomEnumList count="1"><Enum value="M6"/></CustomEnumList>"#,
            None,
        ),
        (
            "missing custom list",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/>"#,
            None,
        ),
        (
            "nested enum is not a leaf",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="2"><Wrapper><Enum value="wrong"/></Wrapper><Enum value="M8"/></CustomEnumList>"#,
            None,
        ),
        (
            "count mismatch",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="2"><Enum value="M6"/></CustomEnumList>"#,
            None,
        ),
        (
            "uppercase label attribute",
            "App::PropertyEnumeration",
            r#"<Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum Value="M6"/></CustomEnumList>"#,
            None,
        ),
        (
            "out of range index",
            "App::PropertyEnumeration",
            r#"<Integer value="2" CustomEnum="true"/><CustomEnumList count="2"><Enum value="M6"/><Enum value="M8"/></CustomEnumList>"#,
            None,
        ),
        (
            "wrong runtime type",
            "App::PropertyInteger",
            r#"<Integer value="0"><Enum value="wrong"/></Integer>"#,
            None,
        ),
    ];

    for (case, type_name, value, expected) in cases {
        let result = decode(type_name, value);
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Hole"))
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
        assert!(result.report().losses.is_empty(), "{case}");
        assert!(
            retains_thread_size_property(&result, value),
            "{case}: native property was not retained"
        );
    }
}

#[test]
fn distinguishes_absent_and_malformed_hole_flags() {
    let base_properties = [
        (
            "BaseProfileType",
            r#"<Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="7"/></Property>"#,
        ),
        (
            "Threaded",
            r#"<Property name="Threaded" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "ModelThread",
            r#"<Property name="ModelThread" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "CosmeticThread",
            r#"<Property name="CosmeticThread" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "DrillForDepth",
            r#"<Property name="DrillForDepth" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "Tapered",
            r#"<Property name="Tapered" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "UseCustomThreadClearance",
            r#"<Property name="UseCustomThreadClearance" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "AllowMultiFace",
            r#"<Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "ThreadType",
            r#"<Property name="ThreadType" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#,
        ),
        (
            "ThreadDirection",
            r#"<Property name="ThreadDirection" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#,
        ),
        (
            "ThreadDepthType",
            r#"<Property name="ThreadDepthType" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#,
        ),
    ];
    let hole_document = |target: &str, replacement: Option<&str>| {
        let mut properties = String::from(
            r#"<Property name="Profile" type="App::PropertyLink"><Link value="Locations"/></Property><Property name="Diameter" type="App::PropertyLength"><Float value="6"/></Property><Property name="Depth" type="App::PropertyLength"><Float value="25"/></Property><Property name="DrillPointAngle" type="App::PropertyAngle"><Float value="118"/></Property><Property name="TaperedAngle" type="App::PropertyAngle"><Float value="60"/></Property><Property name="CustomThreadClearance" type="App::PropertyLength"><Float value="0.2"/></Property>"#,
        );
        for (name, property) in base_properties {
            if name != target {
                properties.push_str(property);
            }
        }
        if let Some(replacement) = replacement {
            properties.push_str(replacement);
        }
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Locations" id="1"/><Object type="PartDesign::Hole" name="Hole" id="2"/></Objects><ObjectData Count="2"><Object name="Locations"><Properties Count="0"/></Object><Object name="Hole"><Properties Count="{count}">{properties}</Properties></Object></ObjectData></Document>"#,
            count = properties.matches("<Property ").count(),
        )
    };
    let decode = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("hole flag document")
    };
    let assert_native = |result: &cadmpeg_ir::codec::DecodeResult| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Hole"))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, cadmpeg_ir::design::feature::FeatureOperation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Hole")
        );
        crate::test_support::assert_native_feature_losses(
            result,
            &["Hole"],
            "feature.native-kind-retained",
            false,
        );
    };

    let targets = [
        "Threaded",
        "ModelThread",
        "CosmeticThread",
        "DrillForDepth",
        "Tapered",
        "UseCustomThreadClearance",
        "AllowMultiFace",
        "BaseProfileType",
    ];
    for target in targets {
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::feature::FeatureOperation as Operation;
        use cadmpeg_ir::design::ops::dressup::{
            CenterSource, DepthTo, HoleBottom, HolePositions, HoleShape,
        };
        use cadmpeg_ir::design::options::NativeOption;
        let result = decode(&hole_document(target, None));
        assert!(result.report().losses.is_empty(), "{target}");
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Hole"))
            .unwrap();
        let Operation::Hole(hole) = &feature.definition.operation else {
            panic!("{target}")
        };
        let HoleShape::Bore(bore) = &hole.shape else {
            panic!("bore")
        };
        match target {
            "Threaded" => assert!(hole.standard.is_some() && hole.thread.is_none()),
            "ModelThread" => assert!(matches!(
                hole.native_options.get("fcstd:ModelThread"),
                Some(NativeOption::Bool(Dimension::Literal(false)))
            )),
            "CosmeticThread" => assert!(matches!(
                hole.native_options.get("fcstd:CosmeticThread"),
                Some(NativeOption::Bool(Dimension::Literal(false)))
            )),
            "DrillForDepth" => assert!(matches!(
                bore.bottom,
                Some(HoleBottom::DrillPoint {
                    depth_to: Some(DepthTo::Shoulder),
                    ..
                })
            )),
            "Tapered" => assert!(bore.taper.is_none()),
            "UseCustomThreadClearance" => assert!(!hole
                .native_options
                .contains_key("fcstd:CustomThreadClearance")),
            "AllowMultiFace" => assert!(!hole.native_options.contains_key("fcstd:AllowMultiFace")),
            "BaseProfileType" => assert!(
                matches!(&hole.positions, HolePositions::Points { centers: Some(centers), .. } if centers.iter().copied().collect::<Vec<_>>() == [CenterSource::Circles, CenterSource::Arcs])
            ),
            _ => unreachable!(),
        }
    }

    let valid = [
        (
            "Threaded",
            r#"<Property name="Threaded" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "ModelThread",
            r#"<Property name="ModelThread" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "CosmeticThread",
            r#"<Property name="CosmeticThread" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "DrillForDepth",
            r#"<Property name="DrillForDepth" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "Tapered",
            r#"<Property name="Tapered" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "UseCustomThreadClearance",
            r#"<Property name="UseCustomThreadClearance" type="App::PropertyBool"><Bool value="true"/></Property>"#,
        ),
        (
            "AllowMultiFace",
            r#"<Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>"#,
        ),
        (
            "BaseProfileType",
            r#"<Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="1"/></Property>"#,
        ),
    ];
    for (target, replacement) in valid {
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::feature::FeatureOperation as Operation;
        use cadmpeg_ir::design::ops::dressup::{
            CenterSource, DepthTo, HoleBottom, HolePositions, HoleShape,
        };
        use cadmpeg_ir::design::options::NativeOption;
        let result = decode(&hole_document(target, Some(replacement)));
        if target == "Tapered" {
            assert_eq!(result.report().losses.len(), 1);
            assert_eq!(
                result.report().losses[0].code.local_code(),
                "feature.operand-not-transferred"
            );
        } else {
            assert!(result.report().losses.is_empty(), "{target}");
        }
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Hole"))
            .unwrap();
        let Operation::Hole(hole) = &feature.definition.operation else {
            panic!("{target}")
        };
        let HoleShape::Bore(bore) = &hole.shape else {
            panic!("bore")
        };
        match target {
            "Threaded" => assert!(hole.thread.is_some() && hole.standard.is_none()),
            "ModelThread" => assert!(matches!(
                hole.native_options.get("fcstd:ModelThread"),
                Some(NativeOption::Bool(Dimension::Literal(true)))
            )),
            "CosmeticThread" => assert!(matches!(
                hole.native_options.get("fcstd:CosmeticThread"),
                Some(NativeOption::Bool(Dimension::Literal(true)))
            )),
            "DrillForDepth" => assert!(matches!(
                bore.bottom,
                Some(HoleBottom::DrillPoint {
                    depth_to: Some(DepthTo::Tip),
                    ..
                })
            )),
            "Tapered" => assert!(bore.taper.is_some()),
            "UseCustomThreadClearance" => {
                assert!(matches!(
                    hole.native_options.get("fcstd:CustomThreadClearance"),
                    Some(NativeOption::Length(_))
                ));
                assert!(result.ir().design.parameters.iter().any(|parameter| parameter.name.as_ref().is_some_and(|name| name.as_str() == "CustomThreadClearance") && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 0.2)));
            }
            "AllowMultiFace" => assert!(matches!(
                hole.native_options.get("fcstd:AllowMultiFace"),
                Some(NativeOption::Bool(Dimension::Literal(false)))
            )),
            "BaseProfileType" => assert!(
                matches!(&hole.positions, HolePositions::Points { centers: Some(centers), .. } if centers.iter().copied().collect::<Vec<_>>() == [CenterSource::Points])
            ),
            _ => unreachable!(),
        }
    }

    let malformed_bool_values = [
        ("App::PropertyString", r#"<String value="false"/>"#),
        ("App::PropertyInteger", r#"<Integer value="0"/>"#),
        ("App::PropertyBool", r#"<Bool value="bad"/>"#),
        (
            "App::PropertyBool",
            r#"<Wrapper><Bool value="false"/></Wrapper>"#,
        ),
        (
            "App::PropertyBool",
            r#"<Bool value="false"/><Bool value="true"/>"#,
        ),
        ("App::PropertyBool", r#"<Bool value="2"/>"#),
    ];
    for target in [
        "Threaded",
        "ModelThread",
        "CosmeticThread",
        "DrillForDepth",
        "Tapered",
        "UseCustomThreadClearance",
        "AllowMultiFace",
    ] {
        for (type_name, value) in malformed_bool_values {
            let replacement =
                format!(r#"<Property name="{target}" type="{type_name}">{value}</Property>"#);
            assert_native(&decode(&hole_document(target, Some(&replacement))));
        }
    }

    let malformed_integer_values = [
        ("App::PropertyString", r#"<String value="1"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="1"/>"#),
        ("App::PropertyInteger", r#"<Integer value="bad"/>"#),
        (
            "App::PropertyInteger",
            r#"<Wrapper><Integer value="1"/></Wrapper>"#,
        ),
        (
            "App::PropertyInteger",
            r#"<Integer value="1"/><Integer value="7"/>"#,
        ),
        ("App::PropertyInteger", r#"<Integer value="-1"/>"#),
    ];
    for (type_name, value) in malformed_integer_values {
        let replacement =
            format!(r#"<Property name="BaseProfileType" type="{type_name}">{value}</Property>"#);
        assert_native(&decode(&hole_document(
            "BaseProfileType",
            Some(&replacement),
        )));
    }
    for value in ["0", "8"] {
        let replacement = format!(
            r#"<Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="{value}"/></Property>"#
        );
        assert_native(&decode(&hole_document(
            "BaseProfileType",
            Some(&replacement),
        )));
    }

    let high_bits = decode(&hole_document(
        "BaseProfileType",
        Some(
            r#"<Property name="BaseProfileType" type="App::PropertyInteger"><Integer value="99"/></Property>"#,
        ),
    ));
    assert!(high_bits.report().losses.is_empty());
    let feature = high_bits
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Hole"))
        .unwrap();
    let cadmpeg_ir::design::feature::FeatureOperation::Hole(hole) = &feature.definition.operation
    else {
        panic!("hole")
    };
    assert!(
        matches!(&hole.positions, cadmpeg_ir::design::ops::dressup::HolePositions::Points { centers: Some(centers), .. } if centers.iter().copied().collect::<Vec<_>>() == [cadmpeg_ir::design::ops::dressup::CenterSource::Points, cadmpeg_ir::design::ops::dressup::CenterSource::Circles])
    );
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
        .find(|feature| feature.name.as_deref() == Some("Hole"))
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
    assert!(result.report().losses.is_empty());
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
        matches!(&negative.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::Amount(_)))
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
            matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12),
            "{owner}.{name}"
        );
    }
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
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
        .find(|feature| feature.name.as_deref() == Some("Pocket"))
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
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#Profile")
            && property.name == "Placement"
            && property.xml.text().contains("0.7071067811865476")));
    assert!(result.report().losses.is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn transfers_part_extrusion_symmetric_direction_magnitude() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::Span;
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
        .find(|feature| feature.name.as_deref() == Some("Extrusion"))
        .unwrap();
    let Operation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Symmetric { amount: Some(Dimension::Literal(length)), .. }) if length.get() == 12.0)
    );
    assert_eq!(extrude.output.body, Some(BodyForm::Sheet));
    assert!(extrude.draft.as_ref().unwrap().end.is_some());
    assert!(result.ir().design.parameters.iter().any(|parameter| parameter.name.as_ref().is_some_and(|name| name.as_str() == "TaperAngle") && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - 3_f64.to_radians()).abs() < 1e-12)));
    assert!(result.report().losses.is_empty());
}

#[test]
fn distinguishes_absent_and_malformed_part_extrusion_direction_mode() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    let malformed_values = [
        "<Integer value=\"bad\"/>",
        "<String value=\"0\"/>",
        "<Wrapper><Integer value=\"0\"/></Wrapper>",
        "<Integer value=\"0\"/><Integer value=\"1\"/>",
        "<Integer value=\"-1\"/>",
        "<Integer value=\"99\"/>",
    ];
    let absent_document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Profile"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Profile"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="5"><Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property><Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="5"/></Property><Property name="LengthFwd" type="App::PropertyDistance"><Float value="5"/></Property><Property name="LengthRev" type="App::PropertyDistance"><Float value="0"/></Property><Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(absent_document)),
            &DecodeOptions::default(),
        )
        .expect("absent direction mode");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Extrusion"))
        .unwrap();
    let Operation::Extrude(extrude) = &feature.definition.operation else {
        panic!("extrusion")
    };
    assert!(
        matches!(&extrude.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().z == 1.0)
    );
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(end.as_ref(), Limit::Amount(_)))
    );
    assert!(result.ir().design.parameters.iter().any(|parameter| parameter.name.as_ref().is_some_and(|name| name.as_str() == "LengthFwd") && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 5.0)));
    assert!(result.report().losses.is_empty());
    assert_valid_document(result.ir());

    for value in malformed_values {
        let property = if value.starts_with("<String") {
            format!(r#"<Property name="DirMode" type="App::PropertyString">{value}</Property>"#)
        } else {
            format!(
                r#"<Property name="DirMode" type="App::PropertyEnumeration">{value}</Property>"#
            )
        };
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Profile"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Profile"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="6"><Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property><Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="5"/></Property>{property}<Property name="LengthFwd" type="App::PropertyDistance"><Float value="5"/></Property><Property name="LengthRev" type="App::PropertyDistance"><Float value="0"/></Property><Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("malformed direction mode");
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Extrusion"))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, Operation::Native { kind, .. } if kind.as_str() == "fcstd:Part::Extrusion")
        );
        assert_valid_document(result.ir());
    }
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
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("linkless pad");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Pad"))
        .unwrap();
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
    assert!(result.report().losses.is_empty());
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
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("ambiguous profile carriers");
    for name in ["MultipleTargets", "CompetingAliases"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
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
    assert!(result.report().losses.is_empty());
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
        mixed.draft.as_ref().unwrap().start.is_some()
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
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.owner == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(feature(owner).id.clone())) && parameter.name.as_ref().is_some_and(|value| value.as_str() == name) && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < 1e-12)), "{owner}.{name}");
    }
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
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
fn distinguishes_absent_and_malformed_partdesign_extrusion_selectors() {
    fn pad_operation(
        result: &cadmpeg_ir::codec::DecodeResult,
    ) -> &cadmpeg_ir::design::feature::FeatureOperation {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Pad"))
            .unwrap()
            .definition
            .operation
    }
    let malformed_values = [
        "<Integer value=\"bad\"/>",
        "<String value=\"4\"/>",
        "<Wrapper><Integer value=\"4\"/></Wrapper>",
        "<Integer value=\"4\"/><Integer value=\"0\"/>",
        "<Integer value=\"-1\"/>",
        "<Integer value=\"99\"/>",
    ];
    for target in ["SideType", "Type", "Type2"] {
        let absent_document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Pad" name="Pad"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Pad"><Properties Count="{count}"><Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>{side_type}{pad_type}{pad_type2}<Property name="Length" type="App::PropertyLength"><Float value="6"/></Property><Property name="Length2" type="App::PropertyLength"><Float value="2"/></Property><Property name="UseCustomVector" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property></Properties></Object></ObjectData></Document>"#,
            count = 7,
            side_type = if target == "SideType" {
                ""
            } else {
                r#"<Property name="SideType" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#
            },
            pad_type = if target == "Type" {
                ""
            } else {
                r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#
            },
            pad_type2 = if target == "Type2" {
                ""
            } else {
                r#"<Property name="Type2" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#
            },
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&absent_document)),
                &DecodeOptions::default(),
            )
            .expect("absent extrusion selector");
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
            pad_operation(&result)
        else {
            panic!("pad")
        };
        let Some(cadmpeg_ir::design::ops::shared::Span::Between { start, end }) = &extrude.span
        else {
            panic!("span")
        };
        assert!(matches!(
            end.as_ref(),
            cadmpeg_ir::design::ops::shared::Limit::Amount(_)
        ));
        if target == "SideType" {
            assert!(matches!(
                start.as_ref(),
                cadmpeg_ir::design::ops::shared::Limit::AtOrigin
            ));
        } else {
            assert!(matches!(
                start.as_ref(),
                cadmpeg_ir::design::ops::shared::Limit::Amount(_)
            ));
        }
        assert!(result.ir().design.parameters.iter().any(|parameter| parameter.name.as_ref().is_some_and(|name| name.as_str() == "Length") && matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 6.0)));
        assert_valid_document(result.ir());

        for value in malformed_values {
            let property = match value {
                value if value.starts_with("<String") => {
                    format!(
                        r#"<Property name="{target}" type="App::PropertyString">{value}</Property>"#
                    )
                }
                value => format!(
                    r#"<Property name="{target}" type="App::PropertyEnumeration">{value}</Property>"#
                ),
            };
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Pad" name="Pad"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="0"/></Object>
<Object name="Pad"><Properties Count="{count}"><Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>{side_type}{pad_type}{pad_type2}<Property name="Length" type="App::PropertyLength"><Float value="6"/></Property><Property name="Length2" type="App::PropertyLength"><Float value="2"/></Property><Property name="UseCustomVector" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property></Properties></Object></ObjectData></Document>"#,
                count = if target == "Type" { 7 } else { 8 },
                side_type = if target == "SideType" {
                    property.as_str()
                } else if target == "Type" {
                    ""
                } else {
                    r#"<Property name="SideType" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#
                },
                pad_type = if target == "Type" {
                    property.as_str()
                } else {
                    r#"<Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#
                },
                pad_type2 = if target == "Type2" {
                    property.as_str()
                } else {
                    r#"<Property name="Type2" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#
                },
            );
            let result = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document)),
                    &DecodeOptions::default(),
                )
                .expect("malformed extrusion selector");
            assert!(
                matches!(pad_operation(&result), cadmpeg_ir::design::feature::FeatureOperation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::Pad")
            );
            assert_valid_document(result.ir());
        }
    }
}

#[test]
fn distinguishes_absent_and_malformed_partdesign_extrusion_flags() {
    fn flag_document(target: &str, replacement: Option<&str>) -> String {
        let property = |name: &str, value: &str| {
            if target == name {
                replacement.unwrap_or_default().to_owned()
            } else {
                format!(
                    r#"<Property name="{name}" type="App::PropertyBool"><Bool value="{value}"/></Property>"#
                )
            }
        };
        let side_properties = format!(
            r#"<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>
<Property name="SideType" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
<Property name="Length" type="App::PropertyLength"><Float value="6"/></Property>
<Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="1" valueY="0" valueZ="0"/></Property>
{use_custom}
{along_normal}
{reversed}
{allow_multi_face}
{midplane}"#,
            use_custom = property("UseCustomVector", "true"),
            along_normal = property("AlongSketchNormal", "false"),
            reversed = property("Reversed", "false"),
            allow_multi_face = property("AllowMultiFace", "true"),
            midplane = property("Midplane", "false"),
        );
        let count = side_properties.matches("<Property ").count();
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="PartDesign::Pad" name="Pad"/><Object type="PartDesign::Pocket" name="Pocket"/></Objects>
<ObjectData Count="3"><Object name="Sketch"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Pad"><Properties Count="{count}">{side_properties}</Properties></Object>
<Object name="Pocket"><Properties Count="{count}">{side_properties}</Properties></Object></ObjectData></Document>"#
        )
    }

    fn extrude<'a>(
        result: &'a cadmpeg_ir::codec::DecodeResult,
        name: &str,
    ) -> &'a cadmpeg_ir::design::ops::swept::Extrude {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
            &feature.definition.operation
        else {
            panic!("{name}")
        };
        extrude
    }
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::options::LoopNesting;

    let malformed_values = [
        r#"<Property name="TARGET" type="App::PropertyString"><String value="true"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyInteger"><Integer value="1"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Bool value="1"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Wrapper><Bool value="true"/></Wrapper></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Bool value="false"/><Bool value="true"/></Property>"#,
    ];
    for target in [
        "Midplane",
        "UseCustomVector",
        "AlongSketchNormal",
        "Reversed",
        "AllowMultiFace",
    ] {
        let absent = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&flag_document(target, None))),
                &DecodeOptions::default(),
            )
            .expect("absent extrusion flag");
        for name in ["Pad", "Pocket"] {
            let value = extrude(&absent, name);
            match target {
                "Midplane" => assert!(
                    matches!(&value.span, Some(Span::Between { start, .. }) if matches!(start.as_ref(), Limit::AtOrigin))
                ),
                "AlongSketchNormal" => assert!(matches!(
                    &value.direction,
                    Some(ExtrudeDirection::Along {
                        lengths_along_normal: Some(Dimension::Literal(true)),
                        ..
                    })
                )),
                "AllowMultiFace" => assert_eq!(value.loops, Some(LoopNesting::OneLevel)),
                "Reversed" => assert!(
                    matches!(&value.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().x == 1.0)
                ),
                "UseCustomVector" => assert!(
                    matches!(&value.direction, Some(ExtrudeDirection::ProfileNormal { reversed: Some(Dimension::Literal(reversed)) }) if *reversed == (name == "Pocket"))
                ),
                _ => unreachable!(),
            }
        }
        assert_valid_document(absent.ir());

        let valid_value = if target == "Midplane" {
            "true"
        } else if target == "AlongSketchNormal" {
            "false"
        } else {
            "true"
        };
        let valid_property = format!(
            r#"<Property name="{target}" type="App::PropertyBool"><Bool value="{valid_value}"/></Property>"#
        );
        let valid = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&flag_document(target, Some(&valid_property)))),
                &DecodeOptions::default(),
            )
            .expect("valid extrusion flag");
        for name in ["Pad", "Pocket"] {
            let value = extrude(&valid, name);
            match target {
                "Midplane" => assert!(matches!(value.span, Some(Span::Symmetric { .. }))),
                "AlongSketchNormal" => assert!(matches!(
                    &value.direction,
                    Some(ExtrudeDirection::Along {
                        lengths_along_normal: Some(Dimension::Literal(false)),
                        ..
                    })
                )),
                "AllowMultiFace" => assert_eq!(value.loops, Some(LoopNesting::Alternate)),
                "Reversed" => assert!(
                    matches!(&value.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().x == -1.0)
                ),
                "UseCustomVector" => assert!(
                    matches!(&value.direction, Some(ExtrudeDirection::Along { direction, .. }) if direction.resolved.as_ref().unwrap().as_raw().x == 1.0)
                ),
                _ => unreachable!(),
            }
        }
        assert_valid_document(valid.ir());

        for malformed in malformed_values {
            let replacement = malformed.replace("TARGET", target);
            let result = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&flag_document(target, Some(&replacement)))),
                    &DecodeOptions::default(),
                )
                .expect("malformed extrusion flag");
            for name in ["Pad", "Pocket"] {
                let feature = result
                    .ir()
                    .design
                    .features
                    .iter()
                    .find(|feature| feature.name.as_deref() == Some(name))
                    .unwrap();
                assert!(
                    matches!(&feature.definition.operation, Operation::Native { kind, .. } if kind.as_str() == format!("fcstd:PartDesign::{name}"))
                );
            }
            assert_eq!(result.report().losses.len(), 2);
            assert_valid_document(result.ir());
        }
    }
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
    assert!((frame.z_axis.as_raw().y + 1.0).abs() < 1e-12);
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
            .find(|feature| feature.name.as_deref() == Some(name))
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
    let parameter = |id: &cadmpeg_ir::features::FeatureId| {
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
        unreachable!()
    };
    assert!(matches!(pad_op.output.boolean, Some(Boolean::NewBody)));
    let Operation::Extrude(pocket_op) = &pocket.definition.operation else {
        unreachable!()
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
        cadmpeg_ir::validate_neutral(result.ir(), Vec::new()).expect("validate the neutral model");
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

/// `TaperAngle2` states the draft of a second, independent side. A one-sided
/// pad has no second side, so a malformed value there maps nowhere and the
/// feature decodes; a two-sided pad carries it, so the same value refuses.
#[test]
fn a_second_side_draft_is_read_only_by_the_extent_that_carries_one() {
    let document = |side_type: u32| {
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::Pad" name="Pad" id="3"/>
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
</Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="0"/></Object>
 <Object name="Pad"><Properties Count="6">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="SideType" type="App::PropertyEnumeration"><Integer value="{side_type}"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Type2" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="TaperAngle2" type="App::PropertyAngle"><Float value="120"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
        )
    };

    let one_sided = FcstdCodec.decode(
        &mut Cursor::new(archive(&document(0))),
        &DecodeOptions::default(),
    );
    assert!(
        one_sided.is_ok(),
        "a one-sided pad states no second side to receive TaperAngle2"
    );

    let two_sided = FcstdCodec.decode(
        &mut Cursor::new(archive(&document(1))),
        &DecodeOptions::default(),
    );
    let error = two_sided
        .expect_err("a two-sided pad carries the second side's draft")
        .to_string();
    assert!(error.contains("TaperAngle2"), "{error}");
}

#[test]
fn implicit_extrusion_length_preserves_a_large_finite_direction() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Profile"/><Object type="Part::Extrusion" name="Extrusion"/></Objects>
<ObjectData Count="2"><Object name="Profile"><Properties Count="0"/></Object>
<Object name="Extrusion"><Properties Count="4">
<Property name="Base" type="App::PropertyLink"><Link value="Profile"/></Property>
<Property name="Dir" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1e200"/></Property>
<Property name="LengthFwd" type="App::PropertyDistance"><Float value="0"/></Property>
<Property name="LengthRev" type="App::PropertyDistance"><Float value="0"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Extrusion"))
        .unwrap();
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &feature.definition.operation
    else {
        panic!("extrude")
    };
    assert!(
        matches!(&extrude.span, Some(cadmpeg_ir::design::ops::shared::Span::Between { end, .. }) if matches!(end.as_ref(), cadmpeg_ir::design::ops::shared::Limit::Amount(cadmpeg_ir::design::dimension::Dimension::Literal(length)) if length.get() == 1e200))
    );
}
