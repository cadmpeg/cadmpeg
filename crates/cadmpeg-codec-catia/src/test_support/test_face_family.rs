// SPDX-License-Identifier: Apache-2.0
//! The families of the faces and bodies of a hand-built model.

use cadmpeg_ir::document::CadIr;

use crate::face_family::{FaceFamilies, FaceFamily};

/// Reads the families from the ids that a test gave to its faces and bodies.
pub(crate) fn face_families(ir: &CadIr) -> FaceFamilies {
    let mut families = FaceFamilies::default();
    for face in &ir.geometry.faces {
        let (kind, row) = face.id.as_str().split_once("face#").expect("a face id");
        let ordinal = || row.parse().expect("a face row");
        if kind == "catia:point_run:" {
            let family = FaceFamily::PointRun { ordinal: ordinal() };
            families.record(face.id.clone(), family);
        } else if let Some(population) = standard_population(kind) {
            let family = FaceFamily::Standard {
                population,
                ordinal: ordinal(),
            };
            families.record(face.id.clone(), family);
        }
    }
    for body in &ir.geometry.bodies {
        let (kind, _) = body.id.as_str().split_once("body#").expect("a body id");
        if let Some(population) = standard_population(kind) {
            families.record_standard_body(body.id.clone(), population.unwrap_or(0));
        }
    }
    families
}

fn standard_population(kind: &str) -> Option<Option<u32>> {
    let scope = kind.strip_prefix("catia:standard:")?;
    let population = scope.strip_prefix("population-");
    Some(population.map(|rest| rest.trim_end_matches('/').parse().expect("a population")))
}
