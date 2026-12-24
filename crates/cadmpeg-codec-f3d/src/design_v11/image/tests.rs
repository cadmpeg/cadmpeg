// SPDX-License-Identifier: Apache-2.0

use super::super::body::tests::{group, picks, scope, scope_at, Document, Stated, SCOPE, STREAM};
use super::*;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::assets::{Asset, AssetData, AssetId};

const ASSET: &str = "f3d:model:asset#image";

/// The header of a PNG image of 200 by 100 pixels.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\xc8\0\0\0\x64";

/// A JPEG image of 200 by 100 pixels, with an application segment and a table
/// before its frame header.
const JPEG: &[u8] =
    b"\xff\xd8\xff\xe0\0\x04ab\xff\xc4\0\x03c\xff\xc0\0\x0b\x08\0\x64\0\xc8\x01\x01\x11\0";

/// `document` with the embedded image `name`, whose bytes are `data`.
fn with_image(mut document: Document, name: &str, data: &[u8]) -> Document {
    document.ir.model.assets = vec![Asset::try_new(
        AssetId::mint(ASSET).unwrap(),
        Some(name.to_owned()),
        None,
        AssetContent::Embedded {
            data: AssetData::new(data.to_vec()).unwrap(),
        },
        None,
    )
    .unwrap()];
    document
}

fn near(value: f64, expected: f64) -> bool {
    (value - expected).abs() < 1e-12
}

#[test]
fn a_canvas_states_its_image_and_its_frame_in_millimetres() {
    let stated = |name: &str| {
        let mut wire = crate::test_support::canvas::canvas_wire_fixture();
        wire["id"] = cadmpeg_core::json!(format!("{STREAM}:canvas#0"));
        let mut document = Document::new([scope_at(DesignFeatureKind::Canvas, 103)]);
        document
            .records
            .design_canvas_images
            .push(json::from_value(wire).unwrap());
        with_image(document, name, b"image").stated()
    };
    let option = |stated: &Stated, name: &str| {
        let FeatureOperation::Native {
            kind,
            marker: Some(TimelineMarker::ReferenceImage),
            native_options,
            ..
        } = &stated.operation
        else {
            panic!("expected a native operation")
        };
        assert_eq!(kind.as_str(), "f3d:Canvas");
        native_options
            .get(&CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name).unwrap())
            .cloned()
    };
    let read = stated("image.png");
    assert!(read.complete());
    assert_eq!(
        option(&read, "asset"),
        Some(NativeOption::Text(Dimension::Literal(
            NonBlankString::new(ASSET).unwrap()
        )))
    );
    // The origin corner lies at (-2, -1) cm of the plane at (1, 2, 3) cm,
    // whose axes are x and z.
    for (name, expected) in [
        ("origin_x", -10.0),
        ("origin_y", 20.0),
        ("origin_z", 20.0),
        ("bound_1_u", 50.0),
        ("bound_1_v", 50.0),
    ] {
        assert_eq!(
            option(&read, name),
            Some(NativeOption::Length(Dimension::Literal(
                Length::new(expected).unwrap()
            ))),
            "{name}"
        );
    }
    for (name, value) in [
        ("visible", true),
        ("mirror_u", false),
        ("mirror_v", false),
        ("display_through", true),
    ] {
        assert_eq!(
            option(&read, name),
            Some(NativeOption::Bool(Dimension::Literal(value))),
            "{name}"
        );
    }
    assert_eq!(
        option(&read, "opacity"),
        Some(NativeOption::Real(Dimension::Literal(
            Fraction::new(0.75).unwrap().into()
        )))
    );
    let unnamed = stated("other.png");
    assert!(unnamed.marked && unnamed.lost("the image"));
    assert_eq!(option(&unnamed, "asset"), None);
}

/// A decal on face 11 whose vectors are 2 cm along x and 1 cm along y about
/// (1, 2, 3) cm, with these flag bytes and this normal along z.
fn decal(flags: [u8; 3], normal: f64, data: &[u8]) -> Stated {
    framed_decal(flags, [0.0, 0.0, normal], 4, data)
}

/// The decal with this normal and this count of zero bytes before it.
fn framed_decal(flags: [u8; 3], normal: [f64; 3], gap: u8, data: &[u8]) -> Stated {
    edited_decal(flags, normal, gap, data, |_| {})
}

fn edited_decal(
    flags: [u8; 3],
    normal: [f64; 3],
    gap: u8,
    data: &[u8],
    edit: impl FnOnce(&mut serde_json::Value),
) -> Stated {
    let mut document = Document::new([scope(DesignFeatureKind::Decal)]).groups([group(
        0,
        24,
        &[11],
        DesignOperandRole::BODIES_A,
    )]);
    let image = decal_image(flags, normal, gap, edit);
    document.records.design_decal_images.push(image);
    with_image(document, "mark.png", data).stated()
}

