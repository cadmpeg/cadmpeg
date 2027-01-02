// SPDX-License-Identifier: Apache-2.0
//! `FreeCAD` `FCStd` exact-shape carrier binding and binary transfer tests.

mod allocation_tests;

use std::io::Cursor;

use cadmpeg_brep::ShapePayload;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::{Codec, DecodeOptions};

use super::parse_payloads;
use crate::native::{EntryRecord, PropertyRecord};
use crate::test_support::test_archive::{archive_entries, decode_entries};
use crate::test_support::with_default_context;
use crate::FcstdCodec;

fn test_parse_payloads(
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Vec<super::ShapePayloadRecord>, CodecError> {
    with_default_context(|ctx| parse_payloads(ctx, properties, entries))
}

#[test]
fn binds_only_the_direct_shape_entry_as_typed_payload() {
    let property = PropertyRecord {
        id: crate::native::native_id("property", "Shape:SuppressedShape"),
        owner: crate::native::native_id("object", "Shape"),
        name: "SuppressedShape".into(),
        type_name: "Part::PropertyPartShape".into(),
        family: crate::property_type::PropertyFamily::Geometry,
        status: None,
        body: crate::native::PropertyBody::Persisted {
            values: Vec::new(),
            links: Vec::new(),
            side_entries: vec!["empty.brp".into(), "empty-2.brp".into()],
            dynamic: None,
        },
        order: 0,
        xml: crate::native::RetainedXml::from_text(
            r#"<Property><Part file="empty.brp"/><Extra file="empty-2.brp"/></Property>"#.into(),
            0,
        )
        .unwrap(),
    };
    let entry = crate::test_support::entry_record(
        crate::native::native_id("entry", "empty.brp"),
        "empty.brp".into(),
        cadmpeg_core::container::ContainerRole::Brep,
        vec![property.id.clone()],
        Vec::new(),
    );
    let second_entry = crate::test_support::entry_record(
        crate::native::native_id("entry", "empty-2.brp"),
        "empty-2.brp".into(),
        cadmpeg_core::container::ContainerRole::Brep,
        vec![property.id.clone()],
        Vec::new(),
    );
    let payloads =
        test_parse_payloads(&[property], &[entry, second_entry]).expect("empty shape payload");
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0].entry, "fcstd:native:entry#empty.brp");
    assert!(matches!(payloads[0].payload, ShapePayload::Empty));
}

#[test]
pub(crate) fn transfers_binary_exact_curve_and_surface_carriers() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.bin"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let mut brep = b"\nOpen CASCADE Topology V3 (c)\nLocations 0\nCurve2ds 0\nCurves 1\n".to_vec();
    brep.push(1);
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    brep.extend_from_slice(b"Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n");
    brep.push(1);
    for value in [
        0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
    ] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    brep.extend_from_slice(b"Triangulations 1\n");
    brep.extend_from_slice(&3_i32.to_le_bytes());
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.push(0);
    for value in [0.01_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    for node in [1_i32, 2, 3] {
        brep.extend_from_slice(&node.to_le_bytes());
    }
    brep.extend_from_slice(b"TShapes 7\n");
    let flags = |brep: &mut Vec<u8>| brep.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0]);
    let child = |brep: &mut Vec<u8>, orientation: u8, reverse_index: i32| {
        brep.push(orientation);
        brep.extend_from_slice(&reverse_index.to_le_bytes());
        brep.extend_from_slice(&0_i32.to_le_bytes());
    };
    brep.push(7);
    brep.extend_from_slice(&0.001_f64.to_le_bytes());
    for value in [0.0_f64, 0.0, 0.0] {
        brep.extend_from_slice(&value.to_le_bytes());
    }
    brep.push(0);
    flags(&mut brep);
    brep.push(b'*');
    brep.push(6);
    brep.extend_from_slice(&0.001_f64.to_le_bytes());
    brep.extend_from_slice(&[1, 1, 1, 0]);
    flags(&mut brep);
    child(&mut brep, 0, 7);
    child(&mut brep, 1, 7);
    brep.push(b'*');
    brep.push(5);
    flags(&mut brep);
    child(&mut brep, 0, 6);
    brep.push(b'*');
    brep.push(4);
    brep.push(0);
    brep.extend_from_slice(&0.001_f64.to_le_bytes());
    brep.extend_from_slice(&1_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    brep.push(2);
    brep.extend_from_slice(&1_i32.to_le_bytes());
    flags(&mut brep);
    child(&mut brep, 0, 5);
    brep.push(b'*');
    brep.push(3);
    flags(&mut brep);
    let face_use_orientation = brep.len();
    child(&mut brep, 0, 4);
    brep.push(b'*');
    for (kind, reverse_index) in [(2_u8, 3_i32), (0, 2)] {
        brep.push(kind);
        flags(&mut brep);
        child(&mut brep, 0, reverse_index);
        brep.push(b'*');
    }
    brep.extend_from_slice(&7_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    brep.extend_from_slice(&0_i32.to_le_bytes());
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.bin", &brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("binary curve carrier");
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(matches!(
        result.ir().geometry.curves[0].geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ));
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(result.ir().model.tessellations[0].triangles(), [[0, 1, 2]]);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        result.ir().model.tessellations[0].of.body(),
        Some(&result.ir().geometry.bodies[0].id)
    );
    assert_eq!(
        result.ir().model.tessellations[0].of.faces(),
        [result.ir().geometry.faces[0].id.clone()]
    );
    assert_eq!(result.ir().geometry.coedges.len(), 1);
    assert!(result.report().geometry_transferred());
    assert_eq!(
        result.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Forward
    );

    brep[face_use_orientation] = 1;
    let reversed = decode_entries(&[("Document.xml", document.as_bytes()), ("Shape.bin", &brep)])
        .expect("reversed binary face use");
    assert_eq!(
        reversed.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
}
