// SPDX-License-Identifier: Apache-2.0
//! Holes and cosmetic threads.

use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, Cone, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
    Thread, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::options::{NativeOptions, Targets};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};

use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::literals::strip_diameter_modifier;
use crate::records;
use crate::resolved_features::hole_profile::{
    drawn_hole, DrawnHole, HoleHead as Head, HoleTip, Shown,
};
use crate::resolved_features::holes::{axial_hole_profile, ProfileEvidence, ProfileGeometry};

/// The sizes of a hole that the dimensions of the sketch of `owner` hold.
struct Sizes<'r, 'a> {
    reader: &'r mut Reader<'a>,
    owner: &'r FeatureId,
}

impl<'r, 'a> Sizes<'r, 'a> {
    fn new(reader: &'r mut Reader<'a>, owner: &'r FeatureId) -> Self {
        reader.context.name(owner, &reader.feature.id);
        Self { reader, owner }
    }
}

impl Sizes<'_, '_> {
    /// The operand that the dimension of `shown` holds.
    fn operand<L, Q: From<L>>(&mut self, kind: &ValueKind, shown: Shown<'_, L>) -> Dimension<Q> {
        let entries = self.reader.context.entries;
        let parameter = shown.name.and_then(|name| entries.owned(self.owner, name));
        if shown.name.is_none() {
            let operand = "which of several equal dimensions a size of a hole is";
            self.reader.unread(operand);
        }
        match parameter {
            Some(parameter) => {
                let bound = (parameter.clone(), kind.clone());
                self.reader.out.bound.push(bound);
                Dimension::Parameter(parameter.clone())
            }
            None => Dimension::Literal(shown.value.into()),
        }
    }

    fn length<Q: From<PositiveLength>>(
        &mut self,
        shown: Shown<'_, PositiveLength>,
    ) -> Dimension<Q> {
        self.operand(&LENGTH, shown)
    }

    fn cone(
        &mut self,
        diameter: Shown<'_, PositiveLength>,
        angle: Shown<'_, InteriorAngle>,
    ) -> Cone {
        Cone {
            diameter: Some(self.length(diameter)),
            depth: None,
            angle: Some(self.operand(&ANGLE, angle)),
        }
    }

    /// The bore that `hole` states.
    fn bore(&mut self, hole: &DrawnHole<'_>) -> Bore {
        let mut near_chamfer = None;
        let head = match hole.head {
            Head::Plain => HoleHead::Plain,
            Head::Counterbore { diameter, depth } => HoleHead::Counterbore {
                diameter: Some(self.length(diameter)),
                depth: Some(self.length(depth)),
            },
            Head::Countersink { diameter, angle } => {
                HoleHead::Countersink(self.cone(diameter, angle))
            }
            Head::Counterdrill {
                diameter,
                depth,
                entry_diameter,
                angle,
            } => {
                near_chamfer = Some(self.cone(entry_diameter, angle));
                HoleHead::Counterbore {
                    diameter: Some(self.length(diameter)),
                    depth: Some(self.length(depth)),
                }
            }
        };
        Bore {
            diameter: Some(self.length(hole.diameter)),
            head: Some(head),
            taper: hole.taper.map(Dimension::<SlopeAngle>::Literal),
            bottom: hole.tip.map(|tip| match tip {
                HoleTip::Flat => HoleBottom::Flat,
                HoleTip::Point(angle) => {
                    self.reader
                        .inferred("definition.operation.value.shape.bottom.value.depth_to");
                    HoleBottom::DrillPoint {
                        angle: Some(self.operand(&ANGLE, angle)),
                        depth_to: Some(DepthTo::Shoulder),
                    }
                }
            }),
            near_chamfer,
            neck_chamfer: None,
            far_chamfer: hole
                .exit
                .map(|(diameter, angle)| self.cone(diameter, angle)),
        }
    }
}

impl<'a> Reader<'a> {
    /// The sketch of the positions and the sketch of the profile of the hole
    /// `hole`, each where one is established.
    fn hole_sketches(&self, hole: &records::Feature) -> [Option<&'a records::Feature>; 2] {
        let read = self.context.read;
        let children = read.children(hole);
        let drawn = |sketch: &records::Feature| {
            let mut texts = sketch.parameters.values();
            texts.any(|text| strip_diameter_modifier(text).is_some())
        };
        let mut position = read.objects.hole_positions.get(&hole.id).copied();
        let mut profile = read.objects.hole_profiles.get(&hole.id).copied();
        if profile.is_none() {
            let mut drawn = children
                .iter()
                .filter(|child| position.is_none_or(|position| position.id != child.id))
                .filter(|child| drawn(child));
            profile = drawn.next().copied().filter(|_| drawn.next().is_none());
        }
        if let (None, Some(profile)) = (position, profile) {
            let mut others = children.iter().filter(|child| child.id != profile.id);
            position = others.next().copied().filter(|_| others.next().is_none());
            if children.len() < 2 && position.is_none() {
                position = read.beside(hole, profile);
            }
        }
        [position, profile]
    }

