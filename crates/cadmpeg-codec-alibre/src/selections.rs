// SPDX-License-Identifier: Apache-2.0
//! The faces and edges that the topology signatures of the history select.
//!
//! A signature is a short text `#<n>` whose record in `AUTOGRAPH_DATA` is a
//! face record or the edge between two face records. A face record is the
//! value of the `Autograph-Alibre-attrib` attribute of a face of `SAB_DATA`,
//! and the state of the record is the `StateID-Alibre-attrib` of that face. A
//! record resolves to a face only where one face of the body carries it and
//! both states agree. The edge a fillet rounds is not an edge of the finished
//! body, because the fillet replaces it with its own face, so it is named by
//! the two faces beside it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::names::{
    GenerationRole, NameEntry, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::FaceId;

use cadmpeg_core::text::NonBlankString;

use crate::autograph::{Autograph, FaceCode, Target};
use crate::history::{Frame, History};

const AUTOGRAPH_ATTRIBUTE: &str = "Autograph-Alibre-attrib";
const STATE_ATTRIBUTE: &str = "StateID-Alibre-attrib";
/// The most a sketch origin may lie from the plane of its face, in millimetres.
const PLANE_TOLERANCE: f64 = 1.0e-6;
/// The most the dot product of the sketch normal and the face normal may lie
/// below 1 in magnitude.
const NORMAL_TOLERANCE: f64 = 1.0e-9;

/// One face of the body that a face record names.
struct Named {
    face: FaceId,
    name: TopoName,
    /// The origin and normal of the face, where the face is planar.
    plane: Option<([f64; 3], [f64; 3])>,
}

/// The face records that name one face of the body each.
pub(crate) struct Selections {
    autograph: Autograph,
    named: BTreeMap<u32, Named>,
}

/// The text `[#<n>]` of an `Autograph-Alibre-attrib` value.
fn record_of(text: &str) -> Option<u32> {
    text.strip_prefix("[#")?.strip_suffix(']')?.parse().ok()
}

fn native(text: &str) -> Option<NativeName> {
    Some(NativeName {
        codec: cadmpeg_ir::codec_id!("alibre"),
        value: NativeNameValue::Text(NonBlankString::new(text)?),
    })
}

fn role(code: FaceCode) -> GenerationRole {
    GenerationRole::Other(match code {
        FaceCode::Lateral => cadmpeg_ir::codec_name!("alibre:LF"),
        FaceCode::Front => cadmpeg_ir::codec_name!("alibre:FF"),
        FaceCode::Back => cadmpeg_ir::codec_name!("alibre:BF"),
    })
}

/// The value of the last position of the attribute `name` of each face.
fn face_attributes<'a>(
    ir: &'a CadIr,
    name: &'a str,
) -> impl Iterator<Item = (&'a FaceId, &'a AttributeValue)> {
    ir.model
        .attributes
        .iter()
        .filter(move |attribute| attribute.name == name)
        .filter(|attribute| attribute.target.path.is_none() && attribute.target.state.is_none())
        .filter_map(
            |attribute| match (&attribute.target.entity, attribute.values.last()) {
                (AttributeTarget::Face(face), Some(Some(value))) => Some((face, value)),
                _ => None,
            },
        )
}

impl Selections {
    /// The selections of `autograph` against the faces of `ir`, where the
    /// state of a face record is a state of `history` whose feature is
    /// `features` at that position.
    pub(crate) fn new(
        ir: &CadIr,
        autograph: Autograph,
        history: &History,
        features: &[FeatureId],
    ) -> Self {
        let mut claims: BTreeMap<u32, Vec<&FaceId>> = BTreeMap::new();
        for (face, value) in face_attributes(ir, AUTOGRAPH_ATTRIBUTE) {
            if let Some(record) = match value {
                AttributeValue::String(text) => record_of(text),
                _ => None,
            } {
                claims.entry(record).or_default().push(face);
            }
        }
        let states: BTreeMap<&FaceId, i64> = face_attributes(ir, STATE_ATTRIBUTE)
            .filter_map(|(face, value)| match value {
                AttributeValue::Integer(state) => Some((face, *state)),
                _ => None,
            })
            .collect();
        let planes = Self::planes(ir);
        let mut named = BTreeMap::new();
        for (record, faces) in claims {
            let ([face], Some(entry)) = (faces.as_slice(), autograph.face(record)) else {
                continue;
            };
            if states.get(face) != Some(&i64::from(entry.state)) {
                continue;
            }
            let index = match entry.numbers.as_slice() {
                [] => None,
                [number] => Some(*number),
                _ => continue,
            };
            let Some(feature) = history
                .indexed
                .get(&entry.state)
                .and_then(|at| features.get(*at))
            else {
                continue;
            };
            named.insert(
                record,
                Named {
                    face: (*face).clone(),
                    name: TopoName::Generated {
                        kind: NameKind::Face,
                        feature: feature.clone(),
                        role: Some(role(entry.code)),
                        generator: None,
                        index,
                    },
                    plane: planes.get(*face).copied(),
                },
            );
        }
        // Two records that state one name name no face.
        let mut seen = BTreeSet::new();
        let mut repeated = BTreeSet::new();
        for entry in named.values() {
            if !seen.insert(&entry.name) {
                repeated.insert(entry.name.clone());
            }
        }
        named.retain(|_, entry| !repeated.contains(&entry.name));
        Self { autograph, named }
    }

