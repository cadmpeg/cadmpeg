// SPDX-License-Identifier: Apache-2.0
//! Point clouds that plain JSON states, through the whole decode.

use std::io::Cursor;

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use serde_json::Value;

use super::unread_content::marks;
use crate::loss::SolidcraftLossCode;
use crate::test_support::box_document;
use crate::SolidcraftCodec;

/// The base64 form of the point (1, 2, 3).
const POINT: &str = "AACAPwAAAEAAAEBA";

fn cloud(fields: &[(&str, Value)]) -> DecodeResult {
    let mut record = json!({"id": 1, "name": "Scan", "origin": [10.0, 0.0, 0.0], "points": POINT});
    for (field, value) in fields {
        record[*field] = value.clone();
    }
    let mut document = box_document("solidcraft/57");
    document["point_clouds"] = json!([record]);
    decode(&document)
}

fn decode(document: &Value) -> DecodeResult {
    SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap()
}

/// Whether the decode reports and marks the section as not read in full.
#[track_caller]
fn is_reported(result: &DecodeResult) -> bool {
    let code = SolidcraftLossCode::DocumentSectionUndecoded.kind();
    let reported = result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code && loss.message.contains("\"Scan\""));
    let marked = marks(result, "point_clouds").contains(&ArenaClass::Model);
    assert_eq!(reported, marked);
    reported
}

#[test]
fn inline_colors_that_are_not_one_per_point_are_left_out_and_reported() {
    let result = cloud(&[("colors", json!("/wAA"))]);
    let [read] = result.ir().model.point_clouds.as_slice() else {
        panic!("one cloud");
    };
    assert_eq!(read.colors.len(), 1);
    assert!(!is_reported(&result));
    for colors in ["/wA=", "/wAA/w==", "/wAAAP8A", "A*AA"] {
        let result = cloud(&[("colors", json!(colors))]);
        let [read] = result.ir().model.point_clouds.as_slice() else {
            panic!("{colors}: the points are kept");
        };
        assert_eq!(
            (read.positions.len(), read.colors.len()),
            (1, 0),
            "{colors}"
        );
        assert!(is_reported(&result), "{colors}");
    }
}

#[test]
fn a_cloud_is_placed_only_by_an_affine_matrix() {
    let row = |x: f64, y: f64, z: f64, w: f64| json!([x, y, z, w]);
    let (x, y, z) = (
        row(1.0, 0.0, 0.0, 0.0),
        row(0.0, 1.0, 0.0, 5.0),
        row(0.0, 0.0, 1.0, 0.0),
    );
    let bottom = row(0.0, 0.0, 0.0, 1.0);
    let placed = cloud(&[("transform", json!([x, y, z, bottom]))]);
    let at = placed.ir().model.point_clouds[0].positions[0].get();
    assert_eq!((at.x, at.y, at.z), (11.0, 7.0, 3.0));
    assert!(!is_reported(&placed));
    for transform in [
        json!([x, y]),
        json!([x, y, z]),
        json!([x, y, z, [0.0, 0.0, 0.5, 1.0]]),
        json!([x, y, z, "bottom"]),
        json!("identity"),
    ] {
        let result = cloud(&[("transform", transform.clone())]);
        assert!(result.ir().model.point_clouds.is_empty(), "{transform}");
        assert!(is_reported(&result), "{transform}");
    }
}

#[test]
fn a_file_with_only_a_point_cloud_states_transferred_geometry() {
    let mut document = box_document("solidcraft/57");
    document["features"] = json!([]);
    document["point_clouds"] =
        json!([{"id": 1, "name": "Scan", "origin": [0.0, 0.0, 0.0], "points": POINT}]);
    let result = decode(&document);
    assert!(result.ir().geometry.faces.is_empty());
    assert_eq!(result.ir().model.point_clouds.len(), 1);
    assert!(result.report().geometry_transferred());
}
