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
//! record then names no single face, and each piece is named as a piece of the
//! face it came from.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{
    GenerationRole, Generator, NameEntry, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picked};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use cadmpeg_core::text::NonBlankString;

use crate::autograph::{Autograph, FaceCode, FaceRecord, Target, EXTRUSION_KIND, REVOLUTION_KIND};
use crate::frame::Frame;
use crate::history::{History, Operation};
use crate::ids::mint;
use crate::sketch::Curve;
use crate::stored_body::{faces_with_surfaces, plane_value};

const AUTOGRAPH_ATTRIBUTE: &str = "Autograph-Alibre-attrib";
const STATE_ATTRIBUTE: &str = "StateID-Alibre-attrib";
const PLANE_TOLERANCE: f64 = 1.0e-6;
// sin(acos(1 - 1e-9)) = sqrt(1e-9 * (2 - 1e-9)).
const NORMAL_SINE: f64 = 4.472_135_953_881_545_5e-5;

struct Named {
    face: FaceId,
    name: TopoName,
    native: String,
    plane: Option<([f64; 3], [f64; 3])>,
}

struct FilletFace {
    record: u32,
    face: FaceId,
    fillet: FeatureId,
    edge: (u32, u32),
}

pub(crate) struct Blend<'a> {
    pub(crate) face: &'a FaceId,
    pub(crate) sides: [&'a FaceId; 2],
}

struct UnsplitFace {
    name: TopoName,
    maker_at: usize,
    earliest_split_at: usize,
    planes: Option<Vec<([f64; 3], [f64; 3])>>,
}

struct SplitBase {
    pieces: usize,
    before_split: Option<UnsplitFace>,
}

struct SplitAccum {
    pieces: usize,
    valid: bool,
    maker_at: Option<usize>,
    earliest_split_at: Option<usize>,
    planes: Option<Vec<([f64; 3], [f64; 3])>>,
}

pub(crate) struct Selections {
    autograph: Autograph,
    named: BTreeMap<Vec<u32>, Named>,
    fillet_faces: Vec<FilletFace>,
    split: BTreeMap<u32, SplitBase>,
}

fn plane_matches(plane: ([f64; 3], [f64; 3]), frame: &Frame) -> bool {
    let (Some(normal), Some(axis)) = (
        UnitVector3::normalized(Vector3::from(plane.1)),
        UnitVector3::normalized(Vector3::from(frame.z)),
    ) else {
        return false;
    };
    parallel::planes(
        (Point3::from(plane.0), normal),
        (Point3::from(frame.origin), axis),
        NORMAL_SINE,
    )
    .is_some_and(|(_, distance)| distance.abs() <= PLANE_TOLERANCE)
}

fn records_of(text: &str) -> Option<Vec<u32>> {
    text.strip_prefix("[#")?
        .strip_suffix(']')?
        .split('#')
        .map(|record| record.parse().ok())
        .collect()
}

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

fn role(record: &FaceRecord, operation: &Operation) -> GenerationRole {
    match (operation, record.kind, record.code) {
        (Operation::Extrude { .. }, EXTRUSION_KIND, FaceCode::Front) => GenerationRole::Start,
        (Operation::Extrude { .. }, EXTRUSION_KIND, FaceCode::Back) => GenerationRole::End,
        (Operation::Extrude { .. }, EXTRUSION_KIND, FaceCode::Lateral) => GenerationRole::Side,
        (Operation::Revolve { .. }, REVOLUTION_KIND, FaceCode::Front) => GenerationRole::Start,
        (Operation::Revolve { .. }, REVOLUTION_KIND, FaceCode::Back) => GenerationRole::End,
        (Operation::Loft { .. }, 9, FaceCode::Front) => GenerationRole::Start,
        (Operation::Loft { .. }, 9, FaceCode::Back) => GenerationRole::End,
        (_, _, code) => GenerationRole::Other(match code {
            FaceCode::Lateral => cadmpeg_ir::codec_name!("alibre:LF"),
            FaceCode::Front => cadmpeg_ir::codec_name!("alibre:FF"),
            FaceCode::Back => cadmpeg_ir::codec_name!("alibre:BF"),
        }),
    }
}