    /// The origin and normal of each planar face of the body.
    fn planes(ir: &CadIr) -> BTreeMap<&FaceId, ([f64; 3], [f64; 3])> {
        let surfaces: BTreeMap<_, _> = ir
            .geometry
            .surfaces
            .iter()
            .map(|surface| (&surface.id, &surface.geometry))
            .collect();
        ir.geometry
            .faces
            .iter()
            .filter_map(|face| {
                let geometry = surfaces.get(&face.surface)?.solved()?;
                let SolvedSurfaceGeometry::Plane(plane) = geometry else {
                    return None;
                };
                let origin = plane.origin().get();
                let normal = plane.frame().axis().as_raw();
                Some((
                    &face.id,
                    (
                        [origin.x, origin.y, origin.z],
                        [normal.x, normal.y, normal.z],
                    ),
                ))
            })
            .collect()
    }

    /// The name table entries of the faces that have a name.
    pub(crate) fn entries(&self) -> BTreeMap<EntityRef, NameEntry> {
        self.named
            .iter()
            .map(|(record, entry)| {
                (
                    EntityRef::Face(entry.face.clone()),
                    NameEntry {
                        name: Some(entry.name.clone()),
                        native: native(&format!("#{record}")),
                    },
                )
            })
            .collect()
    }

    /// The face that `signature` selects, as a pick of the face by its name,
    /// which the name table of the design gives to the face of the body (a
    /// pick states `resolved` only where the document stores the state it
    /// anchors in). `frame` is the frame of a
    /// sketch that lies on the face: the face must be planar and hold the
    /// frame's origin, with the frame's normal along its own.
    pub(crate) fn face(&self, signature: &str, frame: Option<&Frame>) -> Option<Picked> {
        let Target::Face(record) = self.autograph.target(signature)? else {
            return None;
        };
        let entry = self.named.get(&record)?;
        if let Some(frame) = frame {
            let (origin, normal) = entry.plane?;
            let distance: f64 = (0..3)
                .map(|axis| (frame.origin[axis] - origin[axis]) * normal[axis])
                .sum();
            let along: f64 = (0..3).map(|axis| frame.z[axis] * normal[axis]).sum();
            if distance.abs() > PLANE_TOLERANCE || 1.0 - along.abs() > NORMAL_TOLERANCE {
                return None;
            }
        }
        Some(Picked {
            target: PickTarget::Entity(entry.name.clone()),
            context: None,
            native: native(&format!("#{record}")),
            domain: None,
            witness: None,
            resolved: None,
        })
    }

    /// The edge that `signature` selects, as a pick of the edge by the names
    /// of the two faces beside it.
    pub(crate) fn edge(&self, signature: &str) -> Option<Picked> {
        let Target::Edge(first, second) = self.autograph.target(signature)? else {
            return None;
        };
        let (first, second) = (self.named.get(&first)?, self.named.get(&second)?);
        if first.face == second.face {
            return None;
        }
        Some(Picked {
            target: PickTarget::Entity(TopoName::Bounded {
                faces: BTreeSet::from([first.name.clone(), second.name.clone()]),
                ends: BTreeSet::new(),
                index: None,
            }),
            context: None,
            native: native(signature),
            domain: None,
            witness: None,
            resolved: None,
        })
    }
}
