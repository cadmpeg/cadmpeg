// SPDX-License-Identifier: Apache-2.0
//! Rectangular sketch patterns of one direction
//! ([spec §12](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#12-sketches)).
//!
//! A pattern record lists its instances, the seed first, and the sketch
//! members of each instance. Its anchor is a sketch entity with the polygon
//! grammar that names the direction line and the pattern. The pattern is
//! transferred when the members of each instance are the seed members moved
//! by the instance index times the stored spacing along the line.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ParameterId, SketchId};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::shared::Spacing;
use cadmpeg_ir::design::ops::sketch::{
    Operand, Planar, PlanarCurve, SketchPattern, SketchPatternAxis, SketchPatternDirection,
    SketchPatternInstance, SketchPatternLayout, SketchRelation,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::same_circle;
use cadmpeg_ir::scalar::FiniteReal;

use super::read::ReadEntity;
use super::{
    reference_pair_map, PmDcReferencePairMap, PmDcSketchConstraint, PmDcSketchConstraintKind,
    PmDcSketchEntity, PmDcSketchEntityKind, SketchInventory,
};
use crate::pmdc::{reference_list, state_content_header, PmDcReference};
use crate::reader::Cursor;
use crate::record_identity::{Located, RecordPayload};
use crate::units::MM_PER_CM;

pub(crate) const TYPE: [u8; 16] = [
    0x63, 0x7d, 0xc9, 0x72, 0x64, 0x4f, 0x10, 0xae, 0x9b, 0xfa, 0x39, 0x8b, 0xe8, 0x61, 0xdd, 0x47,
];
use crate::units::EPS_POINT_MM;

/// A rectangular pattern whose second direction is absent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchPatternPayload {
    members: PmDcReferencePairMap,
    sketch: PmDcReference,
    /// The instances in index order. The first is the seed.
    instances: Vec<PmDcReference>,
    line: PmDcReference,
    against_line: bool,
    spacing_parameter: PmDcReference,
    anchor: PmDcReference,
    spacing_cm: FiniteReal,
}

impl RecordPayload for SketchPatternPayload {
    const KIND: &'static str = "sketch-pattern";
}

pub(crate) type PmDcSketchPattern = Located<SketchPatternPayload>;

pub(super) fn parse(source: View<'_>, version: u8) -> Result<SketchPatternPayload, CodecError> {
    let unread = |field: &str| {
        CodecError::NotImplemented(format!("Inventor sketch pattern has an unread {field}"))
    };
    let mut cursor = Cursor::new(source);
    state_content_header(&mut cursor, version)?;
    if cursor.i32("sketch pattern state")? != -1 {
        return Err(unread("state"));
    }
    let members = reference_pair_map(&mut cursor)?;
    let sketch = cursor.reference("sketch pattern sketch reference")?;
    if !reference_list(&mut cursor, 2, "sketch pattern list")?
        .references()
        .is_empty()
    {
        return Err(unread("list"));
    }
    if cursor.array::<3>("sketch pattern flags")? != [0, 0, 1]
        || cursor.u32("sketch pattern value")? != 1
    {
        return Err(unread("control value"));
    }
    let count = cursor.count("sketch pattern instance count", 65_536)?;
    let instances = (0..count)
        .map(|_| cursor.reference("sketch pattern instance reference"))
        .collect::<Result<Vec<_>, _>>()?;
    let line = cursor.reference("sketch pattern direction reference")?;
    if cursor
        .reference("sketch pattern second direction reference")?
        .index()
        != 0
    {
        return Err(unread("second direction"));
    }
    let senses = [
        cursor.i32("sketch pattern sense")?,
        cursor.i32("sketch pattern second sense")?,
    ];
    let spacing_parameter = cursor.reference("sketch pattern spacing reference")?;
    cursor.reference("sketch pattern second spacing reference")?;
    let anchor = cursor.reference("sketch pattern anchor reference")?;
    let state = cursor.array::<6>("sketch pattern direction state")?;
    let against_line = match (senses, state) {
        ([1, 1], [0, 0, 0, 0, 0, 0]) => false,
        ([-1, 1], [0, 0, 0, 0, 1, 0]) => true,
        _ => return Err(unread("direction sense")),
    };
    cursor.reference("sketch pattern count reference")?;
    cursor.reference("sketch pattern second count reference")?;
    let spacing_cm = cursor.f64("sketch pattern spacing")?;
    cursor.f64("sketch pattern second spacing")?;
    cursor.finish("sketch pattern")?;
    Ok(SketchPatternPayload {
        members,
        sketch,
        instances,
        line,
        against_line,
        spacing_parameter,
        anchor,
        spacing_cm,
    })
}

