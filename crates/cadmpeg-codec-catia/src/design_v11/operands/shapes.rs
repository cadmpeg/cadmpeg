// SPDX-License-Identifier: Apache-2.0
//! The operands of the surface, wireframe, and transform features (§7.3.3).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ParameterId, SketchId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::selection::{Continuity, Propagation};
use cadmpeg_ir::scalar::Length;

use super::{Domain, Reader, TurnEnd, Value, OPERAND_CLASSES};
use crate::classes;
use crate::native::display::stated_text;
use crate::native::named_records::NamedRecord;
use crate::native::named_value::StoredValue;
use crate::operation::shape::{
    Border, CircleInput, Connected, Contact, FitPoint, Heading, Healed, KeptPieces, Motion,
    OptionValue, Shape, ShapeOperands, Spread, Supported, SweptLine, SweptSection, Template,
    Turning, Wire,
};
use crate::operation::{Curve, Effect, End, Ends, Operands, Operation, ScalarKind, Target};

const DIRECTION: &str = "GSMDirection";
const RESULT_OUT: &str = "ResultOUT";
const VERTICES: [&str; 3] = [
    "FeatureBORDERFVERTEX",
    "FeatureFVERTEX",
    "FeatureWIREFVERTEX",
];
const SINGLE: i32 = 3;
const WHOLE_BORDER: i32 = 4;
const INTERSECTION_MODES: [&str; 4] = [
    "IntersectSolid",
    "IntExtendMode",
    "IntExtrapolateMode",
    "IntIntersectMode",
];
const BOOKKEEPING: [&str; 5] = [
    "_FtrList",
    "Activity",
    "Component",
    "FromExternalSpecification",
    "TypeObject",
];

type Relate = fn(Target) -> CircleInput;

struct Read {
    shape: Option<Shape>,
    open: &'static [&'static str],
    extra: Vec<(String, OptionValue)>,
}

impl Read {
    fn new(shape: Option<Shape>, open: &'static [&'static str]) -> Self {
        Self {
            shape,
            open,
            extra: Vec::new(),
        }
    }

    fn with_extra(
        shape: Option<Shape>,
        open: &'static [&'static str],
        extra: Vec<(String, OptionValue)>,
    ) -> Self {
        Self { shape, open, extra }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::design_v11) enum Element {
    Point,
    Line,
    Plane,
}

impl Element {
    fn of(class: &str) -> Option<Self> {
        match classes::operation(class) {
            Operation::Point => Some(Self::Point),
            Operation::Curve(Curve::Line) => Some(Self::Line),
            Operation::Plane | Operation::Origin { .. } => Some(Self::Plane),
            _ if class.ends_with("VERTEX") => Some(Self::Point),
            _ if class.ends_with("EDGE") || class == "GSMAxisExplicit" => Some(Self::Line),
            _ if class.ends_with("RSUR") => Some(Self::Plane),
            _ => None,
        }
    }
}

fn contact(number: Option<i32>) -> Option<Contact> {
    match number? {
        0 => Some(Contact::Point),
        1 => Some(Contact::Tangent),
        2 => Some(Contact::Curvature),
        _ => None,
    }
}

fn material(record: &NamedRecord<'_>) -> Option<Effect> {
    match record.properties().integer("BooleanOperation")? {
        2 => Some(Effect::Add),
        3 => Some(Effect::Remove),
        _ => None,
    }
}