    /// The hole that the dimensions of the sketch `profile` and what it draws
    /// state.
    fn hole_profile(&self, profile: &'a records::Feature) -> Option<DrawnHole<'a>> {
        if let Some(hole) = drawn_hole(profile) {
            return Some(hole);
        }
        let context = self.context;
        let sketch = context
            .features
            .get(&profile.id)
            .and_then(|feature| context.sketch_of.get(feature));
        let mut geometry = ProfileGeometry::default();
        for entity in context
            .entities
            .iter()
            .filter(|entity| Some(&entity.sketch) == sketch && entity.construction != Some(true))
        {
            match &entity.definition {
                EntityDefinition::Free(curve)
                | EntityDefinition::Defined {
                    solved: Some(curve),
                    ..
                } => match curve {
                    PlanarCurve::Line { start, end } => geometry.lines.push((*start, *end)),
                    PlanarCurve::Point(point) => geometry.points.push(*point),
                    _ => {}
                },
                EntityDefinition::Defined { solved: None, .. } => {}
            }
        }
        axial_hole_profile(profile, &geometry, ProfileEvidence::Dimensions)
    }
}

pub(super) fn hole(mut reader: Reader<'_>) -> FeatureOperation {
    let [position, profile] = reader.hole_sketches(reader.record);
    let context = reader.context;
    if let Some(sketch) = position.and_then(|sketch| context.features.get(&sketch.id)) {
        context.name(sketch, &reader.feature.id);
    }
    let sketched = position.and_then(|position| reader.sketch(&position.id));
    let centers = sketched
        .is_some()
        .then(|| BTreeSet::from([CenterSource::Points]));
    let points = sketched.unwrap_or_else(|| reader.unread_picks("the positions of a hole"));
    let drawn = profile.and_then(|profile| reader.hole_profile(profile));
    let owner = profile.and_then(|profile| reader.context.features.get(&profile.id));
    let mut extent = None;
    let mut thread = None;
    let shape = match (drawn, owner, profile) {
        (Some(hole), Some(owner), _) => {
            let mut sizes = Sizes::new(&mut reader, owner);
            extent = Some(match hole.depth {
                Some(depth) => Limit::Amount(sizes.length(depth)),
                None => {
                    sizes.reader.inferred("definition.operation.value.extent");
                    Limit::ThroughAll
                }
            });
            thread = hole.thread.map(|(major, length)| ThreadSpec {
                major_diameter: Some(sizes.length(major)),
                length: Some(ThreadLength::Blind(sizes.length(length))),
                ..UNREAD_THREAD
            });
            Some(HoleShape::Bore(sizes.bore(&hole)))
        }
        (_, _, Some(profile)) => reader.sketch(&profile.id).map(HoleShape::Revolved),
        _ => None,
    };
    let shape = shape.unwrap_or_else(|| {
        reader.unread("the shape of a hole");
        HoleShape::Bore(Bore {
            diameter: None,
            head: None,
            taper: None,
            bottom: None,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        })
    });
    reader.unread("the start face of a hole");
    FeatureOperation::Hole(Box::new(Hole {
        positions: HolePositions::Points { points, centers },
        start: None,
        direction: None,
        shape,
        extent,
        standard: None,
        thread,
        targets: Some(Targets::unread(Anchor::Input)),
        series: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

const UNREAD_THREAD: ThreadSpec = ThreadSpec {
    standard: None,
    major_diameter: None,
    minor_diameter: None,
    pitch_diameter: None,
    pitch: None,
    hand: None,
    length: None,
    modeled: None,
};

/// A cosmetic thread: its diameter is the dimension shown as one, else that
/// of the one thread of the holes that made its faces, a value where several
/// holes show it; its length is its other dimension, else that of its face.
pub(super) fn thread(mut reader: Reader<'_>) -> FeatureOperation {
    let mut major_diameter = None;
    let mut length = Some(ThreadLength::Full);
    for name in reader.dimensions() {
        let text = &reader.record.parameters[name];
        if strip_diameter_modifier(text).is_some() {
            major_diameter = reader.named_size(name, &LENGTH, PositiveLength::new);
        } else if let Some(value) = reader.named_size(name, &LENGTH, PositiveLength::new) {
            length = Some(ThreadLength::Blind(value));
        }
    }
    let context = reader.context;
    let faces = context.read.faces(reader.record);
    if major_diameter.is_none() {
        let holes = faces.iter().filter_map(|face| {
            let record = context.read.record_of_id(face.owner?)?;
            (classify(record) == Some(FeatureClass::Hole)).then_some(record)
        });
        let mut threads = holes
            .filter_map(|hole| {
                let [_, sketch] = reader.hole_sketches(hole);
                let (major, _) = reader.hole_profile(sketch?)?.thread?;
                Some((sketch?, major))
            })
            .collect::<Vec<_>>();
        threads.dedup_by(|(later, major), (kept, shown)| {
            let agree = major.value == shown.value;
            if agree && later.id != kept.id {
                shown.name = None;
            }
            agree
        });
        if let [(sketch, major)] = threads[..] {
            if let Some(owner) = context.features.get(&sketch.id) {
                let mut sizes = Sizes::new(&mut reader, owner);
                major_diameter = Some(sizes.length(major));
                reader.inferred("definition.operation.value.spec.major_diameter");
            }
        }
    }
    if major_diameter.is_none() {
        reader.unread("the diameter of a thread");
    }
    reader.unread("the standard, the pitch and the hand of a thread");
    let face = faces
        .first()
        .and_then(|face| reader.faces([face]))
        .unwrap_or_else(|| reader.unread_picks("the face of a thread"));
    FeatureOperation::Thread(Box::new(Thread {
        face,
        start: None,
        spec: ThreadSpec {
            major_diameter,
            length,
            modeled: Some(Dimension::Literal(false)),
            ..UNREAD_THREAD
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
