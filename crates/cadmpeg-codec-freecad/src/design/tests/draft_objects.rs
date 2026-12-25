// SPDX-License-Identifier: Apache-2.0
//! `Draft` objects outside a Body whose class is not read: those that
//! `draft_objects.FCStd` stores, and made-up ones with the shape that
//! `cam-1.1.4.FCStd` stores for a text.

use std::io::Cursor;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::of_object;
use crate::test_support::test_archive::{assert_valid_document, decode_entries, entry_payloads};
use crate::FcstdCodec;

const CAM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd"
));

const DRAFT_OBJECTS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/draft_objects.FCStd"
));

const SHAPE: &str = r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="ShapeString.Shape.brp"/></Property>"#;

/// An object `Drawn` of runtime type `kind`, whose Proxy names `class` of
/// `module`, and a compound of it.
fn decode(kind: &str, (module, class): (&str, &str), more: &[&str]) -> DecodeResult {
    let count = 2 + more.len();
    let more = more.concat();
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="{kind}" name="Drawn" id="1"/><Object type="Part::Compound" name="Group" id="2"/></Objects>
<ObjectData Count="2">
<Object name="Drawn"><Properties Count="{count}">
<Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="{module}" class="{class}"/></Property>
<Property name="Size" type="App::PropertyLength"><Float value="5"/></Property>{more}
</Properties></Object>
<Object name="Group"><Properties Count="1">
<Property name="Links" type="App::PropertyLinkList"><LinkList count="1"><Link value="Drawn"/></LinkList></Property>
</Properties></Object>
</ObjectData></Document>"#
    );
    let payloads = entry_payloads(CAM);
    let decoded = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        (
            "ShapeString.Shape.brp",
            payloads["ShapeString.Shape.brp"].as_slice(),
        ),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    decoded
}

fn feature<'a>(decoded: &'a DecodeResult, name: &str) -> Option<&'a Feature> {
    decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| of_object(feature, name))
}

#[test]
fn an_unread_draft_object_is_a_native_feature_that_an_operation_can_pick() {
    for (kind, proxy) in [
        (
            "Part::Part2DObjectPython",
            ("draftobjects.shapestring", "ShapeString"),
        ),
        ("Part::FeaturePython", ("draftobjects.made_up", "MadeUp")),
    ] {
        let decoded = decode(kind, proxy, &[SHAPE]);
        let drawn = feature(&decoded, "Drawn").unwrap();
        let FeatureOperation::Native { native_options, .. } = &drawn.definition.operation else {
            panic!("{:?}", drawn.definition.operation);
        };
        assert!(matches!(
            native_options.get("fcstd:Proxy.class"),
            Some(NativeOption::Text(Dimension::Literal(class))) if class.as_str() == proxy.1
        ));
        assert!(native_options.contains_key("fcstd:Size"));
        let retained = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "feature.native-kind-retained")
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>();
        assert!(
            matches!(retained.as_slice(), [message] if message.contains("Drawn")),
            "{retained:?}"
        );

        let FeatureOperation::Combine(group) =
            &feature(&decoded, "Group").unwrap().definition.operation
        else {
            panic!("{kind}");
        };
        let Picks::Named(picks) = &group.tools.picks else {
            panic!("{:?}", group.tools);
        };
        assert!(matches!(
            picks.as_slice(),
            [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if *id == drawn.id)
        ));
    }
}

/// `Prism` extrudes the closed wire. `Block` extrudes the filled rectangle,
/// which is a sketch.
#[test]
fn each_stored_draft_curve_and_point_is_a_native_feature() {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(DRAFT_OBJECTS), &DecodeOptions::default())
        .unwrap();
    assert_valid_document(decoded.ir());
    let retained = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "feature.native-kind-retained")
        .count();
    let drawn = [
        ("Wire", "Wire", "fcstd:Closed"),
        ("Wire001", "Wire", "fcstd:Closed"),
        ("Wire002", "Wire", "fcstd:Closed"),
        ("Circle", "Circle", "fcstd:Radius"),
        ("Arc", "Circle", "fcstd:FirstAngle"),
        ("Polygon", "Polygon", "fcstd:FacesNumber"),
        ("Polygon001", "Polygon", "fcstd:FacesNumber"),
        ("BSpline", "BSpline", "fcstd:Parameterization"),
        ("Point", "Point", "fcstd:X"),
    ];
    assert_eq!(retained, drawn.len());
    for (name, class, option) in drawn {
        let drawn = feature(&decoded, name).unwrap_or_else(|| panic!("{name}"));
        let FeatureOperation::Native { native_options, .. } = &drawn.definition.operation else {
            panic!("{:?}", drawn.definition.operation);
        };
        assert!(matches!(
            native_options.get("fcstd:Proxy.class"),
            Some(NativeOption::Text(Dimension::Literal(stored))) if stored.as_str() == class
        ));
        assert!(native_options.contains_key(option), "{name}");
    }

    let profile = |name: &str| {
        let operation = &feature(&decoded, name).unwrap().definition.operation;
        let FeatureOperation::Extrude(extrude) = operation else {
            panic!("{operation:?}");
        };
        extrude.profile.picks.clone()
    };
    let outline = &feature(&decoded, "Wire001").unwrap().id;
    let picks = profile("Prism");
    assert!(
        matches!(
            &picks,
            Picks::Named(picks) if matches!(
                picks.as_slice(),
                [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if id == outline)
            )
        ),
        "{picks:?}"
    );
    let rectangle = feature(&decoded, "Rectangle").unwrap();
    let FeatureOperation::Sketch(outline) = &rectangle.definition.operation else {
        panic!("{:?}", rectangle.definition.operation);
    };
    let picks = profile("Block");
    assert!(
        matches!(
            &picks,
            Picks::Named(picks) if matches!(
                picks.as_slice(),
                [pick] if matches!(
                    &pick.target,
                    PickTarget::SketchLoopRegion { sketch, .. } if sketch == outline
                )
            )
        ),
        "{picks:?}"
    );
}

/// The process states the resource of a CAM job, and the product layer an
/// array. An object with no shape holds no geometry of the design.
#[test]
fn an_object_that_another_layer_states_is_no_draft_feature() {
    let text = ("draftobjects.shapestring", "ShapeString");
    let resource = r#"<Property name="PathResource" type="App::PropertyString"><String value="Model"/></Property>"#;
    let cases: [(&str, (&str, &str), &[&str]); 4] = [
        ("Part::Part2DObjectPython", text, &[SHAPE, resource]),
        ("Part::Part2DObjectPython", text, &[]),
        (
            "Part::FeaturePython",
            ("draftobjects.array", "Array"),
            &[SHAPE],
        ),
        ("Part::FeaturePython", ("another.module", "Text"), &[SHAPE]),
    ];
    for (kind, proxy, more) in cases {
        let decoded = decode(kind, proxy, more);
        assert!(feature(&decoded, "Drawn").is_none(), "{kind} {proxy:?}");
    }
}
