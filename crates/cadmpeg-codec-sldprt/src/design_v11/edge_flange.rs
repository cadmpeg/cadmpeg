// SPDX-License-Identifier: Apache-2.0
//! The edge flange that grows from one edge of the sheet a base flange made
//! (§6.6), typed as a `Flange`.
//!
//! The flange's height is its bend child's `D7`, measured from the datum the
//! bend block states; its angle is the child's `D4`; its bend radius is the
//! child's `D1`, or the rule's where the child holds none. Its edge is the
//! edge of the base sheet that holds the pick point the edge record stores,
//! with the two stored face points on the two faces beside it; the base
//! sheet is the prism of the wall's profile. The flange stays native unless
//! the edge is the one such edge, no feature that changes the sheet lies
//! between the wall and the flange, and the final B-rep holds the flange's
//! two bend faces over the whole edge, or over a part of it as wide as the
//! rectangle of the flange's outline sketch.

use cadmpeg_ir::math::array::cross;
use std::collections::HashMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendPosition, BendSpec, Flange, FlangeHeight, FlangeWidth, HeightDatum, NormalSide, RadiusSide,
    SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::ops::sketch::{Planar, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue as DesignValue};
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks, Witness};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

pub(super) use self::sheet::Brep;
use self::sheet::{Sheet, Vec3};
use super::parameters::Entries;
use super::sheet_metal::{native_position, restate_native};
use super::sketch::{pick, selection};
use super::swept::Context;
use super::typed::{counted_note, listed};
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::edge_flanges::{Datum, EdgeFlange, Position};
use crate::resolved_features::template_dimensions::TemplateDimensions;

mod sheet;

/// The millimetres in a metre.
const MM_PER_M: f64 = 1000.0;
/// The widest angle, in radians, of a flange.
const ANGLE_CEILING: f64 = std::f64::consts::PI;

/// The native kinds of features that make no geometry between a base flange
/// and an edge flange: the template's sheet-metal records, the flat pattern's
/// bookkeeping and the cut list.
const NEUTRAL_KINDS: [&str; 9] = [
    "sldprt:Sheet-Metal",
    "sldprt:Flat-Pattern",
    "sldprt:Sketch Transformation",
    "sldprt:Cut-List-Item",
    "sldprt:Quantity",
    "sldprt:Blech",
    "sldprt:Abwicklung",
    "sldprt:Skizzen-Transformation",
    "sldprt:Zuschnittslistenelement",
];

/// What typing the edge flanges states.
#[derive(Default)]
pub(super) struct EdgeFlanges {
    pub(super) notes: Vec<LossNote>,
    /// The edge flanges left native, with the reason.
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
}

/// The history record of each feature, by native reference, with its object
/// identifier.
fn sources(context_histories: &[crate::records::FeatureHistory]) -> HashMap<&str, u32> {
    context_histories
        .iter()
        .flat_map(|history| &history.features)
        .filter_map(|feature| Some((feature.id.as_str(), feature.source_value()?)))
        .collect()
}

/// The feature of the base flange that precedes `flange` in creation order:
/// the regeneration order lists it first.
fn producer(
    features: &[Feature],
    flange: &EdgeFlange,
    bases: &[BaseFlange],
    sources: &HashMap<&str, u32>,
) -> Option<FeatureId> {
    let source = flange.source?;
    let base = bases
        .iter()
        .filter_map(|base| Some((sources.get(base.feature.as_str()).copied()?, base)))
        .filter(|(base_source, _)| *base_source < source)
        .max_by_key(|(base_source, _)| *base_source)
        .map(|(_, base)| base)?;
    features
        .iter()
        .find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(base.feature.as_str())
        })
        .map(|feature| feature.id.clone())
}

/// The typed flange of one native edge flange.
struct Built {
    flange: Flange,
}