fn trim_sides(record: &NamedRecord<'_>, count: usize) -> Option<Vec<Option<bool>>> {
    let numbers = |name, count: usize| {
        record
            .properties()
            .integers(name)
            .filter(|sides| sides.len() == count)
    };
    let next = numbers("OrientationNext", count)?;
    let previous = numbers("OrientationPrevious", count.checked_sub(1)?)?;
    let sides = (0..count)
        .map(|element| {
            let before = element.checked_sub(1).and_then(|at| next.get(at));
            let after = previous.get(element);
            let side = match (before, after) {
                (Some(before), Some(after)) => (before == after).then_some(before),
                (side, None) | (None, side) => side,
            }?;
            match side {
                0 => Some(true),
                1 => Some(false),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    sides.iter().any(Option::is_some).then_some(sides)
}

fn at_least<T>(least: usize, items: Vec<T>) -> Option<Vec<T>> {
    (items.len() >= least).then_some(items)
}

/// The stored result of a feature lists the inputs that it was made from. That list agrees with
/// the operands of these classes while no property selects another mode.
fn inputs_confirmed(record: &NamedRecord<'_>, class: &str, shape: &Shape) -> bool {
    let properties = record.properties();
    let unset = |name| properties.integer(name) == Some(0) || properties.is_unset(name);
    match (class, shape) {
        ("GSMAssemble", Shape::Join { .. }) => {
            record.fields().entities("SubElementsToRemove").is_empty()
        }
        ("GSMIntersect", Shape::Wire(Wire::Intersection(sides))) => {
            sides.iter().all(|side| !side.is_empty()) && INTERSECTION_MODES.into_iter().all(unset)
        }
        ("GSMFill", Shape::Patch(borders)) => {
            borders.iter().all(|border| border.supported.is_none()) && unset("Continuity")
        }
        _ => false,
    }
}

fn settled(shape: &Shape) -> bool {
    match shape {
        Shape::Extrude { direction, .. } => *direction != Some(Heading::Profile),
        Shape::Transform {
            in_place: false,
            motion: Motion::MirrorPlane(_) | Motion::Translate { .. } | Motion::Rotate { .. },
            ..
        }
        | Shape::Extract {
            spread: Some(Spread::Border | Spread::Propagated(_)),
            ..
        }
        | Shape::Offset {
            distance: Some(_), ..
        }
        | Shape::Split {
            kept: Some(KeptPieces::Side { .. }),
            ..
        }
        | Shape::Wire(
            Wire::Projection { .. }
            | Wire::Parallel {
                offset: Some(_), ..
            },
        ) => true,
        Shape::Wire(Wire::Circle(inputs)) => {
            matches!(inputs.first(), Some(CircleInput::Center(_)))
        }
        _ => false,
    }
}

impl<'r, 'a> Reader<'r, 'a> {
    pub(super) fn shape(
        &mut self,
        record: &NamedRecord<'a>,
        class: &str,
    ) -> Result<Operands, CodecError> {
        let read = match class {
            "GSMExtrude" => self.sheet_extrude(record)?,
            "GSMRevol" => self.sheet_revolve(record)?,
            "GSMSweep" => self.sheet_sweep(record)?,
            "GSMLoft" => self.loft(record)?,
            "GSMBlend" => self.blend(record)?,
            "GSMTranslate" | "GSMRotate" | "GSMSymmetry" | "GSMScaling" | "GSMAxisToAxis" => {
                self.transform(record, class)?
            }
            "GSMFill" | "StFillFeature" => self.fill(record)?,
            "GSMAssemble" => Read::new(
                self.join(record, "Elements", "DevUser")?,
                &["ElementsToFederate", "SubElementsToRemove"],
            ),
            "GSMHealing" => Read::new(
                self.join(record, "BodyToHeal", "MergeDist")?,
                &["FixElements"],
            ),
            "GSMExtract" => self.extract(record)?,
            "GSMMultiExtract" => Read::new(self.extracts(record)?, &[]),
            "GSMNear" => {
                let nearest = self.copy(record, "MultiElement", Some(Spread::Nearest), false)?;
                Read::new(nearest, &["ReferenceElement", "Type"])
            }
            "GSMInverse" => {
                let inverse = self.copy(record, "InverseElem", None, true)?;
                Read::new(inverse, &["InverseOrientation"])
            }
            classes::RESULT_LIST => Read::new(None, &["_FtrList"]),
            "UdfFeature" => self.template(record)?,
            "GSMBoundary" => self.boundary(record)?,
            "GSMExtrapol" => self.extrapolate(record)?,
            "GSMOffset" => self.sheet_offset(record)?,
            "GSMSplit" => self.sheet_split(record)?,
            "GSMTrim" => self.trim(record)?,
            "GSMFillet" => self.sheet_fillet(record)?,
            "FaceFillet" => self.face_fillet(record)?,
            "GSMIntersect" => Read::new(self.intersection(record)?, &[]),
            "GSMCombine" => Read::new(
                self.pair(record, ["Curve1", "Curve2"])?
                    .map(|pair| Shape::Wire(Wire::Combined(pair))),
                &["SolutionTypeCombine"],
            ),
            "GSMProject" => Read::new(self.projection(record)?, &["SolutionType"]),
            "GSMHelix" => self.helix(record)?,
            "GSMCurve" => self.spline(record)?,
            "St3DCurveFeature" => self.fitted(record)?,
            "GSMCircle" => self.circle(record)?,
            "GSMCorner" => self.corner(record)?,
            "GSMCurvePar" => self.parallel(record)?,
            "GSMConnect" => self.connection(record)?,
            "GSMCurveSmooth" => Read::new(
                self.smoothed(record)?,
                &["TopoSimplifActivity", "CorrectionMode"],
            ),
            class if keeps_options(class) => Read::new(None, &[]),
            _ => return Ok(Operands::default()),
        };
        if read
            .shape
            .as_ref()
            .is_some_and(|shape| !settled(shape) && !inputs_confirmed(record, class, shape))
        {
            let readings = &mut self.open.surface_readings;
            readings.push(record.object.id.clone());
        }
        let mut options = self.named_options(record, read.open)?;
        options.extend(read.extra);
        if read.shape.is_none() {
            self.field_options(record, &mut options)?;
        }
        Ok(Operands {
            shape: Some(Box::new(ShapeOperands {
                shape: read.shape,
                options,
                sketches: self.sketches_of(record)?,
            })),
            ..Operands::default()
        })
    }

    fn side(&mut self, record: &NamedRecord<'a>) {
        self.open.surface_sides.push(record.object.id.clone());
    }

    fn sketches_of(&self, record: &NamedRecord<'a>) -> Result<Vec<SketchId>, CodecError> {
        let mut sketches = Vec::new();
        let mut entered = BTreeSet::new();
        let mut open = record.fields().all().collect::<Vec<_>>();
        open.reverse();
        while let Some(entity_id) = open.pop() {
            if !self.charge_read() {
                break;
            }
            if !entered.insert(entity_id) {
                continue;
            }
            let Some(child) = self.named.record(self.graph, entity_id) else {
                continue;
            };
            if let Some(sketch) = self.sketch(child)? {
                sketches.push(sketch.id.clone());
            } else if OPERAND_CLASSES.contains(&child.class()) {
                let first = open.len();
                open.extend(child.fields().all());
                let added = open.len().checked_sub(first).ok_or_else(|| {
                    CodecError::malformed("CATIA operand sketch search stack shrunk unexpectedly")
                })?;
                self.ctx.charge_entities(
                    u64_from_index(added),
                    "find the sketches of a CATIA operand record",
                )?;
                open[first..].reverse();
            }
        }
        Ok(sketches)
    }

    pub(super) fn option(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<OptionValue>, CodecError> {
        let mut records = Vec::new();
        let mut seen = BTreeSet::new();
        for &entity_id in record.fields().entities(name) {
            if !self.charge_read() {
                break;
            }
            let scalar = match self.named.record(self.graph, entity_id) {
                Some(selected) => super::value(selected)?.is_some(),
                None => true,
            };
            if !scalar && seen.insert(entity_id) {
                records.extend(self.target(entity_id)?);
            }
        }
        if !records.is_empty() {
            return Ok(Some(OptionValue::Records(records)));
        }
        Ok(record
            .properties()
            .integers(name)
            .filter(|integers| !integers.is_empty())
            .map(OptionValue::Integers))
    }

    pub(in crate::design_v11) fn named_options(
        &self,
        record: &NamedRecord<'a>,
        names: &[&str],
    ) -> Result<Vec<(String, OptionValue)>, CodecError> {
        let variant = self.select(record, "TypeObject");
        let mut options = Vec::new();
        for name in names {
            let mut value = self.option(record, name)?;
            if let (None, Some(variant)) = (&value, &variant) {
                value = self.option(variant, name)?;
            }
            options.extend(value.map(|value| ((*name).to_owned(), value)));
        }
        Ok(options)
    }

    pub(super) fn field_options(
        &self,
        record: &NamedRecord<'a>,
        options: &mut Vec<(String, OptionValue)>,
    ) -> Result<(), CodecError> {
        let mut names = options
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<BTreeSet<_>>();
        let variant = self.select(record, "TypeObject");
        for source in std::iter::once(record).chain(variant) {
            for name in source.fields().names() {
                if BOOKKEEPING.contains(&name) || !names.insert(name.to_owned()) {
                    continue;
                }
                if let Some(value @ OptionValue::Records(_)) = self.option(source, name)? {
                    options.push((name.to_owned(), value));
                }
            }
        }
        Ok(())
    }

    fn itself(&self, record: &NamedRecord<'a>) -> Result<Option<Target>, CodecError> {
        self.target(record.entity.entity_id)
    }

    pub(super) fn pair(
        &self,
        record: &NamedRecord<'a>,
        [first, second]: [&str; 2],
    ) -> Result<Option<[Target; 2]>, CodecError> {
        Ok(self
            .only(record, first)?
            .zip(self.only(record, second)?)
            .filter(|(first, second)| first != second)
            .map(|(first, second)| [first, second]))
    }

    pub(super) fn heading(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Heading>, CodecError> {
        let Some(direction) = self.select(record, name) else {
            return Ok(None);
        };
        if direction.class() != DIRECTION {
            return Ok(self.itself(direction)?.map(Heading::Element));
        }
        Ok(match direction.properties().integer("DirType") {
            Some(0) => Some(
                self.only(direction, "ElementDir")?
                    .map_or(Heading::Profile, Heading::Element),
            ),
            Some(1) => {
                let component = |name| self.value(direction, name, ScalarKind::Real);
                let components = [
                    component("RatioX")?,
                    component("RatioY")?,
                    component("RatioZ")?,
                ];
                match components {
                    [Some(x), Some(y), Some(z)]
                        if [&x, &y, &z].iter().any(|value| value.stored != 0.0) =>
                    {
                        Some(Heading::Components {
                            components: [x.id, y.id, z.id],
                            frame: self.only(direction, "RefAxis")?,
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        })
    }

    fn sheet_extrude(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Formula", "FirstLimitType", "SecondLimitType"];
        const UNDIRECTED: &[&str] = &[
            "Direction",
            "Orientation",
            "Formula",
            "FirstLimitType",
            "SecondLimitType",
        ];
        let Some(profile) = self.only(record, "Element1")? else {
            return Ok(Read::new(None, OPEN));
        };
        let direction = self.heading(record, "Direction")?;
        let open = if direction.is_some() {
            OPEN
        } else {
            UNDIRECTED
        };
        let end = self.sheet_end(record, "FirstUpto", "Length1")?;
        let start = self.sheet_end(record, "SecondUpto", "Length2")?;
        let ends = self.both(record, start, end, || End::Limit(Limit::Unread));
        Ok(Read::new(
            Some(Shape::Extrude {
                profile,
                direction,
                reversed: record.properties().flag("Orientation"),
                ends: ends.map(|(start, end)| Box::new(Ends { start, end })),
            }),
            open,
        ))
    }

    fn sheet_end(
        &mut self,
        record: &NamedRecord<'a>,
        element: &str,
        length: &str,
    ) -> Result<Option<End>, CodecError> {
        if let Some(target) = self.only(record, element)? {
            self.open.limits.push(record.object.id.clone());
            return Ok(Some(End::Element {
                target,
                offset: None,
            }));
        }
        Ok(self
            .parameter(record, length, Domain::Length)?
            .map(|length| End::Limit(Limit::Amount(Dimension::Parameter(length)))))
    }

    fn sheet_revolve(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Orientation"];
        let Some(selected) = self.select(record, "Element1") else {
            return Ok(Read::new(None, OPEN));
        };
        let Some(profile) = self.itself(selected)? else {
            return Ok(Read::new(None, OPEN));
        };
        let axis = match self.only(record, "Line")? {
            Some(line) => Some(Turning::Element(line)),
            None => self
                .sketch(selected)?
                .and_then(|sketch| self.center_line(selected, sketch))
                .map(Turning::Sketch),
        };
        let end = self.value(record, "Angle1", ScalarKind::Angle)?;
        let start = self.value(record, "Angle2", ScalarKind::Angle)?;
        let turn = self.turn(record, start.map(TurnEnd::at), end.map(TurnEnd::at));
        Ok(Read::new(
            Some(Shape::Revolve {
                profile,
                axis,
                turn,
            }),
            OPEN,
        ))
    }

    fn sheet_sweep(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        let Some(variant) = self.select(record, "TypeObject") else {
            return Ok(Read::new(None, &[]));
        };
        Ok(match variant.class() {
            "GSMSweepUnspec" => Read::new(self.profile_sweep(variant)?, &[]),
            "GSMSweepSegment" | "GSMSweepCircle" => {
                let section = if variant.class() == "GSMSweepSegment" {
                    self.line_section(variant)?
                } else {
                    self.circle_section(variant)?
                };
                let Some(section) = section else {
                    return Ok(Read::new(None, &["Mode"]));
                };
                let shape = Shape::ImplicitSweep {
                    section,
                    spine: self.only(variant, "Spine")?,
                    limits: self.relimits(variant)?,
                    solution: variant
                        .properties()
                        .integer("SolutionNumber")
                        .and_then(|number| u32::try_from(number).ok())
                        .filter(|number| *number != 0),
                };
                Read::new(Some(shape), &["Mode"])
            }
            _ => Read::new(None, &[]),
        })
    }

    fn relimits(&self, record: &NamedRecord<'a>) -> Result<[Option<Target>; 2], CodecError> {
        Ok([
            self.only(record, "RelimElem1")?,
            self.only(record, "RelimElem2")?,
        ])
    }

    fn profile_sweep(&self, variant: &NamedRecord<'a>) -> Result<Option<Shape>, CodecError> {
        let Some(inputs) = self.select(variant, "PositioningInputs") else {
            return Ok(None);
        };
        let mut guides = self.targets(inputs, "Guide")?;
        let first_missing = matches!(self.record_slots(inputs, "Guide").first(), Some(None));
        let path = match self.only(inputs, "Spine")? {
            Some(spine) => spine,
            None if guides.is_empty() || first_missing => return Ok(None),
            None => guides.remove(0),
        };
        guides.retain(|guide| *guide != path);
        let limits = self.relimits(inputs)?;
        Ok(self.only(inputs, "Profile")?.map(|profile| Shape::Sweep {
            profile,
            path,
            guides,
            limits,
        }))
    }

    fn line_section(&self, variant: &NamedRecord<'a>) -> Result<Option<SweptSection>, CodecError> {
        let mut guides = self.targets(variant, "GuideCrv")?.into_iter();
        if matches!(self.record_slots(variant, "GuideCrv").first(), Some(None)) {
            return Ok(None);
        }
        let (Some(guide), second) = (guides.next(), guides.next()) else {
            return Ok(None);
        };
        let line = match (variant.properties().integer("Mode"), second) {
            (Some(1), Some(second)) => Some(SweptLine::TwoGuides([guide, second])),
            (Some(4), _) => match self.only(variant, "GuideSurf")? {
                Some(surface) => Some(SweptLine::Surface {
                    guide,
                    surface,
                    angle: self.parameter(variant, "Angle", Domain::Angle)?,
                }),
                None => None,
            },
            (Some(6), _) => match self.heading(variant, "DraftDirection")? {
                None | Some(Heading::Profile) => None,
                Some(direction) => Some(SweptLine::Direction {
                    guide,
                    direction,
                    angle: self.parameter(variant, "Angle", Domain::Angle)?,
                }),
            },
            _ => None,
        };
        let mut lengths = [None, None];
        for (length, record) in lengths.iter_mut().zip(self.record_slots(variant, "Length")) {
            let Some(record) = record else {
                continue;
            };
            *length = super::value(record)?
                .filter(|value| value.kind == ScalarKind::Length)
                .map(|value| value.id);
        }
        Ok(line.map(|line| SweptSection::Line { line, lengths }))
    }

    fn circle_section(
        &self,
        variant: &NamedRecord<'a>,
    ) -> Result<Option<SweptSection>, CodecError> {
        if variant.properties().integer("Mode") != Some(6) {
            return Ok(None);
        }
        let radius = self.parameter(variant, "Radius", Domain::PositiveLength)?;
        Ok(self
            .only(variant, "Guide")?
            .map(|center| SweptSection::Circle { center, radius }))
    }

    fn loft(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &[
            "SectionCouplingPoints",
            "StartFace",
            "EndFace",
            "Relimitation",
        ];
        let mut sections = Vec::new();
        for section in self.record_slots(record, "Sections") {
            let Some(section) = section else {
                return Ok(Read::new(None, OPEN));
            };
            let (curve, closing) = if section.class() == "GSMLoftSection" {
                (
                    self.only(section, "SectionCurve")?,
                    self.only(section, "SectionPoint")?,
                )
            } else {
                (self.itself(section)?, None)
            };
            let Some(curve) = curve else {
                return Ok(Read::new(None, OPEN));
            };
            sections.push(Border {
                curve,
                closing,
                supported: None,
                reversed: None,
            });
        }
        let Some(mut sections) = at_least(2, sections) else {
            return Ok(Read::new(None, OPEN));
        };
        let mut seen = BTreeSet::new();
        let mut guides = Vec::new();
        for guide in self.record_slots(record, "Guides") {
            let Some(guide) = guide else {
                return Ok(Read::new(None, OPEN));
            };
            if seen.insert(guide.entity.entity_id) {
                guides.extend(self.target(guide.entity.entity_id)?);
            }
        }
        let senses = record.properties().integers("SectionOrientations");
        if let Some(senses) = senses.filter(|senses| {
            senses.len() == sections.len() && senses.iter().all(|&sense| matches!(sense, -1 | 1))
        }) {
            for (section, sense) in sections.iter_mut().zip(&senses) {
                section.reversed = Some(*sense < 0);
            }
        }
        let mut extra = Vec::new();
        let coupling = match record.properties().integer("SectionCoupling") {
            Some(number @ 1..=4) => u32::try_from(number).ok(),
            Some(number) => {
                extra.push((
                    "SectionCoupling".to_owned(),
                    OptionValue::Integers(vec![number]),
                ));
                None
            }
            None => None,
        };
        Ok(Read::with_extra(
            Some(Shape::Loft {
                sections,
                guides,
                spine: self.only(record, "Spine")?,
                coupling,
                solid: material(record),
            }),
            OPEN,
            extra,
        ))
    }

    fn blend(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Coupling", "LimitCouplingPoints"];
        let mut sections = Vec::new();
        let mut extra = Vec::new();
        for name in ["StartLimit", "EndLimit"] {
            let Some(limit) = self.select(record, name) else {
                continue;
            };
            let Some(curve) = self.only(limit, "Curve")? else {
                continue;
            };
            let supported = self.supported(
                &record.object.id,
                limit,
                "Continuity",
                "TensionValues",
                &mut extra,
            )?;
            sections.push(Border {
                curve,
                closing: self.only(limit, "Point")?,
                supported,
                reversed: None,
            });
        }
        let Some(sections) = at_least(2, sections) else {
            return Ok(Read::new(None, OPEN));
        };
        Ok(Read::with_extra(
            Some(Shape::Loft {
                sections,
                guides: Vec::new(),
                spine: self.only(record, "Spine")?,
                coupling: None,
                solid: material(record),
            }),
            OPEN,
            extra,
        ))
    }

    fn supported(
        &mut self,
        owner: &str,
        boundary: &NamedRecord<'a>,
        continuity: &str,
        tension: &str,
        extra: &mut Vec<(String, OptionValue)>,
    ) -> Result<Option<Supported>, CodecError> {
        let Some(support) = self.only(boundary, "Support")? else {
            return Ok(None);
        };
        let raw = boundary.properties().integer(continuity);
        let parsed = contact(raw);
        let tension_id = self.parameter(boundary, tension, Domain::PositiveReal)?;
        if parsed.is_none() {
            self.open.continuity_assumed.push(owner.to_owned());
            if let Some(number) = raw {
                match extra.iter_mut().find(|(key, _)| key == continuity) {
                    Some((_, OptionValue::Integers(values))) => values.push(number),
                    _ => extra.push((continuity.to_owned(), OptionValue::Integers(vec![number]))),
                }
            }
            if let Some(id) = &tension_id {
                match extra.iter_mut().find(|(key, _)| key == tension) {
                    Some((_, OptionValue::Values(values))) => {
                        values.push((id.clone(), ScalarKind::Real));
                    }
                    _ => extra.push((
                        tension.to_owned(),
                        OptionValue::Values(vec![(id.clone(), ScalarKind::Real)]),
                    )),
                }
            }
        }
        Ok(Some(Supported {
            support,
            contact: parsed.unwrap_or(Contact::Point),
            tension: tension_id,
        }))
    }

    fn transform(&mut self, record: &NamedRecord<'a>, class: &str) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["ResultType", "Reference"];
        let solid = record.fields().field_of("ToTransfor", RESULT_OUT);
        let element = match solid {
            Some(solid) => self.target(solid)?,
            None => self.only(record, "ToTransfor")?,
        };
        let motion = match class {
            "GSMTranslate" => self.translation(record)?,
            "GSMRotate" => self.rotation(record)?,
            "GSMAxisToAxis" => self
                .pair(record, ["AxisOrigin", "Axis"])?
                .map(|[from, to]| Motion::FrameToFrame { from, to }),
            _ => self.about(record, class)?,
        };
        let Some((element, motion)) = element.zip(motion) else {
            return Ok(Read::new(None, OPEN));
        };
        if matches!(motion, Motion::Rotate { .. }) {
            self.open.senses.push(record.object.id.clone());
        }
        Ok(Read::new(
            Some(Shape::Transform {
                element,
                in_place: solid.is_some(),
                motion,
            }),
            &["ResultType"],
        ))
    }

    pub(super) fn settled_direction(&mut self, direction: &Heading) -> bool {
        use cadmpeg_ir::design::selection::PrincipalEntity::{XAxis, YAxis, ZAxis};
        let is_axis = |entity| matches!(entity, XAxis | YAxis | ZAxis);
        match direction {
            Heading::Vector(_) | Heading::Components { frame: None, .. } => true,
            Heading::Element(target) => match target.selected.as_deref() {
                Some(crate::operation::Selected::Frame { feature, entity }) if is_axis(*entity) => {
                    let entity_id = feature
                        .as_str()
                        .rsplit_once('-')
                        .and_then(|(_, raw)| raw.parse::<u32>().ok())
                        .filter(|id| {
                            crate::native::member_feature_id(self.graph_offset, *id)
                                .ok()
                                .as_ref()
                                == Some(feature)
                        });
                    entity_id
                        .filter(|id| {
                            self.named
                                .record(self.graph, *id)
                                .is_some_and(|r| r.fields().entity("RefAxisSystem").is_none())
                        })
                        .and_then(|id| self.places.of(id))
                        .is_some_and(|position| !position.assumed)
                }
                None => target.principal.is_some_and(is_axis),
                _ => false,
            },
            _ => false,
        }
    }

    fn translation(&self, record: &NamedRecord<'a>) -> Result<Option<Motion>, CodecError> {
        Ok(match record.properties().integer("Type") {
            Some(0) => match self.heading(record, "Direction")? {
                None | Some(Heading::Profile) => None,
                Some(direction) => {
                    self.parameter(record, "Distance", Domain::Length)?
                        .map(|distance| Motion::Translate {
                            direction,
                            distance,
                        })
                }
            },
            Some(1) => self
                .pair(record, ["FirstPoint", "SecondPoint"])?
                .map(|[from, to]| Motion::PointToPoint { from, to }),
            _ => None,
        })
    }

    fn rotation(&self, record: &NamedRecord<'a>) -> Result<Option<Motion>, CodecError> {
        if record.properties().integer("RotationType") != Some(0) {
            return Ok(None);
        }
        Ok(self
            .only(record, "Axis")?
            .zip(self.parameter(record, "Angle", Domain::Angle)?)
            .map(|(axis, angle)| Motion::Rotate { axis, angle }))
    }

    fn element(&mut self, record: &'r NamedRecord<'a>) -> Option<Element> {
        let mut moved = Vec::new();
        let mut at = record;
        let element = loop {
            let entity_id = at.entity.entity_id;
            if let Some(found) = self.elements.get(&entity_id) {
                break *found;
            }
            self.elements.insert(entity_id, None);
            moved.push(entity_id);
            match self.select(at, "ToTransfor") {
                Some(source) => at = source,
                None => break Element::of(at.class()),
            }
        };
        for entity_id in moved {
            self.elements.insert(entity_id, element);
        }
        element
    }

    fn about(
        &mut self,
        record: &NamedRecord<'a>,
        class: &str,
    ) -> Result<Option<Motion>, CodecError> {
        let Some(reference) = self.select(record, "Reference") else {
            return Ok(None);
        };
        let Some((element, target)) = self.element(reference).zip(self.itself(reference)?) else {
            return Ok(None);
        };
        if class == "GSMSymmetry" {
            return Ok(Some(match element {
                Element::Plane => Motion::MirrorPlane(target),
                Element::Line => Motion::MirrorLine(target),
                Element::Point => Motion::MirrorPoint(target),
            }));
        }
        let ratio = self
            .value(record, "Ratio", ScalarKind::Real)?
            .filter(|ratio| ratio.stored != 0.0);
        Ok(ratio.and_then(|Value { id: ratio, .. }| match element {
            Element::Plane => Some(Motion::ScalePlane {
                plane: target,
                ratio,
            }),
            Element::Point => Some(Motion::ScalePoint {
                center: target,
                ratio,
            }),
            Element::Line => None,
        }))
    }

    fn fill(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &[
            "Constraint",
            "ListOfConstraint",
            "Continuity",
            "PlaneOnly",
            "FillCreationType",
            "StFillComponent",
        ];
        let mut edges = Vec::new();
        let mut extra = Vec::new();
        for boundary in self.records(record, "Boundary") {
            let (curve, supported) = if boundary.class() == "GSMFillBoundary" {
                (
                    self.only(boundary, "BoundaryWire")?
                        .or(self.itself(boundary)?),
                    self.supported(
                        &record.object.id,
                        boundary,
                        "BoundaryContinuity",
                        "TensionValues",
                        &mut extra,
                    )?,
                )
            } else {
                (self.itself(boundary)?, None)
            };
            let Some(curve) = curve else {
                return Ok(Read::new(None, OPEN));
            };
            edges.push(Border {
                curve,
                closing: None,
                supported,
                reversed: None,
            });
        }
        Ok(Read::with_extra(
            at_least(1, edges).map(Shape::Patch),
            OPEN,
            extra,
        ))
    }

    fn join(
        &self,
        record: &NamedRecord<'a>,
        elements: &str,
        tolerance: &str,
    ) -> Result<Option<Shape>, CodecError> {
        let Some(elements) = at_least(1, self.targets(record, elements)?) else {
            return Ok(None);
        };
        let tolerance = self.parameter(record, tolerance, Domain::UnsignedLength)?;
        let healed = if record.class() == "GSMHealing" && tolerance.is_some() {
            Some(Healed {
                objective: self.parameter(record, "DevUserG0", Domain::UnsignedLength)?,
                tangency: self.parameter(record, "TangencyAngle", Domain::Angle)?,
                tangency_objective: self.parameter(record, "DevUserG1", Domain::Angle)?,
            })
        } else {
            None
        };
        Ok(Some(Shape::Join {
            elements,
            tolerance,
            simplify: record.properties().flag("Simplify"),
            healed,
        }))
    }

    fn extract(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const COMPLEMENT: &str = "EXTRACTSOLIDE_COMPLEMENTAIRE";
        const FIELD: &str = "ExtractElem";
        let properties = record.properties();
        if properties
            .integer(COMPLEMENT)
            .is_some_and(|complement| complement != 0)
        {
            return Ok(Read::new(None, &[COMPLEMENT, "ExtractType"]));
        }
        let Some(elements) = at_least(1, self.targets(record, FIELD)?) else {
            return Ok(Read::new(None, &["ExtractType"]));
        };
        let spread = properties
            .integer("ExtractType")
            .and_then(|kind| self.propagated(record, FIELD, ("extract-type", kind)));
        let shape = Shape::Extract {
            elements,
            spread,
            inverse: false,
        };
        Ok(Read::new(Some(shape), &[]))
    }

    fn copy(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        spread: Option<Spread>,
        inverse: bool,
    ) -> Result<Option<Shape>, CodecError> {
        let elements = at_least(1, self.targets(record, name)?);
        Ok(elements.map(|elements| Shape::Extract {
            elements,
            spread,
            inverse,
        }))
    }

    fn template(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        let properties = record.properties();
        let texts = |name| properties.texts(name).unwrap_or_default();
        let mut places = BTreeMap::<&str, Vec<&str>>::new();
        for (place, key) in texts("UdfInputsRoleTable")
            .into_iter()
            .filter_map(|place| place.split_once('#'))
        {
            places.entry(key).or_default().push(place);
        }
        let mut names = BTreeSet::new();
        let mut inputs = Vec::new();
        let mut extra = Vec::new();
        let mut unresolved_entities = BTreeSet::new();
        let role_entries = texts("UdfInputsRole");
        let role_pairs = role_entries.chunks_exact(2);
        if let [odd] = role_pairs.remainder() {
            if let Some(text) = NonBlankString::new(*odd) {
                extra.push(("UdfInputsRole".to_owned(), OptionValue::Text(text)));
            }
        }
        for input in role_pairs {
            let &[key, name] = input else {
                continue;
            };
            let Some(key_places) = places.remove(key) else {
                continue;
            };
            let mut agreed = None;
            let mut all_agree = true;
            let mut resolved = Vec::new();
            for place in key_places {
                match self.place(record, place) {
                    Some(id) => {
                        resolved.push(id);
                        match agreed {
                            None => agreed = Some(id),
                            Some(first) if first == id => {}
                            Some(_) => all_agree = false,
                        }
                    }
                    None => all_agree = false,
                }
            }
            if let (true, Some(id)) = (all_agree, agreed) {
                if let Some(target) = self.target(id)? {
                    let name = role(name, &mut names);
                    inputs.push((name, target));
                    continue;
                }
            }
            unresolved_entities.extend(resolved);
        }
        for key_places in places.into_values() {
            unresolved_entities.extend(
                key_places
                    .into_iter()
                    .filter_map(|place| self.place(record, place)),
            );
        }
        let mut unresolved_targets = Vec::new();
        for entity_id in unresolved_entities {
            unresolved_targets.extend(self.target(entity_id)?);
        }
        if !unresolved_targets.is_empty() {
            extra.push((
                "UdfInputsRoleTable".to_owned(),
                OptionValue::Records(unresolved_targets),
            ));
        }
        names.clear();
        let mut parameters = Vec::new();
        let roles = texts("UdfParamRoles");
        for (at, value) in self
            .records(record, "UdfParameters")
            .into_iter()
            .enumerate()
        {
            if let Some(value) = super::value(value)? {
                let name = roles.get(at).and_then(|name| role(name, &mut names));
                parameters.push((name, value.id));
            }
        }
        let name = stated_text(properties, "UdfType").and_then(NonBlankString::new);
        let stated = name.is_some() || !inputs.is_empty() || !parameters.is_empty();
        Ok(Read::with_extra(
            stated.then_some(Shape::Template(Template {
                name,
                inputs,
                parameters,
            })),
            &["UdfComponents", "UdfOutputs", "UdfShapeIn"],
            extra,
        ))
    }

    fn place(&self, record: &NamedRecord<'a>, place: &str) -> Option<u32> {
        let (field, number) = place.rsplit_once('-')?;
        let (component, name) = record.fields().selected_field(field)?;
        let component = self.named.record(self.graph, component)?;
        let selected = component.fields().entities(name);
        match number.parse::<usize>().ok()?.checked_sub(1) {
            Some(at) => selected.get(at).copied(),
            None => match selected {
                [one] => Some(*one),
                _ => None,
            },
        }
    }

    fn boundary(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const FIELD: &str = "Boundary";
        const ENDS: [&str; 2] = ["BoundaryFrom", "BoundaryTo"];
        let Some(elements) = at_least(1, self.targets(record, FIELD)?) else {
            return Ok(Read::new(None, &["TypeExtrapol"]));
        };
        let spread = match record.properties().integer("TypeExtrapol") {
            Some(WHOLE_BORDER) => Some(Spread::Border),
            Some(kind) => self.propagated(record, FIELD, ("boundary-type", kind)),
            None => None,
        };
        if ENDS.iter().any(|end| record.fields().entity(end).is_some()) {
            self.names.limit(&record.object.id);
        }
        let shape = Shape::Extract {
            elements,
            spread,
            inverse: false,
        };
        Ok(Read::new(Some(shape), &ENDS))
    }

    fn propagated(
        &mut self,
        record: &NamedRecord<'a>,
        name: &str,
        (role, kind): (&str, i32),
    ) -> Option<Spread> {
        let mut seeds = self.records(record, name).into_iter().peekable();
        let vertices = seeds.peek().is_some() && seeds.all(|seed| VERTICES.contains(&seed.class()));
        if kind == SINGLE || (vertices && matches!(kind, 1 | 2)) {
            return Some(Spread::Propagated(Propagation::Off));
        }
        let continuity = match kind {
            1 => Continuity::G0,
            2 => Continuity::G1,
            _ => {
                let kind = format!("{role}-{kind}");
                return CodecName::new(&cadmpeg_ir::codec_id!("catia"), &kind)
                    .map(|kind| Spread::Propagated(Propagation::Native(kind)));
            }
        };
        self.open.propagations.push(record.object.id.clone());
        Some(Spread::Propagated(Propagation::Connected {
            continuity: Some(continuity),
            angle: None,
            gap: None,
        }))
    }

    fn extracts(&self, record: &NamedRecord<'a>) -> Result<Option<Shape>, CodecError> {
        let mut elements = Vec::new();
        let mut seen = BTreeSet::new();
        for constraint in self.records(record, "ListOfMultiExtractConstraints") {
            let stated = self.targets(constraint, "MultiExtractConstraint")?;
            elements.extend(
                stated
                    .into_iter()
                    .filter(|element| seen.insert(element.entity_id)),
            );
        }
        Ok(at_least(1, elements).map(|elements| Shape::Extract {
            elements,
            spread: None,
            inverse: false,
        }))
    }

    fn extrapolate(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Support", "SupportGeodesic", "Assemble"];
        let Some(edges) = at_least(1, self.targets(record, "ToExtrapol")?) else {
            return Ok(Read::new(None, OPEN));
        };
        let mut extra = Vec::new();
        let contact = match record.properties().integer("ContinuityType") {
            Some(0) => Some(Contact::Tangent),
            Some(1) => Some(Contact::Curvature),
            Some(number) => {
                extra.push((
                    "ContinuityType".to_owned(),
                    OptionValue::Integers(vec![number]),
                ));
                None
            }
            None => None,
        };
        Ok(Read::with_extra(
            Some(Shape::Extrapolate {
                edges,
                length: self.parameter(record, "Length", Domain::PositiveLength)?,
                contact,
            }),
            OPEN,
            extra,
        ))
    }

    fn signed(length: ParameterId, along: bool) -> Dimension<Length> {
        if along {
            Dimension::Parameter(length)
        } else {
            Dimension::Negated(length)
        }
    }

    fn sheet_offset(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        let distance = self
            .parameter(record, "Length", Domain::Length)?
            .zip(record.properties().flag("Orientation"))
            .map(|(length, along)| Self::signed(length, along));
        let shape = self
            .only(record, "Offset")?
            .map(|surface| Shape::Offset { surface, distance });
        if matches!(&shape, Some(Shape::Offset { distance, .. }) if distance.is_some()) {
            self.side(record);
        }
        Ok(Read::new(shape, &["OffsetType", "TrickyFaces"]))
    }

    fn sheet_split(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Orientation", "OtherSide", "Support", "Intersections"];
        let elements = self.targets(record, "ToCut")?;
        let tools = self.targets(record, "Cutting")?;
        if elements.is_empty() && tools.is_empty() {
            return Ok(Read::new(None, OPEN));
        }
        let sides = record.properties().integers("Orientation");
        let kept = if record.properties().flag("BothSides") == Some(true) {
            Some(KeptPieces::Both)
        } else {
            let mut sides = sides.unwrap_or_default().into_iter();
            sides
                .next()
                .filter(|first| matches!(first, 0 | 1) && sides.all(|side| side == *first))
                .map(|side| KeptPieces::Side { against: side == 0 })
        };
        let settled_plane = matches!(tools.as_slice(), [tool] if self.settled_plane(tool));
        if matches!(kept, Some(KeptPieces::Side { .. })) && !settled_plane {
            self.side(record);
        }
        Ok(Read::new(
            Some(Shape::Split {
                elements,
                tools,
                kept,
            }),
            OPEN,
        ))
    }

    fn trim(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        let mut elements = Vec::<Target>::new();
        let mut seen = BTreeSet::new();
        let mut listed = 0_usize;
        for trimmed in self.record_slots(record, "Trimmed") {
            listed = listed
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("CATIA trim element count overflows usize"))?;
            let Some(trimmed) = trimmed else {
                continue;
            };
            let mut stated = if trimmed.class() == "GSMTrimElement" {
                self.targets(trimmed, "Elements")?
            } else {
                Vec::new()
            };
            if stated.is_empty() {
                stated.extend(self.itself(trimmed)?);
            }
            elements.extend(
                stated
                    .into_iter()
                    .filter(|element| seen.insert(element.entity_id)),
            );
        }
        if elements.is_empty() {
            for name in ["Element1", "Element2"] {
                elements.extend(
                    self.only(record, name)?
                        .filter(|element| seen.insert(element.entity_id)),
                );
            }
        }
        let sides = (listed == elements.len())
            .then(|| trim_sides(record, listed))
            .flatten();
        let shape = at_least(1, elements).map(|elements| Shape::Trim { elements, sides });
        if matches!(&shape, Some(Shape::Trim { sides: Some(_), .. })) {
            self.side(record);
        }
        Ok(Read::new(
            shape,
            &[
                "Mode",
                "OrientationPrevious",
                "OrientationNext",
                "Support",
                "PiecesSupport",
                "SubElementsToRemove",
                "SubElementsToKeep",
            ],
        ))
    }

    fn blend_of_pair(
        &self,
        record: &NamedRecord<'a>,
        names: [&str; 2],
    ) -> Result<Option<Shape>, CodecError> {
        Ok(match self.pair(record, names)? {
            Some(faces) => Some(Shape::Blend {
                faces,
                radius: self.parameter(record, "Radius", Domain::PositiveLength)?,
            }),
            None => None,
        })
    }

    fn sheet_fillet(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        let shape = match self
            .select(record, "TypeObject")
            .filter(|variant| variant.class() == "GSMFilletBiTangent")
        {
            Some(variant) => self.blend_of_pair(variant, ["Element1", "Element2"])?,
            None => None,
        };
        Ok(Read::new(
            shape,
            &[
                "Orientation1",
                "Orientation2",
                "SupportsTrim",
                "RibbonRelimitation",
            ],
        ))
    }

    fn face_fillet(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        Ok(Read::new(
            self.blend_of_pair(record, ["Face1", "Face2"])?,
            &[
                "BitangencyType",
                "ConicMode",
                "TrimSupportMode",
                "BoundariesRelimitationMode",
            ],
        ))
    }

    fn intersection(&self, record: &NamedRecord<'a>) -> Result<Option<Shape>, CodecError> {
        let sides = [
            self.targets(record, "ToIntersect1")?,
            self.targets(record, "ToIntersect2")?,
        ];
        let stated = sides.iter().any(|side| !side.is_empty());
        Ok(stated.then_some(Shape::Wire(Wire::Intersection(sides))))
    }

    fn projection(&self, record: &NamedRecord<'a>) -> Result<Option<Shape>, CodecError> {
        let source = self.targets(record, "ToProject")?;
        let onto = self.targets(record, "Support")?;
        if source.is_empty() && onto.is_empty() {
            return Ok(None);
        }
        let along = self
            .heading(record, "Direction")?
            .filter(|heading| *heading != Heading::Profile);
        Ok(Some(Shape::Wire(Wire::Projection {
            source,
            onto,
            normal: record.properties().flag("Normal") == Some(true),
            along,
        })))
    }

    fn helix(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        let shape = match self.pair(record, ["Direction", "RefPoint"])? {
            Some([axis, start]) => Some(Shape::Wire(Wire::Helix {
                axis,
                start,
                pitch: self.parameter(record, "Pitch", Domain::PositiveLength)?,
                height: self.parameter(record, "Number", Domain::PositiveLength)?,
            })),
            None => None,
        };
        Ok(Read::new(shape, &["Orientation", "InvertDirection"]))
    }

    fn fitted(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &[
            "TangentDirections",
            "CurvatureDirections",
            "SymmetryMode",
            "MaterialLiteral",
        ];
        let closed = match self
            .select(record, "ClosureMode")
            .and_then(NamedRecord::value)
            .map(|closed| closed.value)
        {
            Some(StoredValue::Boolean(closed)) => Some(closed),
            _ => None,
        };
        let mut points = Vec::new();
        for point in self.records(record, "ConstructionPoints") {
            points.extend(self.itself(point)?.map(|point| FitPoint {
                point,
                tangent: None,
                tension: None,
            }));
        }
        let least = if closed == Some(true) { 3 } else { 2 };
        Ok(Read::new(
            at_least(least, points).map(|points| {
                Shape::Wire(Wire::Spline {
                    points,
                    closed,
                    support: None,
                })
            }),
            OPEN,
        ))
    }

    fn spline(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Type"];
        let closed = record.properties().flag("SplineClose");
        let mut points = Vec::new();
        for element in self.records(record, "Elements") {
            let constrained = matches!(element.class(), "GSMCurvePt" | "GSMCurvePtCstCrv");
            let point = if constrained {
                self.only(element, "Pt")?
            } else {
                self.itself(element)?
            };
            let Some(point) = point else {
                return Ok(Read::new(None, OPEN));
            };
            let mut stated = FitPoint {
                point,
                tangent: None,
                tension: None,
            };
            if constrained {
                stated.tangent = match self.only(element, "Curve")? {
                    Some(curve) => Some(Heading::Tangent(curve)),
                    None => self
                        .heading(element, "TgtDir")?
                        .filter(|heading| *heading != Heading::Profile),
                };
                if stated.tangent.is_some() {
                    stated.tension = self.parameter(element, "TgtNorme", Domain::PositiveReal)?;
                }
            }
            points.push(stated);
        }
        let least = if closed == Some(true) { 3 } else { 2 };
        let Some(points) = at_least(least, points) else {
            return Ok(Read::new(None, OPEN));
        };
        Ok(Read::new(
            Some(Shape::Wire(Wire::Spline {
                points,
                closed,
                support: self.only(record, "Support")?,
            })),
            OPEN,
        ))
    }

    fn circle(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Type", "Limits", "Orientation", "Orientation2", "IndexSol"];
        let Some(variant) = self.select(record, "TypeObject") else {
            return Ok(Read::new(None, OPEN));
        };
        let (names, sized): (&[(&str, Relate)], bool) = match variant.class() {
            "GSMCircleCtrRad" => (&[("Center", CircleInput::Center)], true),
            "GSMCircleCtrPt" => (
                &[
                    ("Center", CircleInput::Center),
                    ("RefPoint", CircleInput::RadiusTo),
                ],
                false,
            ),
            "GSMCircle2PointsRad" => (
                &[
                    ("FirstPoint", CircleInput::On),
                    ("SecondPoint", CircleInput::On),
                ],
                true,
            ),
            "GSMCircle3Points" => (
                &[
                    ("Element1", CircleInput::On),
                    ("Element2", CircleInput::On),
                    ("Element3", CircleInput::On),
                ],
                false,
            ),
            "GSMCircleBitangentRad" => (
                &[
                    ("Element1", CircleInput::Tangent),
                    ("Element2", CircleInput::Tangent),
                ],
                true,
            ),
            _ => return Ok(Read::new(None, OPEN)),
        };
        let mut inputs = Vec::new();
        for (name, input) in names {
            let Some(target) = self.only(variant, name)? else {
                return Ok(Read::new(None, OPEN));
            };
            inputs.push(match input(target) {
                CircleInput::Tangent(target) => self.touching(variant, name, target),
                input => input,
            });
        }
        if sized {
            inputs.extend(
                self.parameter(variant, "Radius", Domain::PositiveLength)?
                    .map(CircleInput::Radius),
            );
        }
        inputs.extend(self.circle_support(variant)?);
        Ok(Read::new(Some(Shape::Wire(Wire::Circle(inputs))), OPEN))
    }

    fn touching(&mut self, record: &NamedRecord<'a>, name: &str, target: Target) -> CircleInput {
        let element = self
            .select(record, name)
            .and_then(|element| self.element(element));
        if element == Some(Element::Point) {
            CircleInput::On(target)
        } else {
            CircleInput::Tangent(target)
        }
    }

    fn circle_support(&self, record: &NamedRecord<'a>) -> Result<Option<CircleInput>, CodecError> {
        match self.select(record, "Support") {
            Some(support) if support.class() != DIRECTION => {
                Ok(self.itself(support)?.map(CircleInput::On))
            }
            _ => Ok(None),
        }
    }

    fn corner(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Type", "Direction", "Orientation1", "Orientation2"];
        let mut arc = Vec::new();
        for name in ["Element1", "Element2"] {
            let target = self.only(record, name)?;
            arc.extend(target.map(|target| self.touching(record, name, target)));
        }
        if arc.is_empty() {
            return Ok(Read::new(None, OPEN));
        }
        arc.extend(
            self.parameter(record, "Radius", Domain::PositiveLength)?
                .map(CircleInput::Radius),
        );
        arc.extend(self.circle_support(record)?);
        Ok(Read::new(
            Some(Shape::Wire(Wire::Corner {
                arc,
                trim: record.properties().flag("Trim"),
            })),
            OPEN,
        ))
    }

    fn parallel(&mut self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["Type", "BothSides"];
        let Some([curve, support]) = self.pair(record, ["Offset", "Support"])? else {
            return Ok(Read::new(None, OPEN));
        };
        let offset = self
            .parameter(record, "Length1", Domain::Length)?
            .zip(record.properties().flag("Orientation"))
            .map(|(length, against)| Self::signed(length, !against));
        if offset.is_some() {
            self.side(record);
        }
        Ok(Read::new(
            Some(Shape::Wire(Wire::Parallel {
                curve,
                support,
                offset,
                geodesic: record.properties().flag("Geodesic"),
            })),
            OPEN,
        ))
    }

    fn connection(&self, record: &NamedRecord<'a>) -> Result<Read, CodecError> {
        const OPEN: &[&str] = &["ConnectType", "Orientation1", "Orientation2", "Trim"];
        let properties = record.properties();
        let end = |curve, at, continuity, tension| {
            let Some(curve) = self.only(record, curve)? else {
                return Ok::<_, CodecError>(None);
            };
            Ok(Some(Connected {
                curve,
                at: self.only(record, at)?,
                contact: contact(properties.integer(continuity)),
                tension: self.parameter(record, tension, Domain::PositiveReal)?,
            }))
        };
        let first = end("Curve1", "Point1", "Continuity1", "Tension1")?;
        let second = end("Curve2", "Point2", "Continuity2", "Tension2")?;
        let ends = first.zip(second).filter(|(first, second)| first != second);
        Ok(Read::new(
            ends.map(|(first, second)| Shape::Wire(Wire::Connection(Box::new([first, second])))),
            OPEN,
        ))
    }

    fn smoothed(&self, record: &NamedRecord<'a>) -> Result<Option<Shape>, CodecError> {
        let Some(curve) = self.only(record, "CurveToSmooth")? else {
            return Ok(None);
        };
        Ok(Some(Shape::Wire(Wire::Smoothed {
            curve,
            deviation: self.parameter(record, "MaximumDeviation", Domain::UnsignedLength)?,
            tangency: self.parameter(record, "TangencyThreshold", Domain::Angle)?,
        })))
    }
}

fn role<'n>(name: &'n str, names: &mut BTreeSet<&'n str>) -> Option<NonBlankString> {
    let name = name.trim_matches('`');
    NonBlankString::new(name).filter(|_| names.insert(name))
}

fn keeps_options(class: &str) -> bool {
    match classes::operation(class) {
        Operation::Native { .. } => class.starts_with("GSM") || class.starts_with("St"),
        Operation::Stored | Operation::Curve(Curve::Spiral) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests;