fn discriminator(record: &FaceRecord) -> Option<u32> {
    match record.numbers.as_slice() {
        [number] => Some(*number),
        _ => None,
    }
}

fn generator(record: &FaceRecord, operation: &Operation, history: &History) -> Option<Generator> {
    let sketch = match (operation, record.kind, record.code) {
        (Operation::Extrude { sketch, .. }, EXTRUSION_KIND, FaceCode::Lateral)
        | (Operation::Revolve { sketch, .. }, REVOLUTION_KIND, FaceCode::Lateral) => *sketch,
        _ => return None,
    };
    let number = discriminator(record)?;
    let Operation::Sketch(sketch) = &history.features.get(sketch)?.operation else {
        return None;
    };
    let curve = sketch.primitives.iter().find(|primitive| {
        primitive.number == Some(number)
            && matches!(primitive.curve, Curve::Line { .. } | Curve::Circle { .. })
    })?;
    mint("sketch-entity", curve.record)
        .ok()
        .map(Generator::SketchEntity)
}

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
    let operation = &history.features.get(at)?.operation;
    let generator = generator(entry, operation, history);
    let index = match generator {
        Some(_) => None,
        None => discriminator(entry),
    };
    Some(TopoName::Generated {
        kind: NameKind::Face,
        feature: features.get(at)?.clone(),
        role: Some(role(entry, operation)),
        generator,
        index,
    })
}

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

fn face_attributes<'a>(
    ir: &'a CadIr,
    name: &'a str,
) -> impl Iterator<Item = (&'a FaceId, &'a AttributeValue)> {
    ir.model
        .attributes
        .iter()
        .filter(move |attribute| attribute.name == name)
        .filter(|attribute| attribute.target.current().is_some())
        .filter_map(
            |attribute| match (&attribute.target.entity, attribute.values.last()) {
                (AttributeTarget::Face(face), Some(Some(value))) => Some((face, value)),
                _ => None,
            },
        )
}

fn meeting(faces: [&Named; 3]) -> Picked {
    let name = TopoName::meeting(faces.map(|face| face.name.clone()));
    Picked::new(PickTarget::Entity(name))
}