/// Name, for each native edge flange, the base flange that precedes it in
/// creation order, so that the regeneration order lists the base flange
/// first.
pub(super) fn name(
    features: &[Feature],
    context: &Context<'_>,
    flanges: &[EdgeFlange],
    bases: &[BaseFlange],
) {
    let sources = sources(context.read.histories);
    for flange in flanges {
        let Some(consumer) = features.iter().find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(flange.feature.as_str())
        }) else {
            continue;
        };
        if let Some(producer) = producer(features, flange, bases, &sources) {
            if producer != consumer.id {
                context.name(&producer, &consumer.id);
            }
        }
    }
}

/// What the projection reads besides the timeline and the final B-rep.
pub(super) struct Inputs<'a> {
    pub(super) edge_flanges: &'a [EdgeFlange],
    /// The sheet-metal rules of the templates.
    pub(super) rules: &'a [SheetMetalRule],
    /// The dimensions the templates state.
    pub(super) templates: &'a [TemplateDimensions],
    /// The design parameters, whose values and kinds the dimensions of a
    /// flange state.
    pub(super) parameters: &'a [DesignParameter],
    pub(super) histories: &'a [crate::records::FeatureHistory],
    pub(super) entries: &'a Entries<'a>,
    /// The entities of the sketches the design states.
    pub(super) entities: &'a [SketchEntity<Planar>],
    /// What the decoder read of the sketches.
    pub(super) stated: &'a DesignRead,
}

/// Type each native edge flange of `features` whose edge, height, angle and
/// bend the object stream and the final B-rep state.
pub(super) fn project(
    features: &mut [Feature],
    brep: &Brep<'_>,
    inputs: &Inputs<'_>,
) -> EdgeFlanges {
    let mut out = EdgeFlanges::default();
    for flange in inputs.edge_flanges {
        let Some(at) = native_position(features, &flange.feature) else {
            continue;
        };
        match build(features, at, brep, flange, inputs) {
            Ok(built) => {
                out.notes
                    .push(SldprtLossCode::DesignSheetFlangeReliefUnread.note(format!(
                        "{}: flange relief settings remain unread in the native record",
                        features[at].id
                    )));
                if let Some(FlangeWidth::FromEnds { .. }) = &built.flange.width {
                    out.notes
                        .push(SldprtLossCode::DesignSheetFlangeExtentAssumed.note(format!(
                            "{}: the stored extent option of the flange along its edge is not \
                             read; its distances from the two ends of the edge are those of its \
                             bend in the final body",
                            features[at].id
                        )));
                }
                features[at].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                restate_native(
                    &mut features[at].definition.operation,
                    SheetMetalKind::Flange(built.flange),
                );
            }
            Err(reason) => out.unprojected.push((features[at].id.clone(), reason)),
        }
    }
    out
}

/// The value of the design parameter `id` when its kind is `quantity`.
fn quantity_of(
    parameters: &[DesignParameter],
    id: &ParameterId,
    quantity: Quantity,
) -> Option<f64> {
    let parameter = parameters.iter().find(|parameter| &parameter.id == id)?;
    if parameter.kind != Some(ValueKind::Quantity(quantity)) {
        return None;
    }
    match parameter.value.as_ref()? {
        DesignValue::Number(number) => Some(number.get()),
        _ => None,
    }
}

/// The length in millimetres that the design parameter `id` states.
pub(super) fn length_of(parameters: &[DesignParameter], id: &ParameterId) -> Option<f64> {
    quantity_of(parameters, id, Quantity::LENGTH)
}

/// The angle in radians that the design parameter `id` states.
fn angle_of(parameters: &[DesignParameter], id: &ParameterId) -> Option<f64> {
    quantity_of(parameters, id, Quantity::ANGLE)
}

