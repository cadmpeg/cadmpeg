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
//! the two faces beside it. A face that a later feature split is carried by
//! several faces of the body, each with the piece records of the split: the
//! record selects a piece only when the cached body distinguishes it. Each piece is named as a piece of the
//! face it came from.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{
    GenerationRole, NameEntry, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::FaceId;

use cadmpeg_core::text::NonBlankString;

use crate::autograph::{Autograph, FaceCode, FaceRecord, Target, EXTRUSION_KIND};
use crate::history::{Frame, History, Operation};

const AUTOGRAPH_ATTRIBUTE: &str = "Autograph-Alibre-attrib";
const STATE_ATTRIBUTE: &str = "StateID-Alibre-attrib";
/// The most a sketch origin may lie from the plane of its face, in millimetres.
const PLANE_TOLERANCE: f64 = 1.0e-6;
/// The most the dot product of the sketch normal and the face normal may lie
/// below 1 in magnitude.
const NORMAL_TOLERANCE: f64 = 1.0e-9;

/// One face of the body that its records name.
struct Named {
    face: FaceId,
    name: TopoName,
    /// The text of the records, as `#<n>` for each.
    native: String,
    /// The origin and normal of the face, where the face is planar.
    plane: Option<([f64; 3], [f64; 3])>,
}

/// The face records that name one face of the body each.
pub(crate) struct Selections {
    autograph: Autograph,
    /// The faces by the records they carry: the face record, then the piece
    /// records of the splits that made the face.
    named: BTreeMap<Vec<u32>, Named>,
    /// For each face record that a later feature split: the number of faces
    /// that carry it as the face they were split from.
    split: BTreeMap<u32, usize>,
    adjacent: BTreeSet<(FaceId, FaceId)>,
}

/// The records of an `Autograph-Alibre-attrib` value `[#<n>(#<p>)*]`: the face
/// record, then a piece record for each split that made the face.
fn records_of(text: &str) -> Option<Vec<u32>> {
    text.strip_prefix("[#")?
        .strip_suffix(']')?
        .split('#')
        .map(|record| record.parse().ok())
        .collect()
}

/// The face records that a later feature split: the first record of every
/// face whose `Autograph-Alibre-attrib` states piece records.
pub(crate) fn split_records(ir: &CadIr) -> BTreeSet<u32> {
    face_attributes(ir, AUTOGRAPH_ATTRIBUTE)
        .filter_map(|(_, value)| match value {
            AttributeValue::String(text) => records_of(text),
            _ => None,
        })
        .filter_map(|records| match records.as_slice() {
            [first, _, ..] => Some(*first),
            _ => None,
        })
        .collect()
}

fn native(text: &str) -> Option<NativeName> {
    Some(NativeName {
        codec: cadmpeg_ir::codec_id!("alibre"),
        value: NativeNameValue::Text(NonBlankString::new(text)?),
    })
}

/// The role of a face of `record`, made by `operation`. For an extrusion, the
/// front face is the cap on the plane of the sketch, whichever way the
/// extrusion runs, the back face is the cap at the far end of the span, and a
/// lateral face is swept from a sketch entity. The records of the other
/// operations keep their code.
fn role(record: &FaceRecord, operation: &Operation) -> GenerationRole {
    match (operation, record.kind, record.code) {
        (Operation::Extrude { .. }, EXTRUSION_KIND, FaceCode::Front) => GenerationRole::Start,
        (Operation::Extrude { .. }, EXTRUSION_KIND, FaceCode::Back) => GenerationRole::End,
        (Operation::Extrude { .. }, EXTRUSION_KIND, FaceCode::Lateral) => GenerationRole::Side,
        (_, _, code) => GenerationRole::Other(match code {
            FaceCode::Lateral => cadmpeg_ir::codec_name!("alibre:LF"),
            FaceCode::Front => cadmpeg_ir::codec_name!("alibre:FF"),
            FaceCode::Back => cadmpeg_ir::codec_name!("alibre:BF"),
        }),
    }
}

/// The discriminator of a face record, where it states exactly one.
fn discriminator(record: &FaceRecord) -> Option<u32> {
    match record.numbers.as_slice() {
        [number] => Some(*number),
        _ => None,
    }
}

/// The name that the face record `record` gives to its face, where the state
/// of the record is a state of `history` whose feature is `features` at that
/// position and the record holds at most one discriminator.
fn generated(
    autograph: &Autograph,
    history: &History,
    features: &[FeatureId],
    record: u32,
) -> Option<TopoName> {
    let entry = autograph.face(record)?;
    if entry.numbers.len() > 1 {
        return None;
    }
    let at = *history.indexed.get(&entry.state)?;
    Some(TopoName::Generated {
        kind: NameKind::Face,
        feature: features.get(at)?.clone(),
        role: Some(role(entry, &history.features.get(at)?.operation)),
        generator: None,
        index: discriminator(entry),
    })
}

