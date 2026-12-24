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

use cadmpeg_core::text::NonBlankString;

use crate::autograph::{Autograph, FaceCode, FaceRecord, Target, EXTRUSION_KIND, REVOLUTION_KIND};
use crate::design::mint;
use crate::history::{Curve, Frame, History, Operation};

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

/// One face of the body that a fillet-face record names.
struct FilletFace {
    record: u32,
    face: FaceId,
    /// The fillet that made the face.
    fillet: FeatureId,
    /// The two face records beside the edge that the fillet replaced.
    edge: (u32, u32),
}

/// The face that a fillet made in the place of one edge.
pub(crate) struct Blend<'a> {
    pub(crate) face: &'a FaceId,
    /// The faces beside the edge.
    pub(crate) sides: [&'a FaceId; 2],
}

/// The face records that name one face of the body each.
pub(crate) struct Selections {
    autograph: Autograph,
    /// The faces by the records they carry: the face record, then the piece
    /// records of the splits that made the face.
    named: BTreeMap<Vec<u32>, Named>,
    fillet_faces: Vec<FilletFace>,
    /// For each face record that a later feature split: the number of faces
    /// that carry it as the face they were split from.
    split: BTreeMap<u32, usize>,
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
/// lateral face is swept from a sketch entity. A loft names its first and
/// last section caps. A revolution names its angle-zero and end-angle caps.
/// The remaining records keep their code.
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

/// The discriminator of a face record, where it states exactly one.
fn discriminator(record: &FaceRecord) -> Option<u32> {
    match record.numbers.as_slice() {
        [number] => Some(*number),
        _ => None,
    }
}

/// The sketch curve that sweeps the lateral face `record` of an extrusion or a
/// revolution: the line or circle of the profile sketch whose number is the one
/// discriminator of the record. `None` for any other record, and where the
/// sketch holds no line or circle of that number: no committed file shows the
/// wall of another curve.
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

/// The name that the face record `record` gives to its face, where the state
/// of the record is a state of `history` whose feature is `features` at that
/// position and the record holds at most one discriminator. The name states the
/// generating sketch curve where the discriminator names one, and the
/// discriminator itself otherwise.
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

/// The pick of the vertex where three faces meet.
fn meeting(faces: [&Named; 3]) -> Picked {
    Picked {
        target: PickTarget::Entity(TopoName::Meeting {
            faces: faces.map(|face| face.name.clone()).into(),
            index: None,
        }),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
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
        let mut fillet_faces = Vec::new();
        for (records, faces) in claims {
            if let [first, _, ..] = records.as_slice() {
                *split.entry(*first).or_insert(0) += faces.len();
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
        // Two records that state one name name no face.
        let mut seen = BTreeSet::new();
        let mut repeated = BTreeSet::new();
        for entry in named.values() {
            if !seen.insert(&entry.name) {
                repeated.insert(entry.name.clone());
            }
        }
        named.retain(|_, entry| !repeated.contains(&entry.name));
        Self {
            autograph,
            named,
            fillet_faces,
            split,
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
        let entry = self.whole(record)?;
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
            resolution: None,
        })
    }

    /// The feature that made `face`, where one face record names it and no
    /// later feature split it.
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

    /// The face that `fillet` made in the place of the edge that `signature`
    /// selects, where one fillet-face record states that edge and no later
    /// feature split the face.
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

    /// The end of the edge that `signature` selects on the sketch plane, where
    /// the edge lies between two side faces of one extrusion.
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

    /// The end of the edge that `signature` selects at the face `end`, by the
    /// names of the three faces that meet there.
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

    /// The edge that `signature` selects, as a pick of the edge by the names
    /// of the two faces beside it.
    pub(crate) fn edge(&self, signature: &str) -> Option<Picked> {
        let Target::Edge(first, second) = self.autograph.target(signature)? else {
            return None;
        };
        let (first, second) = (self.whole(first)?, self.whole(second)?);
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
    use crate::history::{End, Feature, Primitive, Sketch, Support};
    use cadmpeg_core::decode::View;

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
            split: BTreeMap::from([(1, 2)]),
        };
        assert!(selections.edge("#0").is_none());
    }

    #[test]
    fn a_lateral_face_takes_the_sketch_curve_of_its_number() {
        let line = |record, number| Primitive {
            record,
            curve: Curve::Line {
                start: [0.0, 0.0],
                end: [1.0, 0.0],
            },
            number,
        };
        let history = History {
            features: vec![Feature {
                record: 1,
                name: "Sketch1".to_owned(),
                operation: Operation::Sketch(Box::new(Sketch {
                    record: 2,
                    name: "Sketch1".to_owned(),
                    frame: Frame {
                        origin: [0.0; 3],
                        x: [1.0, 0.0, 0.0],
                        y: [0.0, 1.0, 0.0],
                        z: [0.0, 0.0, 1.0],
                    },
                    support: Support::Plane(0),
                    primitives: vec![
                        Primitive {
                            record: 10,
                            curve: Curve::Point([0.0, 0.0]),
                            number: Some(1),
                        },
                        line(11, Some(2)),
                        line(12, None),
                    ],
                    points: Vec::new(),
                    constraints: Vec::new(),
                })),
            }],
            ..History::default()
        };
        let extrude = Operation::Extrude {
            cut: Some(false),
            sketch: 0,
            end: End::ThroughAll,
            reversed: false,
        };
        let record = |numbers| FaceRecord {
            state: 1,
            kind: EXTRUSION_KIND,
            code: FaceCode::Lateral,
            numbers,
        };
        assert_eq!(
            generator(&record(vec![2]), &extrude, &history),
            Some(Generator::SketchEntity(
                mint("sketch-entity", 11_u32).unwrap()
            ))
        );
        // A point sweeps no wall, a number the block does not state at its
        // position names no curve, and two numbers name no one curve.
        for numbers in [vec![1], vec![3], vec![65537], vec![2, 1], Vec::new()] {
            assert_eq!(generator(&record(numbers), &extrude, &history), None);
        }
    }

    #[test]
    fn cap_roles_require_the_operation_kind() {
        let operations = [
            (
                Operation::Revolve {
                    sketch: 0,
                    axis_origin: [0.0; 3],
                    axis_direction: [0.0, 0.0, 1.0],
                    axis_feature: None,
                    angle: 0,
                },
                5,
            ),
            (
                Operation::Loft {
                    sections: vec![0, 1],
                    attributes: Vec::new(),
                },
                9,
            ),
        ];
        for (operation, kind) in operations {
            for (code, expected) in [
                (FaceCode::Front, GenerationRole::Start),
                (FaceCode::Back, GenerationRole::End),
            ] {
                let mut record = FaceRecord {
                    state: 0,
                    kind,
                    code,
                    numbers: Vec::new(),
                };
                assert_eq!(role(&record, &operation), expected);
                record.kind = EXTRUSION_KIND;
                assert!(matches!(
                    role(&record, &operation),
                    GenerationRole::Other(_)
                ));
            }
        }
    }
}