/// The corners, in millimetres, of the closed polygon that the line sketch
/// `sketch` states as its one profile loop, and the unit normal of its plane.
fn polygon(
    inputs: &Inputs<'_>,
    sketch: &cadmpeg_ir::design::ids::SketchId,
) -> Option<(Vec<Vec3>, Vec3)> {
    let record = inputs
        .stated
        .sketches
        .iter()
        .find(|record| &record.id == sketch)?;
    let (origin, normal, across) = record.placement.resolved()?;
    let (origin, normal, across) = (origin.get(), normal.get(), across.get());
    let origin = [origin.x, origin.y, origin.z];
    let normal = sheet::unit([normal.x, normal.y, normal.z])?;
    let across = sheet::unit([across.x, across.y, across.z])?;
    let up = cross(normal, across);
    let place = |u: f64, v: f64| {
        sheet::add(
            origin,
            sheet::add(sheet::scale(across, u), sheet::scale(up, v)),
        )
    };
    let curves = super::profile_check::curves(sketch, inputs.entities).ok()?;
    let [profile] = record.profiles.as_slice() else {
        return None;
    };
    let mut ring: Vec<Vec3> = Vec::new();
    let mut previous_end: Option<Vec3> = None;
    for usage in profile {
        let cadmpeg_ir::design::ops::sketch::PlanarCurve::Line { start, end } =
            curves.get(&usage.entity)?
        else {
            return None;
        };
        let (start, end) = (start.get(), end.get());
        let (mut first, mut second) = (place(start.u, start.v), place(end.u, end.v));
        if usage.reversed {
            std::mem::swap(&mut first, &mut second);
        }
        if let Some(previous) = previous_end {
            let gap = sheet::sub(first, previous);
            if sheet::dot(gap, gap).sqrt() > sheet::PICK_TOLERANCE {
                return None;
            }
        }
        ring.push(first);
        previous_end = Some(second);
    }
    let closing = sheet::sub(*ring.first()?, previous_end?);
    (sheet::dot(closing, closing).sqrt() <= sheet::PICK_TOLERANCE).then_some((ring, normal))
}

/// The sketch that the wall `kind` takes as its one profile.
fn wall_sketch(kind: &SheetMetalKind) -> Option<&cadmpeg_ir::design::ids::SketchId> {
    let SheetMetalKind::Wall { profile, .. } = kind else {
        return None;
    };
    let Picks::Named(members) = &profile.picks else {
        return None;
    };
    match members.as_slice() {
        [only] => match &only.target {
            PickTarget::Sketch(sketch) => Some(sketch),
            _ => None,
        },
        _ => None,
    }
}

/// Whether the feature `feature` makes no change to the sheet.
fn leaves_sheet(feature: &Feature) -> bool {
    let operation = &feature.definition.operation;
    operation.cannot_change_state()
        || match operation {
            FeatureOperation::Native { kind, .. } => {
                NEUTRAL_KINDS.iter().any(|known| *known == kind.as_str())
            }
            FeatureOperation::SheetMetal(sheet) => {
                matches!(sheet.kind, SheetMetalKind::FlatPattern { .. })
            }
            _ => false,
        }
}

fn point3(point: Vec3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(point[0], point[1], point[2]))
}

/// The edge of the base sheet that the flange names, with the wall that
/// makes the sheet and the sheet's thickness.
struct PickedEdge {
    start: Vec3,
    end: Vec3,
    thickness: f64,
    rule: SheetMetalRule,
}