type Raw<'a> = HashMap<(&'a str, u32), Option<&'a PmDcSketchEntity>>;
type Reads<'a> = HashMap<(&'a str, u32), &'a ReadEntity>;

/// A pattern whose stored geometry agrees with its stored spacing.
pub(super) struct TransferredPattern<'a> {
    pub(super) anchor: &'a PmDcSketchEntity,
    /// The relations that pair a member with its copy. The pattern states them.
    pub(super) relations: Vec<&'a PmDcSketchConstraint>,
    pub(super) sketch: SketchId,
    pub(super) relation: SketchRelation<Planar>,
}

pub(super) fn transfer<'a>(
    inventory: &'a SketchInventory,
    raw: &Raw<'a>,
    entities: &Reads<'_>,
    parameter: impl Fn(&str, PmDcReference) -> Option<(ParameterId, FiniteReal)>,
) -> Vec<TransferredPattern<'a>> {
    let mut relations = HashMap::<_, Vec<_>>::new();
    for constraint in &inventory.constraints {
        if let PmDcSketchConstraintKind::PolygonRelation { polygon, .. } = constraint.kind {
            for anchor in polygon.iter().collect::<HashSet<_>>() {
                relations
                    .entry((constraint.identity.segment_token.as_str(), *anchor))
                    .or_default()
                    .push(constraint);
            }
        }
    }
    inventory
        .patterns
        .iter()
        .filter_map(|pattern| {
            let token = pattern.identity.segment_token.as_str();
            let relations = relations.remove(&(token, pattern.anchor))?;
            transfer_one(pattern, relations, raw, entities, &parameter)
        })
        .collect()
}

fn transfer_one<'a>(
    pattern: &PmDcSketchPattern,
    relations: Vec<&'a PmDcSketchConstraint>,
    raw: &Raw<'a>,
    entities: &Reads<'_>,
    parameter: &impl Fn(&str, PmDcReference) -> Option<(ParameterId, FiniteReal)>,
) -> Option<TransferredPattern<'a>> {
    let token = pattern.identity.segment_token.as_str();
    let raw = |reference: PmDcReference| *raw.get(&(token, reference.record_ordinal()?))?;
    let read = |reference: PmDcReference| {
        (raw(reference)?.sketch == pattern.sketch)
            .then(|| entities.get(&(token, reference.record_ordinal()?)).copied())?
    };
    let names_pattern = |value: u32| {
        let named = PmDcReference::from_packed(value);
        named.qualified() && named.record_ordinal() == Some(pattern.identity.record_ordinal)
    };
    let anchor = raw(pattern.anchor)?;
    let PmDcSketchEntityKind::Polygon { reference, value } = anchor.kind else {
        return None;
    };
    if reference != pattern.line || !names_pattern(value) || anchor.sketch != pattern.sketch {
        return None;
    }
    let line = read(pattern.line)?;
    let (reversed, unit) = direction(pattern, raw(pattern.line)?, line)?;
    let (spacing_parameter, spacing) = parameter(token, pattern.spacing_parameter)?;
    let spacing_mm = pattern.spacing_cm.get() * MM_PER_CM;
    if spacing_mm <= EPS_POINT_MM || (spacing.get() - spacing_mm).abs() > EPS_POINT_MM {
        return None;
    }

    let mut sources = HashMap::new();
    for constraint in &relations {
        let PmDcSketchConstraintKind::PolygonRelation {
            first,
            second,
            reference,
            polygon,
            values: [control, named],
        } = constraint.kind
        else {
            return None;
        };
        if polygon != [pattern.anchor; 2]
            || reference != pattern.line
            || control != 1
            || !names_pattern(named)
            || sources.insert(first, second).is_some()
        {
            return None;
        }
    }
    let mut members = HashMap::<_, Vec<_>>::new();
    let mut distinct = HashSet::new();
    for (member, instance) in pattern.members.entries() {
        if !distinct.insert(*member) {
            return None;
        }
        members.entry(*instance).or_default().push(*member);
    }
    let (seed, copies) = pattern.instances.split_first()?;
    let seeds = members.remove(seed)?;
    let mut placed = vec![seeds.clone()];
    for (instance, index) in copies.iter().zip(1_u32..) {
        let mut copy_of = members
            .remove(instance)?
            .into_iter()
            .map(|member| Some((sources.remove(&member)?, member)))
            .collect::<Option<HashMap<_, _>>>()?;
        let by = unit.map(|axis| axis * spacing_mm * f64::from(index));
        let copy = placed
            .last()?
            .iter()
            .zip(&seeds)
            .map(|(source, seed)| {
                let member = copy_of.remove(source)?;
                moved(read(*seed)?, read(member)?, by).then_some(member)
            })
            .collect::<Option<Vec<_>>>()?;
        if !copy_of.is_empty() {
            return None;
        }
        placed.push(copy);
    }
    if copies.is_empty() || !members.is_empty() || !sources.is_empty() {
        return None;
    }

    let ids = |members: &[PmDcReference]| {
        members
            .iter()
            .map(|member| Some(read(*member)?.id.clone()))
            .collect::<Option<Vec<_>>>()
    };
    Some(TransferredPattern {
        anchor,
        relations,
        sketch: line.sketch.clone(),
        relation: SketchRelation::Pattern(Box::new(SketchPattern {
            seeds: ids(&seeds)?,
            instances: placed[1..]
                .iter()
                .zip(1..)
                .map(|(members, index)| {
                    Some(SketchPatternInstance {
                        entities: ids(members)?,
                        ..SketchPatternInstance::new(InstanceIndex(vec![index]))
                    })
                })
                .collect::<Option<Vec<_>>>()?,
            ..SketchPattern::new(SketchPatternLayout::Linear {
                directions: vec![SketchPatternAxis {
                    direction: Some(SketchPatternDirection::Along {
                        line: Operand::Entity(line.id.clone()),
                        reversed: Some(reversed),
                    }),
                    ..SketchPatternAxis::new(Spacing::Pitch {
                        count: Some(Dimension::Literal(u32::try_from(placed.len()).ok()?)),
                        pitch: Some(Dimension::Parameter(spacing_parameter)),
                    })
                }],
            })
        })),
    })
}

