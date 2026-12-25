// SPDX-License-Identifier: Apache-2.0
//! The origin of a planar sketch that its placement frame does not settle.

use cadmpeg_ir::design::ops::sketch::SketchOrigin;

use super::{line, placement, read_curves};
use crate::loss::F3dLossCode;
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};

/// A sketch on the plane `z = 2`, with its stored translation at `u` along the
/// plane.
fn translated(scope: &str, record_index: u32, u: f64) -> DesignSketchPlacement {
    let matrix = [
        [1.0, 0.0, 0.0, u],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 2.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    DesignSketchPlacement {
        id: format!("{scope}:placement#{record_index}"),
        entity_id: format!("Sketch_{record_index}").try_into().unwrap(),
        record_index,
        frame: DesignSketchFrame::new(
            0,
            DesignSketchFrameForm::ScopeExplicit(matrix.try_into().unwrap()),
        )
        .unwrap(),
        ..placement(scope)
    }
}

#[test]
fn a_translation_beside_the_origin_foot_is_charged_and_its_sketch_is_read() {
    let scope = crate::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let placements = [translated(&scope, 42, 5.0), translated(&scope, 43, 0.0)];
    let curves = [line(&scope, 10, 42, false), line(&scope, 11, 43, false)];
    let (sketches, losses) = read_curves(&placements, &curves);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::SketchOriginAssumed.kind());
    assert!(loss
        .message
        .starts_with(&format!("1 planar sketch(es) in {scope} store")));
    let origins = sketches
        .planar
        .iter()
        .map(|sketch| (sketch.native_ref.as_deref(), sketch.origin))
        .collect::<Vec<_>>();
    assert_eq!(origins.len(), 2);
    assert!(origins.contains(&(Some(placements[0].id.as_str()), None)));
    assert!(origins.contains(&(Some(placements[1].id.as_str()), Some(SketchOrigin::Stored))));
    for curve in &curves {
        assert!(sketches
            .entities
            .iter()
            .any(|entity| entity.native_ref.as_deref() == Some(curve.id.as_str())));
    }
}