/// The one edge, of the sheets of the walls that precede the flange in
/// creation order, that holds the flange's pick points.
fn picked_edge(
    features: &[Feature],
    flange: &EdgeFlange,
    inputs: &Inputs<'_>,
) -> Result<PickedEdge, &'static str> {
    let picks = flange
        .picks
        .ok_or("the flange has no single edge record with pick points")?;
    let source = flange
        .source
        .ok_or("the flange's object identifier is not read")?;
    let sources = sources(inputs.histories);
    let source_of = |feature: &Feature| {
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|native| sources.get(native))
            .copied()
    };
    let metres = |point: [f64; 3]| point.map(|value| value * MM_PER_M);
    let faces = [metres(picks.faces[0]), metres(picks.faces[1])];
    let on_edge = metres(picks.edge);
    let mut found: Option<PickedEdge> = None;
    for wall in features {
        let FeatureOperation::SheetMetal(sheet_metal) = &wall.definition.operation else {
            continue;
        };
        let SheetMetalKind::Wall {
            side: Some(side),
            rule: Some(rule),
            ..
        } = &sheet_metal.kind
        else {
            continue;
        };
        let Some(wall_source) = source_of(wall).filter(|wall_source| *wall_source < source) else {
            continue;
        };
        let Some(sketch) = wall_sketch(&sheet_metal.kind) else {
            continue;
        };
        let Some(rule) = inputs.rules.iter().find(|candidate| &candidate.id == rule) else {
            continue;
        };
        let Some(thickness) = rule
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|template| {
                inputs
                    .templates
                    .iter()
                    .find(|item| item.feature == template)
            })
            .and_then(|template| template.thickness)
            .map(|metres| metres * MM_PER_M)
        else {
            continue;
        };
        let along = match side {
            NormalSide::Along => thickness,
            NormalSide::Against => -thickness,
            NormalSide::Symmetric => continue,
        };
        let Some((ring, normal)) = polygon(inputs, sketch) else {
            continue;
        };
        let Some(prism) = Sheet::new(&ring, sheet::scale(normal, along)) else {
            continue;
        };
        let touched = prism.picked(faces, on_edge);
        let [edge] = touched.as_slice() else {
            if touched.is_empty() {
                continue;
            }
            return Err("the flange's pick points lie on more than one edge of the sheet");
        };
        if edge.is_vertical() {
            return Err("the flange's picked edge joins the two faces of the sheet's thickness");
        }
        if found.is_some() {
            return Err("the flange's pick points lie on the sheets of more than one wall");
        }
        if !features.iter().all(|between| {
            source_of(between).is_none_or(|between_source| {
                between_source <= wall_source || between_source >= source || leaves_sheet(between)
            })
        }) {
            return Err("a feature that changes the sheet lies between the wall and the flange");
        }
        found = Some(PickedEdge {
            start: edge.start,
            end: edge.end,
            thickness,
            rule: rule.clone(),
        });
    }
    found.ok_or("no edge of a base flange's sheet holds the flange's pick points")
}

