// SPDX-License-Identifier: Apache-2.0
//! What the direction and the limits of an `EXTRUDE` refer to, and the options
//! of its wall and its draft.
//!
//! `siemens_nx.md` §7.1 "**Operands of an extrude.**" states them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::insert_unique;

use super::{
    is_usual, rule, DatumGap, DatumNames, DatumSections, DatumTarget, NamedTarget, Place, Reader,
};
use crate::om::class_record::past::{read_past, PastUnread};
use crate::om::class_record::{read_prefix, Fields, Link, Record, Value};
use crate::om::edge_picks::FaceName;
use crate::om::feature_constructions::anchored_direction;
use crate::om::field_forms::read_list;
use crate::om::model_objects::{parse_direction_vector, read_model_ref, read_om_scalar, ModelRef};
use crate::om::number_token::{read_index, read_number};
use crate::om::operation_record::OperationPayload;
use crate::om::reference_index::PayloadIndexToken;
use crate::om::sketch_payload_references;

const LABEL: &str = "EXTRUDE";
/// The base of each version object that a rule can hold.
const VERSION: &str = "System::NativeVersioningService";
/// The pairs of a taper and an angle behind the face labels.
const TAPERS: usize = 6;

/// What an operand of an extrude leaves unread.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ExtrudeGap {
    /// What the direction refers to.
    Direction(DatumGap),
    /// The rule of the direction holds an object of this class, and no single
    /// length of it fits.
    Version(String),
    /// The vector of the direction is not the normal that its rule names.
    Contradiction,
    /// The fields behind the direction do not follow the limits.
    BehindDirection,
    /// The parameter object up to its tapers.
    Parameters(DatumGap),
    /// The fields of the Boolean.
    Boolean(DatumGap),
    Until(DatumGap),
    /// An offset from the face that ends the extrude.
    UntilOffset,
    /// How the face that ends the extrude is extended.
    UntilKind,
    /// The side of each offset of a thin wall.
    WallSide,
    Wall(DatumGap),
    /// Where a taper starts.
    TaperStart,
    Taper(DatumGap),
}

impl fmt::Display for ExtrudeGap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Direction(gap) => write!(formatter, "the reference of the direction: {gap}"),
            Self::Version(class) => write!(
                formatter,
                "the reference of the direction: no single length of a {class} fits"
            ),
            Self::Contradiction => {
                formatter.write_str("the direction is not the normal of the sketch that it names")
            }
            Self::BehindDirection => {
                formatter.write_str("the fields behind the direction do not follow the limits")
            }
            Self::Parameters(gap) => write!(formatter, "the limits and the options: {gap}"),
            Self::Boolean(gap) => write!(formatter, "the fields of the Boolean: {gap}"),
            Self::Until(gap) => write!(formatter, "the face at a limit: {gap}"),
            Self::UntilOffset => formatter.write_str("the offset from the face at a limit"),
            Self::UntilKind => formatter.write_str("how the face at a limit is extended"),
            Self::WallSide => formatter.write_str("the sides of a thin wall"),
            Self::Wall(gap) => write!(formatter, "the thin wall: {gap}"),
            Self::TaperStart => formatter.write_str("the start and the sense of a taper"),
            Self::Taper(gap) => write!(formatter, "the taper: {gap}"),
        }
    }
}

/// What gives the direction of an extrude, and whether the direction is against
/// the normal of it. This module gives a sketch by the position of its operation
/// in the list of the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectionSource<F = FaceName, S = usize> {
    /// The vector only.
    Fixed,
    Sketch {
        sketch: S,
        against: bool,
    },
    Face {
        face: F,
        against: bool,
    },
}

/// The expressions of the two offsets of a thin wall from its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThinOffsets {
    pub(crate) start: String,
    pub(crate) end: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExtrudeOperands<T = DatumTarget, F = FaceName, S = usize> {
    pub(crate) direction: Option<DirectionSource<F, S>>,
    /// The rule of the direction holds a version object, which is not read.
    pub(crate) passes_version: bool,
    /// The face at the start limit and the one at the end limit.
    pub(crate) until: [Option<T>; 2],
    pub(crate) wall: Option<ThinOffsets>,
    /// The expression of the angle of a taper.
    pub(crate) taper: Option<String>,
    pub(crate) gaps: Vec<ExtrudeGap>,
}

