// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

#[test]
fn visible_link_to_hidden_original() {
    assert_link_visibility(false, true);
}

#[test]
fn hidden_link_to_visible_original() {
    assert_link_visibility(true, false);
}

#[test]
fn hidden_link_to_hidden_original() {
    assert_link_visibility(false, false);
}

#[test]
fn hidden_link_array_to_hidden_original() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Original"/><Object type="App::Link" name="Link"/></Objects>
<ObjectData Count="2">
<Object name="Original"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="shape"/></Property></Properties></Object>
<Object name="Link"><Properties Count="4"><Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Original"/></Property><Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property><Property name="ShowElement" type="App::PropertyBool"><Bool value="false"/></Property><Property name="VisibilityList" type="App::PropertyBoolList"><BoolList value="00"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Original"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let shape = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("GuiDocument.xml", gui),
        ("shape", shape),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].visible, Some(false));
    let links: Vec<_> = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .is_some_and(|id| id.ends_with("#Link"))
        })
        .collect();
    assert_eq!(links.len(), 2);
    assert!(links.iter().all(|link| link.visible == Some(false)));
}

#[test]
fn hidden_part_hides_child_body() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="App::Part" name="Part"/><Object type="Part::Feature" name="Child"/></Objects><ObjectData Count="2"><Object name="Part"><Properties Count="1"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Child"/></LinkList></Property></Properties></Object><Object name="Child"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="shape"/></Property></Properties></Object></ObjectData></Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Part"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let shape = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("GuiDocument.xml", gui),
        ("shape", shape),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    let steps = ["Part", "Child"]
        .into_iter()
        .map(|name| {
            let occurrence = ir
                .model
                .occurrences
                .iter()
                .find(|occurrence| {
                    occurrence
                        .native_ref
                        .as_ref()
                        .map(cadmpeg_ir::ids::Identity::as_str)
                        .is_some_and(|id| id.ends_with(&format!("#{name}")))
                })
                .unwrap();
            PathStep {
                occurrence: StepRef::Occurrence(occurrence.id.clone()),
                configuration: None,
            }
        })
        .collect();
    let target = InstanceTarget {
        entity: AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
        path: Some(OccurrencePath(steps)),
        state: None,
    };
    assert!(!ir.effective_visibility(&target).unwrap());
    let plan = cadmpeg_codec_usd::UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text.matches("token visibility = \"invisible\"").count(),
        1,
        "{text}"
    );
}

fn assert_link_visibility(original: bool, link: bool) {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Feature" name="Original"/><Object type="App::Link" name="Link"/></Objects>
<ObjectData Count="2">
<Object name="Original"><Properties Count="2"><Property name="Shape" type="Part::PropertyPartShape"><Part file="shape"/></Property><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
<Object name="Link"><Properties Count="1"><Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Original"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let gui = format!(
        r#"<Document SchemaVersion="1"><ViewProviderData Count="2"><ViewProvider name="Original"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="{original}"/></Property></Properties></ViewProvider><ViewProvider name="Link"><Properties Count="1"><Property name="Visibility" type="App::PropertyBool"><Bool value="{link}"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#
    );
    let shape = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("GuiDocument.xml", gui.as_bytes()),
        ("shape", shape),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(
        ir.geometry.bodies[0].visible,
        if original {
            Some(true)
        } else if link {
            None
        } else {
            Some(false)
        }
    );
    for (name, shown) in [("Original", original), ("Link", link)] {
        let occurrence = ir
            .model
            .occurrences
            .iter()
            .find(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    .is_some_and(|id| id.ends_with(&format!("#{name}")))
            })
            .unwrap();
        assert_eq!(occurrence.visible != Some(false), shown, "{name}");
        let target = InstanceTarget {
            entity: AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
            path: Some(OccurrencePath(vec![PathStep {
                occurrence: StepRef::Occurrence(occurrence.id.clone()),
                configuration: None,
            }])),
            state: None,
        };
        assert_eq!(ir.effective_visibility(&target).unwrap(), shown, "{name}");
    }
    let plan = cadmpeg_codec_usd::UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    if original || link {
        assert_eq!(
            text.matches("token visibility = \"invisible\"").count(),
            1,
            "{text}"
        );
    }
    for (name, shown) in [("Original", original), ("Link", link)] {
        let prim = text
            .split(&format!("displayName = \"fcstd:native:object#{name}\""))
            .nth(1)
            .unwrap_or_else(|| panic!("missing {name}: {text}"));
        let prim = prim.split('}').next().unwrap();
        assert_eq!(
            !prim.contains("token visibility = \"invisible\""),
            shown,
            "{name}: {text}"
        );
    }
}
