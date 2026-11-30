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
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};

use super::sizes::LENGTH;
use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::literals::{
    parse_bounded_angle_rad, parse_dimension_display_length, parse_positive_dimension_length_mm,
    strip_diameter_modifier,
};
use crate::records;
use crate::resolved_features::hole_profile::{
    hole_sketch_construction, HoleHead as Head, HoleProfile, HoleTip,
};
use crate::resolved_features::holes::{axial_hole_profile, ProfileEvidence, ProfileGeometry};

/// The length that the text of a diameter dimension states.
fn diameter(text: &str) -> Option<PositiveLength> {
    strip_diameter_modifier(text)?;
    PositiveLength::try_from(parse_dimension_display_length(text)?).ok()
}

/// The profile sketch of a hole, with the operands that its dimensions hold.
struct Profile<'a> {
    owner: FeatureId,
    /// The dimensions of the sketch, each name with its text.
    dimensions: Vec<(&'a str, &'a str)>,
}

impl<'a> Profile<'a> {
    fn new(reader: &Reader<'a>, sketch: &'a records::Feature) -> Option<Self> {
        Some(Self {
            owner: reader.context.features.get(&sketch.id)?.clone(),
            dimensions: sketch
                .parameters
                .iter()
                .map(|(name, text)| (name.as_str(), text.as_str()))
                .collect(),
        })
    }

    /// The operand whose value is `value`: the first dimension that `parse`
    /// reads as it, else a literal.
    fn operand<Q: PartialEq>(
        &self,
        reader: &mut Reader<'_>,
        quantity: Quantity,
        value: Q,
        parse: impl Fn(&str) -> Option<Q>,
    ) -> Dimension<Q> {
        let name = self
            .dimensions
            .iter()
            .find(|(_, text)| parse(text).as_ref() == Some(&value))
            .map(|(name, _)| *name);
        let parameter = name.and_then(|name| reader.context.entries.owned(&self.owner, name));
        match parameter {
            Some(parameter) => {
                let kind = ValueKind::Quantity(quantity);
                reader.out.bound.push((parameter.clone(), kind));
                Dimension::Parameter(parameter.clone())
            }
            None => Dimension::Literal(value),
        }
    }

    fn diameter(
        &self,
        reader: &mut Reader<'_>,
        value: PositiveLength,
    ) -> Dimension<PositiveLength> {
        self.operand(reader, Quantity::LENGTH, value, diameter)
    }

    fn length<Q: From<PositiveLength> + PartialEq>(
        &self,
        reader: &mut Reader<'_>,
        value: PositiveLength,
    ) -> Dimension<Q> {
        self.operand(
            reader,
            Quantity::LENGTH,
            value.into(),
            |text| match diameter(text) {
                Some(_) => None,
                None => parse_positive_dimension_length_mm(text).map(Q::from),
            },
        )
    }

    fn angle(&self, reader: &mut Reader<'_>, value: InteriorAngle) -> Dimension<InteriorAngle> {
        self.operand(reader, Quantity::ANGLE, value, parse_bounded_angle_rad)
    }

    /// The bore that `hole` states.
    fn bore(&self, reader: &mut Reader<'_>, hole: &HoleProfile) -> Bore {
        let mut near_chamfer = None;
        let head = match hole.head {
            Head::Plain => HoleHead::Plain,
            Head::Counterbore { diameter, depth } => HoleHead::Counterbore {
                diameter: Some(self.diameter(reader, diameter)),
                depth: Some(self.length(reader, depth)),
            },
            Head::Countersink { diameter, angle } => HoleHead::Countersink(Cone {
                diameter: Some(self.diameter(reader, diameter)),
                depth: None,
                angle: Some(self.angle(reader, angle)),
            }),
            Head::Counterdrill {
                diameter,
                depth,
                entry_diameter,
                angle,
            } => {
                near_chamfer = Some(Cone {
                    diameter: Some(self.diameter(reader, entry_diameter)),
                    depth: None,
                    angle: Some(self.angle(reader, angle)),
                });
                HoleHead::Counterbore {
                    diameter: Some(self.diameter(reader, diameter)),
                    depth: Some(self.length(reader, depth)),
                }
            }
        };
        Bore {
            diameter: Some(self.diameter(reader, hole.diameter)),
            head: Some(head),
            taper: hole.taper.map(Dimension::<SlopeAngle>::Literal),
            bottom: hole.tip.map(|tip| match tip {
                HoleTip::Flat => HoleBottom::Flat,
                HoleTip::Point(angle) => HoleBottom::DrillPoint {
                    angle: Some(self.angle(reader, angle)),
                    depth_to: Some(DepthTo::Shoulder),
                },
            }),
            near_chamfer,
            neck_chamfer: None,
            far_chamfer: hole.exit.map(|(diameter, angle)| Cone {
                diameter: Some(self.diameter(reader, diameter)),
                depth: None,
                angle: Some(self.angle(reader, angle)),
            }),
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
    fn hole_profile(&self, profile: &records::Feature) -> Option<HoleProfile> {
        if let Some(hole) = hole_sketch_construction(profile) {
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
    let sketched = position.and_then(|position| reader.sketch(&position.id));
    let centers = sketched
        .is_some()
        .then(|| BTreeSet::from([CenterSource::Points]));
    let points = sketched.unwrap_or_else(|| reader.unread_picks("the positions of a hole"));
    let drawn = profile.and_then(|profile| reader.hole_profile(profile));
    let bound = profile.and_then(|profile| Profile::new(&reader, profile));
    let mut extent = None;
    let mut thread = None;
    let shape = match (drawn, bound, profile) {
        (Some(hole), Some(profile), _) => {
            extent = Some(match hole.depth {
                Some(depth) => Limit::Amount(profile.length(&mut reader, depth)),
                None => Limit::ThroughAll,
            });
            thread = hole.thread.map(|(major, length)| ThreadSpec {
                major_diameter: Some(profile.diameter(&mut reader, major)),
                length: Some(ThreadLength::Blind(profile.length(&mut reader, length))),
                ..UNREAD_THREAD
            });
            Some(HoleShape::Bore(profile.bore(&mut reader, &hole)))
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
/// of the one thread of the holes that made its faces; its length is its other
/// dimension, else that of its face.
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
        threads.dedup_by_key(|(_, major)| *major);
        if let [(sketch, major)] = threads[..] {
            let profile = Profile::new(&reader, sketch);
            major_diameter = profile.map(|profile| profile.diameter(&mut reader, major));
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