impl<T, F, S> ExtrudeOperands<T, F, S> {
    const fn new() -> Self {
        Self {
            direction: None,
            passes_version: false,
            until: [None, None],
            wall: None,
            taper: None,
            gaps: Vec::new(),
        }
    }
}

/// The operands with the entities of `N`, and with the sketch `S`.
pub(crate) type NamedOperands<N, S> = ExtrudeOperands<NamedTarget<N>, <N as DatumNames>::Face, S>;

impl ExtrudeOperands {
    /// The operands with the entities that `names` gives. `sketch` gives the
    /// sketch of an operation whose normal, or the opposite of it, is the
    /// direction.
    pub(crate) fn named<N: DatumNames, S>(
        self,
        names: &N,
        sketch: impl FnOnce(usize, bool) -> Result<S, ExtrudeGap>,
    ) -> NamedOperands<N, S> {
        let mut gaps = self.gaps;
        let direction = self.direction.and_then(|direction| {
            let named = match direction {
                DirectionSource::Fixed => Ok(DirectionSource::Fixed),
                DirectionSource::Sketch {
                    sketch: operation,
                    against,
                } => sketch(operation, against)
                    .map(|sketch| DirectionSource::Sketch { sketch, against }),
                DirectionSource::Face { face, against } => names
                    .face(face)
                    .map(|face| DirectionSource::Face { face, against })
                    .ok_or(ExtrudeGap::Direction(DatumGap::Feature)),
            };
            named.map_err(|gap| gaps.push(gap)).ok()
        });
        let until = self.until.map(|target| {
            let named = target?.named(names);
            if named.is_none() {
                gaps.push(ExtrudeGap::Until(DatumGap::Feature));
            }
            named
        });
        ExtrudeOperands {
            passes_version: self.passes_version && direction.is_some(),
            direction,
            until,
            wall: self.wall,
            taper: self.taper,
            gaps,
        }
    }
}

/// What a limit is measured to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Limit {
    Distance,
    All,
    Next,
    Face,
}

/// What the parameter object has in front of its Boolean.
struct Front {
    limits: Vec<Limit>,
    /// The body of each limit through a body.
    through: Vec<Link>,
    /// The first tolerance, which the Boolean repeats.
    tolerance: f64,
    /// The end in the payload.
    end: usize,
}

/// The `model` object of a direction, and whether it holds a version object.
type PastRecord = Rc<(Record, bool)>;

struct Extrudes<'s, 'a> {
    reader: Reader<'s, 'a>,
    /// The operation of each sketch.
    sketches: BTreeMap<Place, Option<usize>>,
    /// Several extrudes can lead to one direction, which is read once.
    directions: RefCell<BTreeMap<Place, Result<PastRecord, ExtrudeGap>>>,
}