/// The image record of the decal.
fn decal_image(
    flags: [u8; 3],
    normal: [f64; 3],
    gap: u8,
    edit: impl FnOnce(&mut serde_json::Value),
) -> DesignDecalImage {
    let mut wire = cadmpeg_core::json!({
        "id": format!("{STREAM}:decal#0"), "scope_record_index": SCOPE,
        "scope_layout": "compact", "asset_reference_offset": 222,
        "scope_code": 96, "scope_code_offset": 232, "target_group_record_index": 24,
        "target_group_reference_offset": 234, "asset_class_tag": "258",
        "asset_record_index": 17, "asset_byte_offset": 100, "asset_frame_length": 30,
        "asset_entity_suffix": 50, "asset_entity_reference_offset": 120,
        "name_class_tag": "279", "name_record_index": 18, "name_byte_offset": 130,
        "name_frame_length": 41, "asset_name": "mark.png", "asset_name_offset": 155,
        "placement": {
            "byte_offset": 0, "class_tag": "267", "type_version": 7, "vertex_count": 3, "ordinal": 1,
            "u_axis": [2.0, 0.0, 0.0], "v_axis": [0.0, 1.0, 0.0],
            "flag_bytes": cadmpeg_ir::native::bytes::NativeBytes::from(flags),
            "scalar_separator": 1, "reference_separator": 1, "normal_gap": gap, "normal": normal,
            "origin": [1.0, 2.0, 3.0], "image_name": "mark", "triangle_index_count": 3
        }
    });
    edit(&mut wire);
    json::from_value(wire).unwrap()
}

fn placement(stated: &Stated) -> &DecalPlacement {
    let FeatureOperation::Decal(decal) = &stated.operation else {
        panic!("expected a decal")
    };
    decal.placement.as_ref().expect("a placement")
}

#[test]
fn a_decal_states_its_image_its_faces_and_its_size() {
    let root_two = std::f64::consts::SQRT_2;
    for data in [PNG, JPEG] {
        let stated = decal([1, 0, 0], 1.0, data);
        assert!(stated.complete());
        let FeatureOperation::Decal(stored) = &stated.operation else {
            panic!("expected a decal")
        };
        assert_eq!(stored.image.as_str(), ASSET);
        assert_eq!(picks(&stored.faces).len(), 1);
        let extent = |value: &Option<Dimension<PositiveLength>>| match value {
            Some(Dimension::Literal(value)) => value.get(),
            _ => panic!("expected a literal"),
        };
        let placement = placement(&stated);
        // The larger side of the image is 200 pixels.
        assert!(near(extent(&placement.width), root_two * 20.0));
        assert!(near(extent(&placement.height), root_two * 10.0 * 0.5));
    }
}

#[test]
fn the_flags_and_the_normal_of_a_decal_state_its_frame_and_its_mirror() {
    for (flags, normal, x, z, mirrored) in [
        ([1, 0, 0], 1.0, 1.0, 1.0, false),
        ([1, 1, 0], 1.0, 1.0, 1.0, true),
        ([1, 0, 1], 1.0, -1.0, 1.0, true),
        ([1, 1, 1], 1.0, -1.0, 1.0, false),
        ([1, 0, 0], -1.0, -1.0, -1.0, true),
    ] {
        let stated = decal(flags, normal, PNG);
        assert!(stated.complete());
        let placement = placement(&stated);
        assert_eq!(placement.mirrored, Some(mirrored));
        let frame = placement.frame.resolved.as_ref().unwrap();
        assert_eq!(frame.origin.get(), Point3::new(10.0, 20.0, 30.0));
        assert_eq!(*frame.x_axis.as_raw(), Vector3::new(x, 0.0, 0.0));
        assert_eq!(*frame.z_axis.as_raw(), Vector3::new(0.0, 0.0, z));
        assert_eq!(z, normal);
        assert_eq!(*frame.y_axis.as_raw(), Vector3::new(0.0, z * x, 0.0));
        assert_eq!(
            frame.x_axis.as_raw().cross(*frame.y_axis.as_raw()),
            *frame.z_axis.as_raw()
        );
        let set = flags[1..].contains(&1);
        assert_eq!(orientation_notes(&stated), 1 + usize::from(set));
        assert_eq!(
            *frame.y_axis.as_raw(),
            frame.z_axis.as_raw().cross(*frame.x_axis.as_raw())
        );
    }
}

#[test]
fn a_decal_whose_image_size_is_not_read_states_its_frame_and_is_marked() {
    for data in [&b"image"[..], &PNG[..18], &JPEG[..12]] {
        let stated = decal([1, 0, 0], 1.0, data);
        assert!(stated.marked && stated.lost("the size of the image"));
        let placement = placement(&stated);
        assert!(placement.width.is_none() && placement.height.is_none());
        assert!(placement.frame.resolved.is_some());
    }
}

#[test]
fn a_decal_with_a_flag_of_another_value_states_no_mirror() {
    let stated = decal([1, 2, 0], 1.0, PNG);
    assert!(stated.marked && stated.lost("a reversed axis of the image"));
    assert_eq!(placement(&stated).mirrored, None);
}

