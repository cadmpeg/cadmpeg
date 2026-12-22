// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of sketches on construction planes and on a face.

use std::io::Cursor;

use cadmpeg_ir::design::ops::sketch::{SketchOrigin, SketchPlane};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::F3dCodec;

const TOLERANCE_MM: f64 = 1e-3;

#[test]
fn a_fusion_sketch_starts_at_the_origin_that_fusion_reads_back() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!("../../../../corpus/f3d/sketch_origins.f3d")),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let design = &result.ir().design;
    for (name, expected) in [
        ("S1", [0.0, 0.0, 15.0]),
        ("S2", [0.0, 0.0, 18.0]),
        ("S2b", [0.0, 0.0, 18.0]),
        ("S3", [0.0, 14.330_127, 24.820_508]),
        ("S4", [40.0, 0.0, 0.0]),
        ("S5", [0.0, 5.0, 0.0]),
        ("S6", [0.0, 0.0, 10.0]),
    ] {
        let sketch = design
            .sketches
            .iter()
            .find(|sketch| {
                design.features.iter().any(|feature| {
                    feature.id == sketch.owner && feature.name.as_deref() == Some(name)
                })
            })
            .unwrap_or_else(|| panic!("sketch {name}"));
        let SketchPlane::Placed(plane) = &sketch.plane else {
            panic!("{name} is placed")
        };
        let origin = plane
            .resolved
            .as_ref()
            .expect("resolved frame")
            .origin
            .get();
        for (actual, expected) in [origin.x, origin.y, origin.z].into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() < TOLERANCE_MM,
                "{name}: {origin:?}"
            );
        }
        assert_eq!(sketch.origin, Some(SketchOrigin::Stored), "{name}");
    }
}