fn build(
    features: &[Feature],
    at: usize,
    brep: &Brep<'_>,
    flange: &EdgeFlange,
    inputs: &Inputs<'_>,
) -> Result<Built, &'static str> {
    let parameters = inputs.parameters;
    let feature = &features[at];
    let form = flange.form.ok_or("the flange's bend block is not read")?;
    let position = match form
        .position
        .ok_or("the bend block states no bend position the decoder reads")?
    {
        Position::MaterialInside => BendPosition::MaterialInside,
        Position::MaterialOutside => BendPosition::MaterialOutside,
    };
    let datum = match form
        .datum
        .ok_or("the bend block states no height datum the decoder reads")?
    {
        Datum::OuterSharp => HeightDatum::OuterSharp,
        Datum::InnerSharp => HeightDatum::InnerSharp,
    };
    let bend_record = flange
        .bend
        .as_deref()
        .ok_or("the flange has no single bend child")?;
    let bend = features
        .iter()
        .find(|candidate| {
            candidate
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(bend_record)
        })
        .ok_or("the flange's bend child is no member of the timeline")?;
    let height = inputs
        .entries
        .owned(&bend.id, "D7")
        .ok_or("the bend child states no flange length")?;
    let angle = inputs
        .entries
        .owned(&bend.id, "D4")
        .ok_or("the bend child states no flange angle")?;
    if !length_of(parameters, height).is_some_and(|value| value > 0.0) {
        return Err("the flange length is not a stored positive length");
    }
    if !angle_of(parameters, angle).is_some_and(|value| value > 0.0 && value <= ANGLE_CEILING) {
        return Err("the flange angle is not a stored angle in (0, 180] degrees");
    }
    let picked = picked_edge(features, flange, inputs)?;
    let own_radius = inputs.entries.owned(&bend.id, "D1");
    let template_radius = inputs
        .templates
        .iter()
        .find(|item| {
            Some(item.feature.as_str())
                == picked
                    .rule
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
        })
        .and_then(|item| item.radius)
        .map(|metres| metres * MM_PER_M);
    let radius = match own_radius {
        Some(id) => length_of(parameters, id),
        None => template_radius,
    }
    .filter(|value| *value > 0.0)
    .ok_or("the flange's bend radius is not stored")?;
    let span = sheet::bend_span(brep, picked.start, picked.end, radius, picked.thickness)
        .ok_or("the final body holds no one bend of that radius along the picked edge")?;
    let outline = flange
        .outline
        .as_deref()
        .and_then(|record| outline_width(features, record, inputs));
    let width = width(&span, outline)?;
    let radius_dimension = match own_radius {
        Some(id) => Some(Dimension::Parameter(id.clone())),
        None => picked.rule.bend.radius.clone(),
    }
    .ok_or("the flange's bend radius has no parameter")?;
    let owner = &feature.id;
    let edge_pick = edge_pick(owner, picked.start, picked.end)
        .ok_or("the picked edge has no valid input topology")?;
    let edges = selection(vec![edge_pick])?;
    Ok(Built {
        flange: Flange {
            edges,
            height: Some(FlangeHeight::Distance(Dimension::Parameter(height.clone()))),
            angle: Some(Dimension::Parameter(angle.clone())),
            width: Some(width),
            bend: BendSpec {
                radius: Some(radius_dimension),
                radius_side: Some(RadiusSide::Inside),
                relief: None,
            },
            rule: Some(picked.rule.id),
            height_datum: Some(datum),
            position: Some(position),
            outline: None,
        },
    })
}

/// The width of the flange whose bend covers `span` of the picked edge: the
/// whole edge, or the part of it that the bend covers where the outline of
/// the flange is as wide.
fn width(span: &sheet::BendSpan, outline: Option<f64>) -> Result<FlangeWidth, &'static str> {
    if span.is_full() {
        return Ok(FlangeWidth::Full);
    }
    let outline = outline
        .ok_or("its bend covers a part of the edge and its outline is not read as a rectangle")?;
    if (outline - (span.high - span.low)).abs() > sheet::PICK_TOLERANCE {
        return Err("its bend covers a part of the edge that is not as wide as its outline");
    }
    let setback = |value: f64| {
        NonNegativeLength::new(value)
            .map(|value| Some(Dimension::Literal(value)))
            .ok_or("its bend runs past an end of the edge")
    };
    Ok(FlangeWidth::FromEnds {
        first: setback(span.low)?,
        second: setback(span.length - span.high)?,
    })
}

