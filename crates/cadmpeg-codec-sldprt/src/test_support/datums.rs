// SPDX-License-Identifier: Apache-2.0
//! Reference-plane records and the planes their objects store.

use std::collections::BTreeMap;

use cadmpeg_ir::math::{Point3, Vector3};

use crate::records::{Feature, FeatureHistory, FeatureSource};
use crate::resolved_features::datums::{Datums, Plane, PlaneFrame};

/// The reference plane `id`, whose source id is `source`, at `ordinal`, with
/// the distance `d1` where it has one.
pub(crate) fn plane_record(id: &str, source: u32, ordinal: u32, d1: Option<&str>) -> Feature {
    let mut record = Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal,
        name: id.into(),
        kind: String::new(),
        input_class: Some("moRefPlane_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    if let Some(d1) = d1 {
        record
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("D1"), d1.into());
    }
    record
}

pub(crate) fn history(features: Vec<Feature>) -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }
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