/// The name of the face that the records `records` give: the name of the first
/// record, split by the feature of each piece record in turn. A piece record
/// names the piece by the face of the splitting feature that bounds it.
fn name_of(
    autograph: &Autograph,
    history: &History,
    features: &[FeatureId],
    records: &[u32],
) -> Option<TopoName> {
    let (first, pieces) = records.split_first()?;
    let mut name = generated(autograph, history, features, *first)?;
    for record in pieces {
        let piece = autograph.piece(*record)?;
        let wall = autograph.face(piece.wall)?;
        if wall.state != piece.state {
            return None;
        }
        let feature = features.get(*history.indexed.get(&piece.state)?)?;
        name = TopoName::Split {
            feature: Some(feature.clone()),
            from: Box::new(name),
            piece: discriminator(wall),
            side: None,
        };
    }
    Some(name)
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
        let mut claims: BTreeMap<Vec<u32>, Vec<&FaceId>> = BTreeMap::new();
        for (face, value) in face_attributes(ir, AUTOGRAPH_ATTRIBUTE) {
            if let Some(records) = match value {
                AttributeValue::String(text) => records_of(text),
                _ => None,
            } {
                claims.entry(records).or_default().push(face);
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
        let mut split = BTreeMap::new();
        for (records, faces) in claims {
            if let [first, _, ..] = records.as_slice() {
                *split.entry(*first).or_insert(0) += faces.len();
            }
            let ([face], Some(entry)) = (faces.as_slice(), autograph.face(records[0])) else {
                continue;
            };
            if states.get(face) != Some(&i64::from(entry.state)) {
                continue;
            }
            let Some(name) = name_of(&autograph, history, features, &records) else {
                continue;
            };
            named.insert(
                records.clone(),
                Named {
                    face: (*face).clone(),
                    name,
                    native: format!(
                        "#{}",
                        records
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join("#")
                    ),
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
        let loops: BTreeMap<_, _> = ir.geometry.loops.iter().map(|l| (&l.id, &l.face)).collect();
        let mut edges = BTreeMap::<_, BTreeSet<_>>::new();
        for coedge in &ir.geometry.coedges {
            if let Some(face) = loops.get(&coedge.owner_loop) {
                edges
                    .entry(&coedge.edge)
                    .or_default()
                    .insert((*face).clone());
            }
        }
        let mut adjacent = BTreeSet::new();
        for faces in edges.values() {
            for first in faces {
                for second in faces {
                    if first != second {
                        adjacent.insert((first.clone(), second.clone()));
                    }
                }
            }
        }
        Self {
            autograph,
            named,
            split,
            adjacent,
        }
    }

    /// The face that the face record `record` names, where no later feature
    /// split it.
    fn whole(&self, record: u32) -> Option<&Named> {
        if self.split.contains_key(&record) {
            return None;
        }
        self.named.get(&[record][..])
    }

    /// The faces that the face record `record` can name: the face itself, or
    /// every piece of a face that a later feature split. Empty when the body
    /// does not carry every piece.
    fn candidates(&self, record: u32) -> Vec<&Named> {
        let candidates: Vec<_> = self
            .named
            .iter()
            .filter(|(records, _)| records.first() == Some(&record))
            .map(|(_, entry)| entry)
            .collect();
        if let Some(count) = self.split.get(&record) {
            if candidates.len() != *count {
                return Vec::new();
            }
        }
        candidates
    }

    /// The number of faces of the body that the face which `signature` selects
    /// was split into by a later feature, where it was.
    pub(crate) fn split_into(&self, signature: &str) -> Option<usize> {
        let Target::Face(record) = self.autograph.target(signature)? else {
            return None;
        };
        self.split.get(&record).copied()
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
            .values()
            .map(|entry| {
                (
                    EntityRef::Face(entry.face.clone()),
                    NameEntry {
                        name: Some(entry.name.clone()),
                        native: native(&entry.native),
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
        let candidates = self.candidates(record);
        let mut matching = candidates.into_iter().filter(|entry| {
            if let Some(frame) = frame {
                let Some((origin, normal)) = entry.plane else {
                    return false;
                };
                let distance: f64 = (0..3)
                    .map(|axis| (frame.origin[axis] - origin[axis]) * normal[axis])
                    .sum();
                let along: f64 = (0..3).map(|axis| frame.z[axis] * normal[axis]).sum();
                if distance.abs() > PLANE_TOLERANCE || 1.0 - along.abs() > NORMAL_TOLERANCE {
                    return false;
                }
            }
            true
        });
        let entry = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        Some(Picked {
            target: PickTarget::Entity(entry.name.clone()),
            context: None,
            native: native(&format!("#{record}")),
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        })
    }

    pub(crate) fn fillet_start(&self, signature: &str) -> Option<Picked> {
        let Target::Edge(a, b) = self.autograph.target(signature)? else {
            return None;
        };
        let (a, b) = (self.whole(a)?, self.whole(b)?);
        let side_feature = |name: &TopoName| match name {
            TopoName::Generated {
                feature,
                role: Some(GenerationRole::Side),
                ..
            } => Some(feature.clone()),
            _ => None,
        };
        let feature = side_feature(&a.name)?;
        if side_feature(&b.name)? != feature || a.face == b.face {
            return None;
        }
        let mut caps = self.named.iter().filter(|(records, entry)| {
            records.len() == 1
                && !self.split.contains_key(&records[0])
                && matches!(&entry.name, TopoName::Generated {
                    feature: owner, role: Some(GenerationRole::Start), ..
                } if *owner == feature)
        });
        let (_, cap) = caps.next()?;
        if caps.next().is_some() {
            return None;
        }
        Some(Picked {
            target: PickTarget::Entity(TopoName::Meeting {
                faces: BTreeSet::from([a.name.clone(), b.name.clone(), cap.name.clone()]),
                index: None,
            }),
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        })
    }

    /// The edge that `signature` selects, as a pick of the edge by the names
    /// of the two faces beside it.
    pub(crate) fn edge(&self, signature: &str) -> Option<Picked> {
        let Target::Edge(first, second) = self.autograph.target(signature)? else {
            return None;
        };
        let first = self.candidates(first);
        let second = self.candidates(second);
        let (first, second) = if let ([first], [second]) = (first.as_slice(), second.as_slice()) {
            (*first, *second)
        } else {
            let mut pairs = first
                .iter()
                .flat_map(|first| second.iter().map(move |second| (*first, *second)))
                .filter(|(first, second)| {
                    self.adjacent
                        .contains(&(first.face.clone(), second.face.clone()))
                });
            let pair = pairs.next()?;
            if pairs.next().is_some() {
                return None;
            }
            pair
        };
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
            resolution: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::View;

    #[test]
    fn split_edge_requires_one_cached_face_pair() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        let ir = crate::AlibreCodec
            .decode(
                &mut std::io::Cursor::new(
                    include_bytes!("../../../corpus/alibre/T04b.AD_PRT").as_slice(),
                ),
                &DecodeOptions::default(),
            )
            .unwrap();
        let faces: Vec<_> = ir
            .ir()
            .geometry
            .faces
            .iter()
            .take(3)
            .map(|face| face.id.clone())
            .collect();
        let text = "#0[{513,0,0[#1][#2]}]";
        let mut bytes = u32::try_from(text.len()).unwrap().to_le_bytes().to_vec();
        bytes.extend_from_slice(text.as_bytes());
        let mut selections = Selections {
            autograph: Autograph::parse(View::over_retained(&bytes)).unwrap(),
            named: BTreeMap::new(),
            split: BTreeMap::from([(1, 2)]),
            adjacent: BTreeSet::from([(faces[0].clone(), faces[2].clone())]),
        };
        for (index, records) in [vec![1, 3], vec![1, 4], vec![2]].into_iter().enumerate() {
            selections.named.insert(
                records,
                Named {
                    face: faces[index].clone(),
                    name: TopoName::Bounded {
                        faces: BTreeSet::new(),
                        ends: BTreeSet::new(),
                        index: Some(u32::try_from(index).unwrap()),
                    },
                    native: format!("#{index}"),
                    plane: None,
                },
            );
        }
        let pick = selections.edge("#0").expect("one adjacent pair");
        let PickTarget::Entity(TopoName::Bounded { faces: names, .. }) = pick.target else {
            panic!("bounded edge");
        };
        assert_eq!(
            names,
            BTreeSet::from([
                selections.named[&vec![1, 3]].name.clone(),
                selections.named[&vec![2]].name.clone()
            ])
        );
        selections
            .adjacent
            .insert((faces[1].clone(), faces[2].clone()));
        assert!(selections.edge("#0").is_none());
        selections.adjacent.clear();
        assert!(selections.edge("#0").is_none());
    }
}