/// The width of the rectangle that the sketch of the history record `record`
/// draws. The first axis of the sketch runs along the picked edge.
fn outline_width(features: &[Feature], record: &str, inputs: &Inputs<'_>) -> Option<f64> {
    let feature = &features[super::sheet_metal::position(features, record)?];
    let FeatureOperation::Sketch(sketch) = &feature.definition.operation else {
        return None;
    };
    let sides = super::profile_check::curves(sketch, inputs.entities)
        .ok()?
        .into_values()
        .map(|curve| match curve {
            PlanarCurve::Line { start, end } => Some([start.get(), end.get()]),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    rectangle_width(&sides)
}

/// The extent along the first axis of the rectangle that the four lines
/// `sides` draw, two along each axis.
fn rectangle_width(sides: &[[Point2; 2]]) -> Option<f64> {
    let near = |a: f64, b: f64| (a - b).abs() <= sheet::PICK_TOLERANCE;
    let (across, up) = sides
        .iter()
        .partition::<Vec<&[Point2; 2]>, _>(|[start, end]| near(start.v, end.v));
    let ([bottom, top], [left, right]) = (across.as_slice(), up.as_slice()) else {
        return None;
    };
    let ordered = |a: f64, b: f64| (a.min(b), a.max(b));
    let same = |a: (f64, f64), b: (f64, f64)| near(a.0, b.0) && near(a.1, b.1);
    let along = |side: &[Point2; 2]| ordered(side[0].u, side[1].u);
    let height = |side: &[Point2; 2]| ordered(side[0].v, side[1].v);
    let (columns, rows) = (
        ordered(left[0].u, right[0].u),
        ordered(bottom[0].v, top[0].v),
    );
    (near(left[0].u, left[1].u)
        && near(right[0].u, right[1].u)
        && [bottom, top].iter().all(|side| same(along(side), columns))
        && [left, right].iter().all(|side| same(height(side), rows))
        && !near(columns.0, columns.1)
        && !near(rows.0, rows.1))
    .then_some(columns.1 - columns.0)
}

fn edge_pick(
    feature: &FeatureId,
    start: Vec3,
    end: Vec3,
) -> Option<cadmpeg_ir::design::selection::Picked> {
    let key = feature
        .as_str()
        .rsplit_once('#')
        .map_or(feature.as_str(), |(_, key)| key);
    let name = format!("sldprt:model:input-edge#{key}:0");
    let direction = sheet::unit(sheet::sub(end, start))?;
    let mut picked = pick(PickTarget::Native {
        within: Some(NativeOwner::Feature(feature.clone())),
    });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(name)?),
    });
    picked.witness = Some(Witness {
        point: Some(point3(sheet::midpoint(start, end))?),
        direction: UnitVector3::normalized(Vector3::new(direction[0], direction[1], direction[2])),
        endpoints: Some([point3(start)?, point3(end)?]),
        ..Witness::default()
    });
    Some(picked)
}

/// The flange-length parameter `D7` of each bend child in the object window
/// of each edge flange of `flanges`. It is a length. A hem's bend and a
/// conversion's bend are the same class and stand outside that window, so
/// their `D7` is not read.
pub(super) fn bend_lengths(
    flanges: &[EdgeFlange],
    timeline: &super::tree::Timeline,
    entries: &Entries<'_>,
) -> Vec<ParameterId> {
    flanges
        .iter()
        .flat_map(|flange| flange.bends.iter())
        .filter_map(|bend| timeline.features_by_record.get(bend.as_str()))
        .filter_map(|bend| entries.owned(bend, "D7").cloned())
        .collect()
}

/// The note naming each edge flange whose lanes name different bend children.
/// The `D7` of a child that every lane names stays a length.
pub(super) fn child_list_note(flanges: &[EdgeFlange], features: &[Feature]) -> Option<LossNote> {
    let named = flanges
        .iter()
        .filter(|flange| flange.children_disagree)
        .filter_map(|flange| {
            features.iter().find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(flange.feature.as_str())
            })
        })
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    if named.is_empty() {
        return None;
    }
    let names = listed(named.iter().map(|id| id.as_str().to_owned()));
    Some(SldprtLossCode::DesignOperandUnread.note(format!(
        "operands of features that the decoder does not read: bend children of an edge flange \
         whose lanes name different children: {names}"
    )))
}

/// The note naming the edge flanges that stay native, with why.
pub(super) fn note(unprojected: &[(FeatureId, &'static str)]) -> Option<LossNote> {
    counted_note(
        SldprtLossCode::DesignSheetFlangeUnread,
        unprojected,
        format_args!("sheet-metal edge flanges stay native"),
        |(feature, why)| format!("{} ({why})", feature.as_str()),
    )
}

#[cfg(test)]
mod tests;