#[test]
fn a_decal_notes_a_frame_that_its_layout_does_not_settle() {
    let settled = decal([1, 0, 0], 1.0, PNG);
    let tilted = framed_decal([1, 0, 0], [0.0, 0.6, 0.8], 5, PNG);
    for code in [
        F3dLossCode::DecalPlacementLayoutAssumed,
        F3dLossCode::DecalPlacementNormalAssumed,
    ] {
        assert!(!settled.noted(code) && tilted.noted(code));
    }
    assert!(settled.inexact().is_empty());
    let [(placement, Exactness::Inferred)] = &tilted.inexact()[..] else {
        panic!("one inferred field")
    };
    assert!(placement["frame"]["resolved"].is_object());
}

#[test]
fn a_decal_whose_triangles_prove_its_normal_notes_only_a_set_flag() {
    for (flags, notes) in [([1, 0, 0], 0), ([1, 1, 0], 1), ([1, 0, 1], 1)] {
        let stated = edited_decal(flags, [0.0, 0.0, 1.0], 4, PNG, |wire| {
            wire["placement"]["outward_normal"] = cadmpeg_core::json!(true);
        });
        assert!(stated.complete());
        assert_eq!(orientation_notes(&stated), notes, "{flags:?}");
    }
}

fn orientation_notes(stated: &Stated) -> usize {
    let code = F3dLossCode::DecalPlacementOrientationAssumed.kind();
    stated
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .count()
}

#[test]
fn a_decal_frame_follows_its_stored_axes_for_every_scope_code() {
    for scope_code in [0x00, 0x01, 0x60, 0xe2] {
        for mirror in [0, 1] {
            let stated = edited_decal([1, mirror, 0], [0.0, 0.0, -1.0], 4, PNG, |wire| {
                wire["scope_code"] = cadmpeg_core::json!(scope_code);
                wire["placement"]["u_axis"] = cadmpeg_core::json!([0.5, 0.0, 0.0]);
                wire["placement"]["v_axis"] = cadmpeg_core::json!([0.0, -0.5, 0.0]);
                wire["placement"]["origin"] = cadmpeg_core::json!([1.0, 2.0, 0.0]);
            });
            assert!(stated.complete());
            let placed = placement(&stated);
            let frame = placed.frame.resolved.as_ref().unwrap();
            assert_eq!(frame.origin.get(), Point3::new(10.0, 20.0, 0.0));
            assert_eq!(*frame.x_axis.as_raw(), Vector3::new(1.0, 0.0, 0.0));
            assert_eq!(*frame.y_axis.as_raw(), Vector3::new(0.0, -1.0, 0.0));
            assert_eq!(*frame.z_axis.as_raw(), Vector3::new(0.0, 0.0, -1.0));
            assert_eq!(placed.mirrored, Some(mirror == 1));
            assert_eq!(orientation_notes(&stated), 1 + usize::from(mirror));
            for (size, expected) in [
                (&placed.width, std::f64::consts::SQRT_2 * 5.0),
                (&placed.height, std::f64::consts::SQRT_2 * 2.5),
            ] {
                let Some(Dimension::Literal(size)) = size else {
                    panic!("expected a literal size")
                };
                assert!(near(size.get(), expected));
            }
        }
    }
}

/// f3d.md "**Names of timeline items.**"
#[test]
fn a_canvas_and_a_decal_take_the_names_of_their_image_records() {
    let mut wire = crate::test_support::canvas::canvas_wire_fixture();
    wire["id"] = cadmpeg_core::json!(format!("{STREAM}:canvas#0"));
    let canvas = json::from_value::<DesignCanvasImage>(wire).unwrap();
    let decal = decal_image([1, 0, 0], [0.0, 0.0, 1.0], 4, |_| {});
    let mut unplaced = decal.clone();
    unplaced.placement = None;
    let scopes = [
        scope_at(DesignFeatureKind::Canvas, 103),
        scope(DesignFeatureKind::Decal),
    ];
    let named = |canvases: &[DesignCanvasImage], decals: &[DesignDecalImage]| {
        let timelines = crate::design::test_support::synthetic_feature_timelines(&scopes);
        let ordinals = crate::design::features::ordinals(&scopes, &timelines);
        let mut losses = Vec::new();
        let mut features = crate::design::features::read(&scopes, &ordinals, &[], &mut losses);
        super::names(&mut features, canvases, decals, &mut losses);
        let names = features
            .into_iter()
            .map(|feature| feature.name)
            .collect::<Vec<_>>();
        let composed = losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureConstructionNameComposed.kind())
            .count();
        (names, composed)
    };
    let expected = |names: [&str; 2], composed| (names.map(str::to_owned).to_vec(), composed);
    assert_eq!(
        named(std::slice::from_ref(&canvas), &[decal]),
        expected([canvas.label(), "mark"], 0)
    );
    assert_eq!(named(&[], &[unplaced]), expected(["Canvas1", "Decal1"], 2));
}