/// Whether the pattern runs against the line from its start to its end, and
/// the unit vector of the pattern.
fn direction(
    pattern: &SketchPatternPayload,
    raw: &PmDcSketchEntity,
    line: &ReadEntity,
) -> Option<(bool, [f64; 2])> {
    let (PmDcSketchEntityKind::Line { direction, .. }, Some(PlanarCurve::Line { start, end })) =
        (&raw.kind, &line.curve.planar)
    else {
        return None;
    };
    let unit = |[u, v]: [f64; 2]| {
        let norm = u.hypot(v);
        (norm > 0.0).then(|| [u / norm, v / norm])
    };
    let stored = unit(direction.map(FiniteReal::get))?;
    let along = unit([end.u - start.u, end.v - start.v])?;
    let cosine = stored[0].mul_add(along[0], stored[1] * along[1]);
    let reversed = (cosine < 0.0) != pattern.against_line;
    let sign = if reversed { -1.0 } else { 1.0 };
    Some((reversed, along.map(|axis| axis * sign)))
}

fn moved(seed: &ReadEntity, copy: &ReadEntity, by: [f64; 2]) -> bool {
    let near = |from: [f64; 2], to: [f64; 2]| {
        (from[0] + by[0] - to[0]).hypot(from[1] + by[1] - to[1]) <= EPS_POINT_MM
    };
    let (Some(seed), Some(copy)) = (&seed.curve.planar, &copy.curve.planar) else {
        return false;
    };
    let ends = match (seed.ends(), copy.ends()) {
        (Some(from), Some(to)) => from
            .iter()
            .zip(&to)
            .all(|(from, to)| near([from.u, from.v], [to.u, to.v])),
        (None, None) => true,
        _ => false,
    };
    ends && match (seed, copy) {
        (PlanarCurve::Point(from), PlanarCurve::Point(to)) => near([from.u, from.v], [to.u, to.v]),
        (PlanarCurve::Line { .. }, PlanarCurve::Line { .. }) => true,
        (
            PlanarCurve::Circle {
                center: from,
                radius: from_radius,
            },
            PlanarCurve::Circle {
                center: to,
                radius: to_radius,
            },
        )
        | (
            PlanarCurve::Arc {
                center: from,
                radius: from_radius,
                ..
            },
            PlanarCurve::Arc {
                center: to,
                radius: to_radius,
                ..
            },
        ) => {
            let from = Point2::new(from.u + by[0], from.v + by[1]);
            same_circle(
                (from, from_radius.get()),
                (to.get(), to_radius.get()),
                EPS_POINT_MM,
            )
        }
        _ => false,
    }
}
