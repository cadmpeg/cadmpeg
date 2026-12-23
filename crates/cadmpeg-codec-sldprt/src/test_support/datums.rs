// SPDX-License-Identifier: Apache-2.0
//! Reference-plane records and the planes their objects store.

use cadmpeg_ir::math::{Point3, Vector3};

use crate::records::{Feature, FeatureHistory, FeatureSource};
use crate::resolved_features::datums::{Datums, Plane, PlaneFrame};
use crate::test_support::history::bare_feature;

/// The reference plane `id`, whose source id is `source`, at `ordinal`, with
/// the distance `d1` where it has one.
pub(crate) fn plane_record(id: &str, source: u32, ordinal: u32, d1: Option<&str>) -> Feature {
    let mut record = Feature {
        source_id: FeatureSource::from_value(source),
        ordinal,
        kind: String::new(),
        input_class: Some("moRefPlane_c".into()),
        ..bare_feature(id)
    };
    if let Some(d1) = d1 {
        record
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("D1"), d1.into());
    }
    record
}

pub(crate) fn frame(origin: [f64; 3], normal: [f64; 3], u_axis: [f64; 3]) -> PlaneFrame {
    let vector = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
    let [x, y, z] = origin;
    (Point3::new(x, y, z), vector(normal), vector(u_axis))
}

/// The datums of `histories` whose reference planes store `planes`.
pub(crate) fn placed<const N: usize>(
    histories: &[FeatureHistory],
    planes: [(&str, Plane); N],
) -> Datums {
    let mut datums = Datums {
        planes: planes.map(|(id, plane)| (id.to_owned(), plane)).into(),
        ..Datums::default()
    };
    datums.place(histories, &[]).unwrap();
    datums
}

/// A plane whose object stores the frame `stored`.
pub(crate) fn storing(stored: PlaneFrame) -> Plane {
    Plane {
        frame: Some(stored),
        ..Plane::default()
    }
}

/// A stored component frame holding its twelve fields.
/// A single-frame component record: matrix-present byte `1`, the row-major
/// matrix and translation `fields`, and the trailer kind `4` and sentinel.
pub(crate) fn component_record(fields: [f64; 12]) -> Vec<u8> {
    let mut payload = vec![0; 138];
    payload[..4].copy_from_slice(&89u32.to_le_bytes());
    payload[14] = 1;
    for (index, value) in fields.into_iter().chain([1.0]).enumerate() {
        let offset = 15 + index * 8;
        payload[offset..offset + 8].copy_from_slice(&f64::to_le_bytes(value));
    }
    payload[122..126].copy_from_slice(&4u32.to_le_bytes());
    payload[126..130].copy_from_slice(&[0xff; 4]);
    payload
}
