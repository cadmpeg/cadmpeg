//! Carrier admission tests for shape binders.

use crate::design::tests::definition;
use crate::test_support::test_archive::archive;
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn distinguishes_absent_and_malformed_shape_binder_carriers() {
    fn document(mutation: Option<(&str, &str, &str)>) -> String {
        let choose = |object: &str, name: &str, default: &str| {
            mutation
                .filter(|(target_object, target_name, _)| {
                    *target_object == object && *target_name == name
                })
                .map_or_else(
                    || default.to_owned(),
                    |(_, _, replacement)| replacement.to_owned(),
                )
        };
        let shape_binder = [
            r#"<Property name="Support" type="App::PropertyLinkSubListGlobal"><LinkSubList count="1"><Link obj="Source" sub="Face1"/></LinkSubList></Property>"#.to_owned(),
            choose(
                "ShapeBind",
                "TraceSupport",
                r#"<Property name="TraceSupport" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
        ]
        .join("");
        let subshape_binder = [
            r#"<Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink name="Source" sub="Edge1"/></XLinkSubList></Property>"#.to_owned(),
            choose(
                "SubBind",
                "Fuse",
                r#"<Property name="Fuse" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubBind",
                "MakeFace",
                r#"<Property name="MakeFace" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
            choose(
                "SubBind",
                "Offset",
                r#"<Property name="Offset" type="App::PropertyFloat"><Float value="-2.5"/></Property>"#,
            ),
            choose(
                "SubBind",
                "OffsetJoinType",
                r#"<Property name="OffsetJoinType" type="App::PropertyEnumeration"><Integer value="2"/></Property>"#,
            ),
            choose(
                "SubBind",
                "OffsetFill",
                r#"<Property name="OffsetFill" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubBind",
                "OffsetOpenResult",
                r#"<Property name="OffsetOpenResult" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubBind",
                "OffsetIntersection",
                r#"<Property name="OffsetIntersection" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubBind",
                "ClaimChildren",
                r#"<Property name="ClaimChildren" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubBind",
                "Relative",
                r#"<Property name="Relative" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
            choose(
                "SubBind",
                "BindMode",
                r#"<Property name="BindMode" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#,
            ),
            choose(
                "SubBind",
                "PartialLoad",
                r#"<Property name="PartialLoad" type="App::PropertyBool"><Bool value="true"/></Property>"#,
            ),
            choose(
                "SubBind",
                "BindCopyOnChange",
                r#"<Property name="BindCopyOnChange" type="App::PropertyEnumeration"><Integer value="2"/></Property>"#,
            ),
            choose(
                "SubBind",
                "Refine",
                r#"<Property name="Refine" type="App::PropertyBool"><Bool value="false"/></Property>"#,
            ),
        ]
        .join("");
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="Source" id="1"/>
 <Object type="PartDesign::ShapeBinder" name="ShapeBind" id="2"/>
 <Object type="PartDesign::SubShapeBinder" name="SubBind" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Source"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="20"/></Property><Property name="Width" type="App::PropertyLength"><Float value="20"/></Property><Property name="Height" type="App::PropertyLength"><Float value="5"/></Property></Properties></Object>
 <Object name="ShapeBind"><Properties Count="{shape_count}">{shape_binder}</Properties></Object>
 <Object name="SubBind"><Properties Count="{subshape_count}">{subshape_binder}</Properties></Object>
</ObjectData></Document>"#,
            shape_count = shape_binder.matches("<Property ").count(),
            subshape_count = subshape_binder.matches("<Property ").count(),
        )
    }

    fn decode(document: &str) -> cadmpeg_ir::codec::DecodeResult {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("shape binder carriers")
    }

    fn assert_native(result: &cadmpeg_ir::codec::DecodeResult, name: &str, kind: &str) {
        let actual = definition(result, name).operation();
        assert!(
            matches!(
                actual,
                FeatureOperation::Native { kind: value, .. } if value.as_str() == kind
            ),
            "{name} expected native {kind}, got {actual:?}"
        );
        let losses = result.report().losses.iter();
        let native = losses
            .filter(|loss| loss.code.local_code() == "feature.native-kind-retained")
            .map(|loss| loss.provenance.as_ref().and_then(|at| at.tag.clone()))
            .collect::<Vec<_>>();
        let object = crate::native::native_id("object", name);
        assert_eq!(native, [Some(object)]);
    }

    let shape_absent = decode(&document(Some(("ShapeBind", "TraceSupport", ""))));
    assert!(matches!(
        definition(&shape_absent, "ShapeBind"),
        FeatureDefinition::Operation(FeatureOperation::Binder {
            construction: cadmpeg_ir::features::binders::BinderConstruction::Shape {
                trace_support: false
            },
            ..
        })
    ));
    // The design link has no place for what a binder does to the shapes.
    let of_binder = |loss: &cadmpeg_ir::report::loss::LossNote, name: &str| {
        loss.code.local_code() == "feature.native-value-omitted"
            && loss
                .message
                .starts_with(&format!("feature fcstd:design:feature#{name}:"))
    };
    assert!(non_placement_losses(shape_absent.report())
        .iter()
        .all(|loss| of_binder(loss, "SubBind")));

    for name in [
        "Fuse",
        "MakeFace",
        "Offset",
        "OffsetJoinType",
        "OffsetFill",
        "OffsetOpenResult",
        "OffsetIntersection",
        "ClaimChildren",
        "Relative",
        "BindMode",
        "PartialLoad",
        "BindCopyOnChange",
        "Refine",
    ] {
        let result = decode(&document(Some(("SubBind", name, ""))));
        let operation = definition(&result, "SubBind").operation();
        let FeatureOperation::Binder { construction, .. } = operation else {
            panic!("subshape binder")
        };
        let cadmpeg_ir::features::binders::BinderConstruction::SubShape {
            lifecycle,
            placement,
            copy_on_change,
            claim_children,
            fuse,
            make_face,
            partial_load,
            refine,
            offset,
            ..
        } = construction
        else {
            panic!("subshape binder construction")
        };
        assert_eq!(
            *lifecycle,
            if name == "BindMode" {
                cadmpeg_ir::features::binders::BinderLifecycle::Synchronized
            } else {
                cadmpeg_ir::features::binders::BinderLifecycle::Frozen
            }
        );
        assert_eq!(
            *placement,
            if name == "Relative" {
                cadmpeg_ir::features::binders::BinderPlacement::Relative
            } else {
                cadmpeg_ir::features::binders::BinderPlacement::Global
            }
        );
        assert_eq!(
            *copy_on_change,
            if name == "BindCopyOnChange" {
                cadmpeg_ir::features::binders::BinderCopyOnChange::Disabled
            } else {
                cadmpeg_ir::features::binders::BinderCopyOnChange::Mutated
            }
        );
        assert_eq!(*claim_children, name != "ClaimChildren");
        assert_eq!(*fuse, name != "Fuse");
        assert_eq!(*make_face, name == "MakeFace");
        assert_eq!(*partial_load, name != "PartialLoad");
        assert_eq!(*refine, name == "Refine");
        if name == "Offset" {
            assert!(offset.is_none());
        } else {
            let offset = offset.as_ref().expect("selected offset");
            assert!((offset.distance.get() + 2.5).abs() <= f64::EPSILON);
            assert_eq!(
                offset.join,
                if name == "OffsetJoinType" {
                    cadmpeg_ir::features::binders::BinderOffsetJoin::Arcs
                } else {
                    cadmpeg_ir::features::binders::BinderOffsetJoin::Intersection
                }
            );
            assert_eq!(offset.fill, name != "OffsetFill");
            assert_eq!(offset.open_result, name != "OffsetOpenResult");
            assert_eq!(offset.intersection, name != "OffsetIntersection");
        }
        assert!(
            non_placement_losses(result.report())
                .iter()
                .all(|loss| of_binder(loss, "SubBind") || of_binder(loss, "ShapeBind")),
            "{name}"
        );
    }

    let malformed_bools = [
        ("App::PropertyString", r#"<String value="true"/>"#),
        ("App::PropertyInteger", r#"<Integer value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="bad"/>"#),
        (
            "App::PropertyBool",
            r#"<Wrapper><Bool value="true"/></Wrapper>"#,
        ),
        (
            "App::PropertyBool",
            r#"<Bool value="false"/><Bool value="true"/>"#,
        ),
        ("App::PropertyBool", r#"<Bool value="1"/>"#),
        ("App::PropertyBool", r#"<Bool value="2"/>"#),
    ];
    for object in ["ShapeBind", "SubBind"] {
        let names = if object == "ShapeBind" {
            vec!["TraceSupport"]
        } else {
            vec![
                "Fuse",
                "MakeFace",
                "OffsetFill",
                "OffsetOpenResult",
                "OffsetIntersection",
                "ClaimChildren",
                "Relative",
                "PartialLoad",
                "Refine",
            ]
        };
        for name in names {
            for (type_name, value) in malformed_bools {
                let replacement =
                    format!(r#"<Property name="{name}" type="{type_name}">{value}</Property>"#);
                let result = decode(&document(Some((object, name, &replacement))));
                assert_native(
                    &result,
                    if object == "ShapeBind" {
                        "ShapeBind"
                    } else {
                        "SubBind"
                    },
                    if object == "ShapeBind" {
                        "PartDesign::ShapeBinder"
                    } else {
                        "PartDesign::SubShapeBinder"
                    },
                );
            }
        }
    }

    let malformed_enumerations = [
        ("App::PropertyInteger", r#"<Integer value="1"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="bad"/>"#),
        (
            "App::PropertyEnumeration",
            r#"<Wrapper><Integer value="1"/></Wrapper>"#,
        ),
        (
            "App::PropertyEnumeration",
            r#"<Integer value="0"/><Integer value="1"/>"#,
        ),
        ("App::PropertyEnumeration", r#"<Integer value="-1"/>"#),
        ("App::PropertyEnumeration", r#"<Integer value="99"/>"#),
    ];
    for name in ["BindMode", "BindCopyOnChange", "OffsetJoinType"] {
        for (type_name, value) in malformed_enumerations {
            let replacement =
                format!(r#"<Property name="{name}" type="{type_name}">{value}</Property>"#);
            let result = decode(&document(Some(("SubBind", name, &replacement))));
            assert_native(&result, "SubBind", "PartDesign::SubShapeBinder");
        }
    }

    let malformed_offset = [
        ("App::PropertyLength", r#"<Float value="-2.5"/>"#),
        ("App::PropertyFloat", r#"<Float value="bad"/>"#),
        ("App::PropertyFloat", r#"<Float value="NaN"/>"#),
        (
            "App::PropertyFloat",
            r#"<Wrapper><Float value="-2.5"/></Wrapper>"#,
        ),
        (
            "App::PropertyFloat",
            r#"<Float value="-2.5"/><Float value="-1.0"/>"#,
        ),
    ];
    for (type_name, value) in malformed_offset {
        let replacement =
            format!(r#"<Property name="Offset" type="{type_name}">{value}</Property>"#);
        let result = decode(&document(Some(("SubBind", "Offset", &replacement))));
        assert_native(&result, "SubBind", "PartDesign::SubShapeBinder");
    }
}

#[test]
fn transfers_shape_and_subshape_binder_construction() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="Source" id="1"/>
 <Object type="PartDesign::CoordinateSystem" name="Context" id="2"/>
 <Object type="PartDesign::ShapeBinder" name="ShapeBind" id="3"/>
 <Object type="PartDesign::SubShapeBinder" name="SubBind" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Source"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Context"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="ShapeBind"><Properties Count="2"><Property name="Support" type="App::PropertyLinkSubListGlobal"><LinkSubList count="1"><Link obj="Source" sub="Face1 Face2"/></LinkSubList></Property><Property name="TraceSupport" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object>
 <Object name="SubBind"><Properties Count="15">
  <Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="2"><XLink name="Source" sub="Edge1"/><XLink file="library.FCStd" name="RemotePart" sub="Face3"/></XLinkSubList></Property>
  <Property name="Context" type="App::PropertyXLink"><XLink name="Context"/></Property>
  <Property name="ClaimChildren" type="App::PropertyBool"><Bool value="true"/></Property><Property name="Relative" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Fuse" type="App::PropertyBool"><Bool value="true"/></Property><Property name="MakeFace" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="BindMode" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="PartialLoad" type="App::PropertyBool"><Bool value="true"/></Property><Property name="BindCopyOnChange" type="App::PropertyEnumeration"><Integer value="2"/></Property><Property name="Refine" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Offset" type="App::PropertyFloat"><Float value="-2.5"/></Property><Property name="OffsetJoinType" type="App::PropertyEnumeration"><Integer value="2"/></Property><Property name="OffsetFill" type="App::PropertyBool"><Bool value="true"/></Property><Property name="OffsetOpenResult" type="App::PropertyBool"><Bool value="true"/></Property><Property name="OffsetIntersection" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("binders");
    let definition = |name: &str| {
        result
            .ir()
            .model
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .expect("feature")
            .evaluation
            .definition()
    };
    assert!(
        matches!(definition("ShapeBind"), cadmpeg_ir::features::FeatureDefinition::Operation(cadmpeg_ir::features::FeatureOperation::Binder { sources, construction: cadmpeg_ir::features::binders::BinderConstruction::Shape { trace_support: true } }) if sources.len() == 1 && sources[0].subelements == ["Face1", "Face2"])
    );
    let cadmpeg_ir::features::FeatureDefinition::PostProcess {
        operation,
        refine: false,
        ..
    } = definition("SubBind")
    else {
        panic!("subshape binder post-processing");
    };
    let cadmpeg_ir::features::FeatureOperation::Binder {
        sources,
        construction:
            cadmpeg_ir::features::binders::BinderConstruction::SubShape {
                lifecycle,
                placement,
                copy_on_change,
                claim_children,
                fuse,
                make_face,
                partial_load,
                refine,
                offset: Some(offset),
                context: Some(context),
            },
    } = operation
    else {
        panic!("subshape binder");
    };
    assert_eq!(sources.len(), 2);
    assert!(
        matches!(sources[1].target, cadmpeg_ir::features::binders::BinderTarget::External { ref document, ref object } if document == "library.FCStd" && object == "RemotePart")
    );
    assert_eq!(
        *lifecycle,
        cadmpeg_ir::features::binders::BinderLifecycle::Frozen
    );
    assert_eq!(
        *placement,
        cadmpeg_ir::features::binders::BinderPlacement::Global
    );
    assert_eq!(
        *copy_on_change,
        cadmpeg_ir::features::binders::BinderCopyOnChange::Mutated
    );
    assert!(*claim_children && *fuse && !*make_face && *partial_load && !*refine);
    assert_eq!(offset.distance.get(), -2.5);
    assert_eq!(
        offset.join,
        cadmpeg_ir::features::binders::BinderOffsetJoin::Intersection
    );
    assert!(matches!(
        context,
        cadmpeg_ir::features::binders::BinderTarget::Feature { .. }
    ));
    let losses = non_placement_losses(result.report());
    assert_eq!(losses.len(), 2, "{losses:?}");
    for (loss, name, values) in [
        (&losses[0], "ShapeBind", "TraceSupport"),
        (
            &losses[1],
            "SubBind",
            "Fuse, Offset, binder context, binder support",
        ),
    ] {
        assert_eq!(loss.code.local_code(), "feature.native-value-omitted");
        let feature = format!("fcstd:design:feature#{name}");
        assert!(loss.message.contains(&feature) && loss.message.contains(values));
    }
}
