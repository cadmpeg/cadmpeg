// SPDX-License-Identifier: Apache-2.0
//! The faces of a part that the constraints of an assembly name.
//!
//! A constraint names a face by the face record of the `AUTOGRAPH_DATA` stream
//! of the part, written inline as `[{512,0,<s>,0,<k>,<code>[,<d>...]}]`
//! (`alibre.md` §5.2.1). The part names the faces that its records resolve to
//! (§4.7); this module gives each such face the connector it offers: a planar
//! face the plane through it with its outward normal, and a cylindrical face
//! its axis.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::topology::Sense;

use crate::assembly::{Datum, DatumKind, Datums};
use crate::autograph::{Autograph, FaceRecord};

/// The datum of each named face of `ir`, by the inline signature of its face
/// record, in the frame of the part. A face whose record is not one of
/// `autograph`, or whose surface is neither a plane nor a cylinder, has none. A
/// face record that a later feature split names no single face: it has no
/// datum, and its signature is in the second result.
pub(crate) fn datums(ir: &CadIr, autograph: &Autograph) -> (Datums, BTreeSet<String>) {
    let split = crate::selections::split_records(ir);
    let surfaces: BTreeMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let faces: BTreeMap<_, _> = ir
        .geometry
        .faces
        .iter()
        .map(|face| (&face.id, face))
        .collect();
    let mut out = Datums::new();
    let mut repeated = BTreeSet::new();
    for (entity, entry) in ir.design.names.entries() {
        let (EntityRef::Face(id), Some(native)) = (entity, &entry.native) else {
            continue;
        };
        let NativeNameValue::Text(text) = &native.value else {
            continue;
        };
        let Some((number, record)) = text
            .as_str()
            .strip_prefix('#')
            .and_then(|number| number.parse().ok())
            .and_then(|number| autograph.face(number).map(|record| (number, record)))
        else {
            continue;
        };
        if split.contains(&number) {
            continue;
        }
        let Some(face) = faces.get(id) else {
            continue;
        };
        let Some(geometry) = surfaces
            .get(&face.surface)
            .and_then(|surface| surface.solved())
        else {
            continue;
        };
        let datum = match geometry {
            SolvedSurfaceGeometry::Plane(plane) => {
                let origin = plane.origin().get();
                let normal = plane.frame().axis().as_raw();
                let sign = match face.sense {
                    Sense::Forward => 1.0,
                    Sense::Reversed => -1.0,
                };
                Datum {
                    kind: DatumKind::Plane,
                    origin: [origin.x, origin.y, origin.z],
                    direction: [sign * normal.x, sign * normal.y, sign * normal.z],
                    reference: None,
                    name: entry.name.clone(),
                }
            }
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                let origin = cylinder.origin().get();
                let axis = cylinder.frame().axis().as_raw();
                Datum {
                    kind: DatumKind::Axis,
                    origin: [origin.x, origin.y, origin.z],
                    direction: [axis.x, axis.y, axis.z],
                    reference: None,
                    name: entry.name.clone(),
                }
            }
            _ => continue,
        };
        // Two faces that one signature names are named by neither.
        let signature = record.signature();
        if out.insert(signature.clone(), datum).is_some() {
            repeated.insert(signature);
        }
    }
    for signature in repeated {
        out.remove(&signature);
    }
    let split = split
        .iter()
        .filter_map(|number| autograph.face(*number))
        .map(FaceRecord::signature)
        .collect();
    (out, split)
}