/// The operands of each of `operations` that is an `EXTRUDE`. An operation is
/// given by the offset of its header in the section and by its payload.
pub(crate) fn extrude_operands(
    sections: &DatumSections<'_, '_>,
    operations: &[(usize, OperationPayload<'_>)],
) -> Vec<Option<ExtrudeOperands>> {
    let is_extrude = |payload: &OperationPayload<'_>| payload.name() == LABEL;
    if !operations.iter().any(|(_, payload)| is_extrude(payload)) {
        return vec![None; operations.len()];
    }
    let extrudes = Reader::new(sections, operations).map(|reader| {
        let mut sketches = BTreeMap::new();
        for (place, (_, payload)) in operations.iter().enumerate() {
            let object = sketch_payload_references(*payload)
                .and_then(|field| field.into_positioned().last())
                .and_then(|(_, last)| reader.row(last.token.value()));
            if let Some(object) = object {
                insert_unique(&mut sketches, object, place);
            }
        }
        Extrudes {
            reader,
            sketches,
            directions: RefCell::default(),
        }
    });
    operations
        .iter()
        .map(|(header, payload)| {
            is_extrude(payload).then(|| {
                let holder = extrudes.as_ref().and_then(|extrudes| {
                    Some((extrudes, extrudes.reader.objects.containing(*header)?))
                });
                match holder {
                    Some((extrudes, holder)) => extrudes.operands(payload.payload(), holder),
                    None => ExtrudeOperands {
                        gaps: vec![ExtrudeGap::Parameters(DatumGap::Form)],
                        ..ExtrudeOperands::new()
                    },
                }
            })
        })
        .collect()
}

impl<'a> Extrudes<'_, 'a> {
    fn operands(&self, payload: &[u8], holder: usize) -> ExtrudeOperands {
        let mut operands = ExtrudeOperands::new();
        let front = self.parameters(payload, holder, &mut operands);
        let front = match front {
            Ok(front) => Some(front),
            Err(gap) => {
                operands.gaps.push(ExtrudeGap::Parameters(gap));
                None
            }
        };
        let found = anchored_direction(payload, |token| {
            let place = self.reader.row(token.value())?;
            let table = self.reader.sections.models.get(place.0).ok()?.table;
            let (bytes, _) = table.object(place.1)?;
            parse_direction_vector(bytes)?;
            Some(place)
        });
        let Some((place, end)) = found else {
            operands.gaps.push(ExtrudeGap::Direction(DatumGap::Link));
            return operands;
        };
        if let Some(front) = front {
            let boolean = Payload {
                extrudes: self,
                bytes: payload,
                holder,
                at: front.end,
            };
            if let Err(gap) = boolean.boolean(&front, end) {
                operands.gaps.push(ExtrudeGap::Boolean(gap));
            }
            let behind = payload.get(end..).unwrap_or_default();
            if !follows_limits(behind, &front.limits) {
                operands.gaps.push(ExtrudeGap::BehindDirection);
            }
        }
        match self.direction(place) {
            Ok((direction, passes_version, shared)) => {
                operands.direction = Some(direction);
                operands.passes_version = passes_version;
                if shared {
                    operands.gaps.push(ExtrudeGap::Direction(DatumGap::Shared));
                }
            }
            Err(gap) => operands.gaps.push(gap),
        }
        operands
    }

    /// What gives the direction at `place`, whether its rule holds a version
    /// object, and whether its face has the name of several faces.
    fn direction(&self, place: Place) -> Result<(DirectionSource, bool, bool), ExtrudeGap> {
        let (model, _) = place;
        let record = self.direction_record(place)?;
        let (record, passes_version) = record.as_ref();
        let classes = self.reader.classes(model).map_err(ExtrudeGap::Direction)?;
        let fields = record.fields(classes);
        let Some([_, _, held]) = fields.own("DIRR") else {
            return Err(ExtrudeGap::Direction(DatumGap::Form));
        };
        let Some(source) = fields.held(held) else {
            return Ok((DirectionSource::Fixed, false, false));
        };
        let Some([plane, Value::Truth(against)]) = source.own("DIRR_plane_parms") else {
            return Err(ExtrudeGap::Direction(rule(source)));
        };
        let against = *against;
        let plane = Reader::model_link(model, plane).map_err(ExtrudeGap::Direction)?;
        if let Some(sketch) = self.sketches.get(&plane).copied().flatten() {
            let sketch = DirectionSource::Sketch { sketch, against };
            return Ok((sketch, *passes_version, false));
        }
        let face = self.reader.names.faces.get(&plane).copied().flatten();
        let (face, _) = face.ok_or(ExtrudeGap::Direction(DatumGap::Name))?;
        let shared = self.reader.is_shared(&Ok(DatumTarget::Face(face)));
        Ok((
            DirectionSource::Face { face, against },
            *passes_version,
            shared,
        ))
    }

    fn direction_record(&self, place: Place) -> Result<PastRecord, ExtrudeGap> {
        let mut known = self.directions.borrow_mut();
        let record = known.entry(place);
        record
            .or_insert_with(|| self.read_direction(place).map(Rc::new))
            .clone()
    }

    fn read_direction(&self, (model, object): Place) -> Result<(Record, bool), ExtrudeGap> {
        let gap = ExtrudeGap::Direction;
        let section = self.reader.sections.models.get(model).map_err(gap)?;
        let class = section.classes.place("DIRR").ok_or(gap(DatumGap::Form))?;
        let (bytes, _) = section.table.object(object).ok_or(gap(DatumGap::Link))?;
        read_past(section.classes, class, object, bytes, VERSION).map_err(|unread| match unread {
            PastUnread::Object(unread) => gap(unread.into()),
            PastUnread::Length(class) => ExtrudeGap::Version(class.to_owned()),
        })
    }

    /// Reads the parameter object from its start up to its tapers.
    fn parameters(
        &self,
        payload: &[u8],
        holder: usize,
        operands: &mut ExtrudeOperands,
    ) -> Result<Front, DatumGap> {
        // The fields of `UGS::FEATURE_PARMS`, then the three behind the tolerances.
        const FEATURE: [u8; 4] = [0x00, 0x00, 0x01, 0x00];
        const BEHIND_TOLERANCES: [u8; 3] = [0x00, 0x03, 0x00];
        const BEHIND_SECTION: [u8; 3] = [0x01, 0x00, 0x00];
        // The second tolerance as a part of the first one.
        const SECOND: f64 = 0.95;
        const ROUNDING: f64 = 1.0e-9;
        let mut payload = Payload {
            extrudes: self,
            bytes: payload,
            holder,
            at: 0,
        };
        payload.class("MSWP_extrude_parms")?;
        payload.constant(&FEATURE)?;
        let tolerance = payload.real()?;
        let second = payload.real()?;
        let expected = tolerance * SECOND;
        // A number that is not finite is not near either.
        let is_near = (second - expected).abs() <= ROUNDING * expected.abs();
        if !is_near {
            return Err(DatumGap::Variant);
        }
        payload.constant(&BEHIND_TOLERANCES)?;
        let limits = payload.held()?.ok_or(DatumGap::Form)?;
        let classes = self.reader.sections.history_classes;
        let mut through = Vec::new();
        let limits = self.limits(limits.fields(classes), &mut through, operands)?;
        let wall = payload.held()?;
        let thickened = payload.held()?;
        if wall.is_some() || thickened.is_some() {
            let wall = self.wall(wall.as_ref(), thickened.as_ref());
            operands.gaps.push(match wall {
                Ok(_) => ExtrudeGap::WallSide,
                Err(ref gap) => ExtrudeGap::Wall(gap.clone()),
            });
            operands.wall = wall.ok();
        }
        if payload.number()? != 1 {
            return Err(DatumGap::Variant);
        }
        payload.row()?.ok_or(DatumGap::Form)?;
        payload.constant(&BEHIND_SECTION)?;
        let labels = payload.held()?.ok_or(DatumGap::Form)?;
        let labels = labels.fields(classes);
        match labels.own(LABEL) {
            Some([.., Value::Truth(true)]) => {}
            Some(_) => return Err(DatumGap::Variant),
            None => return Err(rule(labels)),
        }
        payload.constant(&[0x00])?;
        for place in 0..TAPERS {
            let taper = payload.held()?;
            let angle = payload.row()?;
            if taper.is_none() && angle.is_none() {
                continue;
            }
            let taper = taper.as_ref().map(|taper| taper.fields(classes));
            match self.taper(taper, angle) {
                // Which taper another place has is not known.
                Ok(angle) if place == 0 && operands.taper.is_none() => {
                    operands.taper = Some(angle);
                    operands.gaps.push(ExtrudeGap::TaperStart);
                }
                Ok(_) => operands.gaps.push(ExtrudeGap::Taper(DatumGap::Variant)),
                Err(gap) => operands.gaps.push(ExtrudeGap::Taper(gap)),
            }
        }
        Ok(Front {
            limits,
            through,
            tolerance,
            end: payload.at,
        })
    }

    /// The expression that a taper names.
    fn taper(&self, taper: Option<Fields<'_, 'a>>, angle: Option<u32>) -> Result<String, DatumGap> {
        let (Some(taper), Some(angle)) = (taper, angle) else {
            return Err(DatumGap::Form);
        };
        if taper.class() != Some("TAPER_SIMPLE_FROM_EDGE") {
            return Err(rule(taper));
        }
        self.expression(&Value::Link(Link::Row(angle)))
    }

    fn expression(&self, link: &Value) -> Result<String, DatumGap> {
        self.reader.expression(self.reader.sections.links, link)
    }

    fn wall(
        &self,
        limits: Option<&Record>,
        thickened: Option<&Record>,
    ) -> Result<ThinOffsets, DatumGap> {
        let classes = self.reader.sections.history_classes;
        let (Some(limits), Some(thickened)) = (limits, thickened) else {
            return Err(DatumGap::Form);
        };
        let thickened = thickened.fields(classes);
        let options = thickened.own("THICKEN").ok_or_else(|| rule(thickened))?;
        if !options.iter().all(is_usual) {
            return Err(DatumGap::Variant);
        }
        let limits = limits.fields(classes);
        let Some([Value::List(sides)]) = limits.own("LIMITS_NON_SYMMETRIC") else {
            return Err(rule(limits));
        };
        let [start, end] = sides.as_slice() else {
            return Err(DatumGap::Form);
        };
        let offset = |side, start| {
            let side = limits.held(side).ok_or(DatumGap::Form)?;
            if kind(side, start)? != Limit::Distance {
                return Err(rule(side));
            }
            match side.own("SNAP_TO_distance") {
                Some([distance, _]) => self.expression(distance),
                _ => Err(DatumGap::Form),
            }
        };
        Ok(ThinOffsets {
            start: offset(start, true)?,
            end: offset(end, false)?,
        })
    }

    fn limits(
        &self,
        limits: Fields<'_, 'a>,
        through: &mut Vec<Link>,
        operands: &mut ExtrudeOperands,
    ) -> Result<Vec<Limit>, DatumGap> {
        let sides = match (
            limits.own("LIMITS_NON_SYMMETRIC"),
            limits.own("LIMITS_SYMMETRIC"),
        ) {
            (Some([Value::List(sides)]), None) => sides.as_slice(),
            (None, Some(side)) => side,
            _ => return Err(rule(limits)),
        };
        let mut kinds = Vec::new();
        for (place, side) in sides.iter().enumerate() {
            let side = limits.held(side).ok_or(DatumGap::Form)?;
            let kind = kind(side, place == 0)?;
            match kind {
                Limit::Distance => {}
                Limit::All | Limit::Next => {
                    let Some([Value::Link(Link::Null), Value::Link(body)]) =
                        side.own("SNAP_TO_thru")
                    else {
                        return Err(DatumGap::Variant);
                    };
                    through.push(*body);
                }
                Limit::Face => {
                    let Some([held, offset, face]) = side.own("SNAP_TO_selected") else {
                        return Err(DatumGap::Form);
                    };
                    let target = if is_usual(held) {
                        self.reader.referenced_plane(face)
                    } else {
                        Err(DatumGap::Variant)
                    };
                    operands.gaps.push(ExtrudeGap::UntilKind);
                    if !is_usual(offset) {
                        operands.gaps.push(ExtrudeGap::UntilOffset);
                    }
                    match target {
                        Ok((target, numbered)) => {
                            let target = Ok(target);
                            if numbered || self.reader.is_shared(&target) {
                                let shared = ExtrudeGap::Until(DatumGap::Shared);
                                operands.gaps.push(shared);
                            }
                            if let Some(until) = operands.until.get_mut(place) {
                                *until = target.ok();
                            }
                        }
                        Err(gap) => operands.gaps.push(ExtrudeGap::Until(gap)),
                    }
                }
            }
            kinds.push(kind);
        }
        Ok(kinds)
    }
}

/// The kind of a limit, which states whether it is the one at the start.
fn kind(side: Fields<'_, '_>, start: bool) -> Result<Limit, DatumGap> {
    let Some([Value::Number(first), Value::Number(second), Value::Number(option), stated]) =
        side.own("SNAP_TO")
    else {
        return Err(rule(side));
    };
    if *stated != Value::Truth(start) {
        return Err(DatumGap::Form);
    }
    match (side.class(), first, second, option) {
        (Some("SNAP_TO_distance"), 0, 0, 0) => match side.own("SNAP_TO_distance") {
            Some([_, last]) if is_usual(last) => Ok(Limit::Distance),
            _ => Err(DatumGap::Variant),
        },
        (Some("SNAP_TO_thru_all"), 0, 0, 0) => Ok(Limit::All),
        (Some("SNAP_TO_thru_next"), 0, 9, 0) => Ok(Limit::Next),
        (Some("SNAP_TO_selected"), 0, 5, 0 | 1) => Ok(Limit::Face),
        (
            Some(
                "SNAP_TO_distance" | "SNAP_TO_thru_all" | "SNAP_TO_thru_next" | "SNAP_TO_selected",
            ),
            ..,
        ) => Err(DatumGap::Variant),
        _ => Err(rule(side)),
    }
}

/// Whether the fields behind the direction have the values that go with `limits`.
/// One form of the class has one field there. The other one has three: two that
/// follow the kinds of the limits, and a third one that is 0, 1, or 2. Then
/// follow nine null links.
fn follows_limits(behind: &[u8], limits: &[Limit]) -> bool {
    const NULLS: [u8; 9] = [0xff; 9];
    let kinds = match limits {
        [Limit::Distance, Limit::Next | Limit::Face] => Some([0x01, 0x03]),
        [Limit::All, Limit::Next] => Some([0x03, 0x02]),
        [Limit::Face, Limit::Face] => Some([0x02, 0x02]),
        [Limit::Distance]
        | [Limit::Distance | Limit::All, Limit::Distance | Limit::All]
        | [Limit::Next, Limit::Distance] => Some([0x01, 0x01]),
        // The values of other limits are not known.
        _ => None,
    };
    let links = match behind {
        [0x01, links @ ..] if links.starts_with(&NULLS) => links,
        [first, second, 0x00..=0x02, links @ ..] if Some([*first, *second]) == kinds => links,
        _ => return false,
    };
    links.starts_with(&NULLS)
}

/// The parameter object of an extrude, from `at` on.
struct Payload<'p, 's, 'a> {
    extrudes: &'p Extrudes<'s, 'a>,
    bytes: &'p [u8],
    /// The object that has the payload.
    holder: usize,
    at: usize,
}