impl Selections {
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
        let planes: BTreeMap<_, _> = faces_with_surfaces(ir)
            .filter_map(|(face, geometry)| match geometry?.solved()? {
                SolvedSurfaceGeometry::Plane(plane) => Some((&face.id, plane_value(plane))),
                _ => None,
            })
            .collect();
        let mut named = BTreeMap::new();
        let mut split_acc: BTreeMap<u32, SplitAccum> = BTreeMap::new();
        let mut unsplit_seen: BTreeSet<u32> = BTreeSet::new();
        let mut fillet_faces = Vec::new();
        for (records, faces) in claims {
            if let [first, pieces_tail @ ..] = records.as_slice() {
                if pieces_tail.is_empty() {
                    unsplit_seen.insert(*first);
                } else {
                    let accum = split_acc.entry(*first).or_insert_with(|| SplitAccum {
                        pieces: 0,
                        valid: true,
                        maker_at: None,
                        earliest_split_at: None,
                        planes: Some(Vec::new()),
                    });
                    accum.pieces = [accum.pieces, faces.len()].into_iter().sum();
                    let entry = autograph
                        .face(*first)
                        .filter(|entry| entry.numbers.len() <= 1);
                    let maker_at =
                        entry.and_then(|entry| history.indexed.get(&entry.state).copied());
                    let piece_splits: Option<Vec<usize>> = pieces_tail
                        .iter()
                        .map(|piece_id| {
                            let piece = autograph.piece(*piece_id)?;
                            let wall = autograph.face(piece.wall)?;
                            if wall.state != piece.state {
                                return None;
                            }
                            history.indexed.get(&piece.state).copied()
                        })
                        .collect();
                    match (entry, maker_at, piece_splits) {
                        (Some(entry), Some(maker), Some(splits))
                            if faces
                                .iter()
                                .all(|face| states.get(face) == Some(&i64::from(entry.state))) =>
                        {
                            accum.maker_at = Some(maker);
                            for split_at in splits {
                                accum.earliest_split_at = Some(
                                    accum
                                        .earliest_split_at
                                        .map_or(split_at, |cur| cur.min(split_at)),
                                );
                            }
                            for face in &faces {
                                if let (Some(list), Some(plane)) =
                                    (&mut accum.planes, planes.get(*face).copied())
                                {
                                    list.push(plane);
                                } else {
                                    accum.planes = None;
                                }
                            }
                        }
                        _ => accum.valid = false,
                    }
                }
            }
            if let ([record], [face]) = (records.as_slice(), faces.as_slice()) {
                let made = autograph
                    .fillet(*record)
                    .filter(|entry| states.get(face) == Some(&i64::from(entry.state)));
                let fillet = made.and_then(|entry| {
                    let at = history.indexed.get(&entry.state)?;
                    Some((entry, features.get(*at)?))
                });
                if let Some((entry, fillet)) = fillet {
                    fillet_faces.push(FilletFace {
                        record: *record,
                        face: (*face).clone(),
                        fillet: fillet.clone(),
                        edge: entry.edge,
                    });
                    continue;
                }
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
        let repeated = cadmpeg_core::decode::repeated_keys(named.values().map(|entry| &entry.name))
            .into_iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        named.retain(|_, entry| !repeated.contains(&entry.name));
        let mut split_candidates: BTreeMap<u32, UnsplitFace> = BTreeMap::new();
        let mut split_names: BTreeMap<TopoName, Option<()>> = BTreeMap::new();
        for (&record, accum) in &split_acc {
            if !accum.valid || unsplit_seen.contains(&record) {
                continue;
            }
            let (Some(maker_at), Some(earliest_split_at), Some(name)) = (
                accum.maker_at,
                accum.earliest_split_at,
                generated(&autograph, history, features, record),
            ) else {
                continue;
            };
            if repeated.contains(&name) || named.values().any(|entry| entry.name == name) {
                continue;
            }
            cadmpeg_core::decode::insert_unique(&mut split_names, name.clone(), ());
            split_candidates.insert(
                record,
                UnsplitFace {
                    name,
                    maker_at,
                    earliest_split_at,
                    planes: accum.planes.clone(),
                },
            );
        }
        let split = split_acc
            .into_iter()
            .map(|(record, accum)| {
                let before_split = split_candidates
                    .remove(&record)
                    .filter(|candidate| split_names.get(&candidate.name) == Some(&Some(())));
                (
                    record,
                    SplitBase {
                        pieces: accum.pieces,
                        before_split,
                    },
                )
            })
            .collect();
        Self {
            autograph,
            named,
            fillet_faces,
            split,
        }
    }

    fn whole(&self, record: u32) -> Option<&Named> {
        if self.split.contains_key(&record) {
            return None;
        }
        self.named.get(&[record][..])
    }

    fn before_split(&self, record: u32, at: usize) -> Option<&UnsplitFace> {
        let unsplit = self.split.get(&record)?.before_split.as_ref()?;
        (unsplit.maker_at < at && at < unsplit.earliest_split_at).then_some(unsplit)
    }

    pub(crate) fn split_into(&self, signature: &str) -> Option<usize> {
        let Target::Face(record) = self.autograph.target(signature)? else {
            return None;
        };
        self.split.get(&record).map(|base| base.pieces)
    }

    pub(crate) fn entries(&self) -> BTreeMap<EntityRef, NameEntry> {
        self.named
            .values()
            .map(|entry| {
                (
                    EntityRef::Face(entry.face.clone()),
                    NameEntry {
                        name: Some(entry.name.clone()),
                        native: native(&entry.native),
                        ..NameEntry::new()
                    },
                )
            })
            .collect()
    }

    pub(crate) fn face(&self, signature: &str, frame: Option<&Frame>, at: usize) -> Option<Picked> {
        let Target::Face(record) = self.autograph.target(signature)? else {
            return None;
        };
        if let Some(entry) = self.whole(record) {
            if let Some(frame) = frame {
                if !plane_matches(entry.plane?, frame) {
                    return None;
                }
            }
            return Some(Picked {
                native: native(&format!("#{record}")),
                ..Picked::new(PickTarget::Entity(entry.name.clone()))
            });
        }
        let unsplit = self.before_split(record, at)?;
        if let Some(frame) = frame {
            let planes = unsplit.planes.as_ref()?;
            if planes.is_empty() || !planes.iter().all(|plane| plane_matches(*plane, frame)) {
                return None;
            }
        }
        Some(Picked {
            native: native(&format!("#{record}")),
            ..Picked::new(PickTarget::Entity(unsplit.name.clone()))
        })
    }

    pub(crate) fn maker(&self, face: &FaceId) -> Option<&FeatureId> {
        let (records, _) = self.named.iter().find(|(_, entry)| entry.face == *face)?;
        let [record] = records.as_slice() else {
            return None;
        };
        match &self.whole(*record)?.name {
            TopoName::Generated { feature, .. } => Some(feature),
            _ => None,
        }
    }

    pub(crate) fn blend(&self, signature: &str, fillet: &FeatureId) -> Option<Blend<'_>> {
        let Target::Edge(first, second) = self.autograph.target(signature)? else {
            return None;
        };
        let mut made = self.fillet_faces.iter().filter(|made| {
            made.fillet == *fillet && (made.edge == (first, second) || made.edge == (second, first))
        });
        let blend = made.next()?;
        if made.next().is_some() || self.split.contains_key(&blend.record) {
            return None;
        }
        let sides = [&self.whole(first)?.face, &self.whole(second)?.face];
        (sides[0] != sides[1]).then_some(Blend {
            face: &blend.face,
            sides,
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
        Some(meeting([a, b, cap]))
    }

    pub(crate) fn corner(&self, signature: &str, end: &FaceId) -> Option<Picked> {
        let Target::Edge(a, b) = self.autograph.target(signature)? else {
            return None;
        };
        let (records, _) = self.named.iter().find(|(_, entry)| entry.face == *end)?;
        let [record] = records.as_slice() else {
            return None;
        };
        Some(meeting([
            self.whole(a)?,
            self.whole(b)?,
            self.whole(*record)?,
        ]))
    }

    pub(crate) fn edge(&self, signature: &str, at: usize) -> Option<Picked> {
        let Target::Edge(first, second) = self.autograph.target(signature)? else {
            return None;
        };
        if first == second {
            return None;
        }
        let side = |record: u32| -> Option<(Option<&FaceId>, &TopoName)> {
            if let Some(entry) = self.whole(record) {
                Some((Some(&entry.face), &entry.name))
            } else {
                Some((None, &self.before_split(record, at)?.name))
            }
        };
        let ((first_face, first_name), (second_face, second_name)) = (side(first)?, side(second)?);
        if first_name == second_name || (first_face.is_some() && first_face == second_face) {
            return None;
        }
        let faces = [first_name.clone(), second_name.clone()];
        Some(Picked {
            native: native(signature),
            ..Picked::new(PickTarget::Entity(TopoName::between(
                faces,
                BTreeSet::new(),
            )))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::View;

    #[test]
    fn two_records_of_one_name_are_one_face_of_a_vertex() {
        let named = |name: u32| Named {
            face: FaceId::mint(format!("alibre:brep:face#{name}")).unwrap(),
            name: TopoName::Bounded {
                faces: BTreeSet::new(),
                ends: BTreeSet::new(),
                index: Some(name),
            },
            native: String::new(),
            plane: None,
        };
        let (one, two) = (named(1), named(2));
        let picked = meeting([&one, &one, &two]);
        let PickTarget::Entity(TopoName::Meeting { faces, .. }) = picked.target else {
            panic!("a vertex")
        };
        assert_eq!(faces.len(), 2);
    }

    #[test]
    fn an_edge_beside_a_split_face_does_not_resolve() {
        let text = "#0[{513,0,0[#1][#2]}]";
        let mut bytes = u32::try_from(text.len()).unwrap().to_le_bytes().to_vec();
        bytes.extend_from_slice(text.as_bytes());
        let named = [(vec![1, 3], 1), (vec![1, 4], 2), (vec![2], 3)]
            .into_iter()
            .map(|(records, index)| {
                let entry = Named {
                    face: FaceId::mint(format!("alibre:brep:face#{index}")).unwrap(),
                    name: TopoName::Bounded {
                        faces: BTreeSet::new(),
                        ends: BTreeSet::new(),
                        index: Some(index),
                    },
                    native: String::new(),
                    plane: None,
                };
                (records, entry)
            })
            .collect();
        let selections = Selections {
            autograph: Autograph::parse(View::over_retained(&bytes)).unwrap(),
            named,
            fillet_faces: Vec::new(),
            split: BTreeMap::from([(
                1,
                SplitBase {
                    pieces: 2,
                    before_split: None,
                },
            )]),
        };
        assert!(selections.edge("#0", 5).is_none());
    }

    #[test]
    fn a_split_face_resolves_only_before_its_earliest_split() {
        let mut bytes = Vec::new();
        for text in ["#0[#1]", "#1[{513,0,0[#1][#2]}]"] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        let unsplit_name = TopoName::Generated {
            kind: NameKind::Face,
            feature: FeatureId::mint("alibre:step:feature#10".to_owned()).unwrap(),
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        };
        let other_name = TopoName::Generated {
            kind: NameKind::Face,
            feature: FeatureId::mint("alibre:step:feature#10".to_owned()).unwrap(),
            role: Some(GenerationRole::Side),
            generator: None,
            index: Some(1),
        };
        let named = BTreeMap::from([(
            vec![2],
            Named {
                face: FaceId::mint("alibre:brep:face#2".to_owned()).unwrap(),
                name: other_name.clone(),
                native: "#2".to_owned(),
                plane: None,
            },
        )]);
        let frame = Frame {
            origin: [0.0, 0.0, 10.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        };
        let selections = Selections {
            autograph: Autograph::parse(View::over_retained(&bytes)).unwrap(),
            named,
            fillet_faces: Vec::new(),
            split: BTreeMap::from([(
                1,
                SplitBase {
                    pieces: 2,
                    before_split: Some(UnsplitFace {
                        name: unsplit_name.clone(),
                        maker_at: 2,
                        earliest_split_at: 6,
                        planes: Some(vec![
                            ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
                            ([5.0, 0.0, 10.0], [0.0, 0.0, 1.0]),
                        ]),
                    }),
                },
            )]),
        };
        // Strictly between maker (2) and split (6): resolves to unsplit face and edge.
        let picked = selections.face("#0", Some(&frame), 4).unwrap();
        assert_eq!(picked.target, PickTarget::Entity(unsplit_name.clone()));
        assert!(selections.edge("#1", 4).is_some());
        // At or after the split (6), or at/before maker (2): refuses.
        assert!(selections.face("#0", Some(&frame), 6).is_none());
        assert!(selections.face("#0", Some(&frame), 7).is_none());
        assert!(selections.face("#0", Some(&frame), 2).is_none());
        assert!(selections.edge("#1", 6).is_none());
        // Off-plane frame refuses even before the split.
        let shifted = Frame {
            origin: [0.0, 0.0, 12.0],
            ..frame
        };
        assert!(selections.face("#0", Some(&shifted), 4).is_none());
    }
}