impl Payload<'_, '_, '_> {
    fn class(&mut self, name: &str) -> Result<(), DatumGap> {
        let classes = self.extrudes.reader.sections.history_classes;
        let class = read_index(self.bytes, &mut self.at).and_then(|class| classes.name(class));
        let class = class.ok_or(DatumGap::Form)?;
        if class.strip_prefix("UGS::") == Some(name) {
            Ok(())
        } else {
            Err(DatumGap::Rule(class.to_owned()))
        }
    }

    fn constant(&mut self, expected: &[u8]) -> Result<(), DatumGap> {
        let bytes = take_at(self.bytes, &mut self.at, expected.len()).ok_or(DatumGap::Form)?;
        if bytes == expected {
            Ok(())
        } else {
            Err(DatumGap::Variant)
        }
    }

    fn real(&mut self) -> Result<f64, DatumGap> {
        read_om_scalar(self.bytes, &mut self.at).ok_or(DatumGap::Form)
    }

    fn number(&mut self) -> Result<i64, DatumGap> {
        read_number(self.bytes, &mut self.at).ok_or(DatumGap::Form)
    }

    /// Reads the Boolean component from its start up to `end`, the end of the
    /// link of the direction. What the Boolean does, and its targets, are read
    /// elsewhere. This checks that the other fields say nothing else.
    fn boolean(mut self, front: &Front, end: usize) -> Result<(), DatumGap> {
        const HEAD: [u8; 3] = [0x03, 0x00, 0x00];
        /// The largest number of 32 bits, and the number 0.
        const LARGEST: [u8; 6] = [0xe0, 0x7f, 0xff, 0xff, 0xff, 0x01];
        const BEHIND_TARGETS: [u8; 13] = [
            0x00, 0x00, 0x00, 0xff, 0xff, 0x00, 0xff, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00,
        ];
        const MODES: std::ops::RangeInclusive<u8> = 0x01..=0x04;
        const BEHIND_MODE: [u8; 5] = [0x01, 0x00, 0x00, 0x01, 0x00];
        const DIRECTION: [u8; 3] = [0xa0, 0x3c, 0x01];
        self.class("ModlUtils::BooleanComponent")?;
        if self.real()?.to_bits() != front.tolerance.to_bits() {
            return Err(DatumGap::Variant);
        }
        self.constant(&HEAD)?;
        // Newer forms of the class have one field more here.
        self.zeros(1)?;
        self.constant(&LARGEST)?;
        let combines = self.truth()?;
        let targets = read_list(self.bytes, &mut self.at).ok_or(DatumGap::Form)?;
        let mut target = None;
        for _ in 0..targets {
            let body = read_model_ref(self.bytes, &mut self.at, self.holder);
            target = Some(match body.ok_or(DatumGap::Form)? {
                ModelRef::Null => Link::Null,
                ModelRef::Index(body) => Link::Object(body),
            });
        }
        let has_target = target.is_some();
        // A limit through a body names the one target.
        let is_target = |body: &Link| targets == 1 && target == Some(*body);
        if !front.through.iter().all(is_target) {
            return Err(DatumGap::Variant);
        }
        self.constant(&BEHIND_TARGETS)?;
        if !MODES.contains(&self.byte()?) {
            return Err(DatumGap::Variant);
        }
        self.constant(&BEHIND_MODE)?;
        // All extrudes of a part have the same value.
        self.truth()?;
        self.constant(&[0x01, 0x00])?;
        // In some parts, the truth in front of the targets states this too.
        if self.truth()? != has_target || (combines && !has_target) {
            return Err(DatumGap::Variant);
        }
        // Newer forms of the class have up to three fields more here. The last
        // zero can also be that of a field that holds no object.
        self.zeros(4)?;
        if self.bytes.get(self.at) != DIRECTION.first() {
            self.held_options()?;
        }
        self.constant(&DIRECTION)?;
        self.row()?.ok_or(DatumGap::Form)?;
        if self.at == end {
            Ok(())
        } else {
            Err(DatumGap::Form)
        }
    }

    /// Reads the options that the Boolean holds. All extrudes of a part have the
    /// same ones.
    fn held_options(&mut self) -> Result<(), DatumGap> {
        /// 0.2 mm in the unit of the part, as it is rounded there.
        const FIRST: [f64; 2] = [0.2, 0.0079];
        const SECOND: [f64; 2] = [5.0, 20.0];
        const BEHIND: [u8; 8] = [0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00];
        const ROUNDING: f64 = 1.0e-9;
        self.class("ModlUtils::CurvyToPSMOptionData")?;
        for expected in [FIRST, SECOND] {
            let value = self.real()?;
            let mut near = expected.iter();
            if !near.any(|expected| (value - expected).abs() <= ROUNDING) {
                return Err(DatumGap::Variant);
            }
        }
        self.constant(&BEHIND)
    }

    fn byte(&mut self) -> Result<u8, DatumGap> {
        let byte = take_at(self.bytes, &mut self.at, 1).and_then(<[u8]>::first);
        byte.copied().ok_or(DatumGap::Form)
    }

    fn truth(&mut self) -> Result<bool, DatumGap> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DatumGap::Form),
        }
    }

    /// Passes up to `most` bytes that are 0.
    fn zeros(&mut self, most: usize) -> Result<(), DatumGap> {
        let rest = self.bytes.get(self.at..).ok_or(DatumGap::Form)?;
        let zeros = rest.iter().take(most).take_while(|byte| **byte == 0);
        self.at = self.at.checked_add(zeros.count()).ok_or(DatumGap::Form)?;
        Ok(())
    }

    /// A link row, or a null link.
    fn row(&mut self) -> Result<Option<u32>, DatumGap> {
        const NULL: u8 = 0xff;
        let bytes = self.bytes.get(self.at..).ok_or(DatumGap::Form)?;
        let (row, length) = if bytes.first() == Some(&NULL) {
            (None, 1)
        } else {
            let token = PayloadIndexToken::read(bytes).ok_or(DatumGap::Form)?;
            (Some(token.value()), token.raw().len())
        };
        self.at = self.at.checked_add(length).ok_or(DatumGap::Form)?;
        Ok(row)
    }

    /// The object that the next field holds.
    fn held(&mut self) -> Result<Option<Record>, DatumGap> {
        const NONE: u8 = 0;
        let classes = self.extrudes.reader.sections.history_classes;
        if self.bytes.get(self.at) == Some(&NONE) {
            self.at = self.at.checked_add(1).ok_or(DatumGap::Form)?;
            return Ok(None);
        }
        let class = read_index(self.bytes, &mut self.at).ok_or(DatumGap::Form)?;
        classes.name(class).ok_or(DatumGap::Form)?;
        let bytes = self.bytes.get(self.at..).ok_or(DatumGap::Form)?;
        let (record, length) = read_prefix(classes, class, self.holder, bytes)?;
        self.at = self.at.checked_add(length).ok_or(DatumGap::Form)?;
        Ok(Some(record))
    }
}

#[cfg(test)]
mod tests;
