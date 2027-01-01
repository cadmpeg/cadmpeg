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
//!
//! A flange that this proof does not reach, such as one on several edges or on
//! the edge of another flange, picks the edges that its edge records name.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::text::{NamedCount, NonBlankString};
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
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked, Picks, Witness};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use self::sheet::{Sheet, Vec3};
use super::parameters::Entries;
use super::sheet_metal::{native_position, restate_native};
use super::sketch::selection;
use super::swept::Context;
use crate::design_read::sketches::SketchPlacement;
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;
use crate::resolved_features::base_flanges::BaseFlange;
use crate::resolved_features::edge_flanges::{Datum, EdgeFlange, Position};
use crate::resolved_features::template_dimensions::TemplateDimensions;
use crate::sole::sole;
use crate::stored::NATIVE_TO_IR;

mod sheet;

const ANGLE_CEILING: f64 = std::f64::consts::PI;
const EPS_FLANGE_ANGLE: f64 = 1e-6;
/// The flange's own angle is a text of a few decimals of a degree.
const EPS_OWN_ANGLE: f64 = 1e-4;

#[derive(Default)]
pub(super) struct EdgeFlanges {
    pub(super) notes: Vec<LossNote>,
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
}

fn sources(context_histories: &[crate::records::FeatureHistory]) -> HashMap<&str, u32> {
    context_histories
        .iter()
        .flat_map(|history| &history.features)
        .filter_map(|feature| Some((feature.id.as_str(), feature.source_value()?)))
        .collect()
}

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

struct Built {
    flange: Flange,
    unclassed: Vec<FeatureId>,
    /// Whether the flange has a bend position that the design has no form for.
    unplaced: bool,
}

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

pub(super) struct Inputs<'a> {
    pub(super) edge_flanges: &'a [EdgeFlange],
    pub(super) edges: &'a BTreeMap<FeatureId, Vec<Picked>>,
    pub(super) rules: &'a [SheetMetalRule],
    pub(super) templates: &'a [TemplateDimensions],
    pub(super) parameters: &'a [DesignParameter],
    pub(super) histories: &'a [crate::records::FeatureHistory],
    pub(super) entries: &'a Entries<'a>,
    pub(super) entities: &'a [SketchEntity<Planar>],
    pub(super) stated: &'a DesignRead,
}

pub(super) fn project(
    features: &mut [Feature],
    brep: &TopologyRecords<'_>,
    inputs: &Inputs<'_>,
) -> EdgeFlanges {
    let mut out = EdgeFlanges::default();
    for flange in inputs.edge_flanges {
        let Some(at) = native_position(features, &flange.feature) else {
            continue;
        };
        let built = build(features, at, brep, flange, inputs).or_else(|reason| {
            let edges = inputs.edges.get(&features[at].id).ok_or(reason)?;
            build_named(features, flange, edges, inputs)
        });
        match built {
            Ok(built) => {
                out.notes.push(
                    SldprtLossCode::DesignSheetFlangeReliefUnread
                        .note(format!(
                            "{}: flange relief settings remain unread in the native record",
                            features[at].id
                        ))
                        .with_entity(features[at].id.as_str()),
                );
                if let Some(FlangeWidth::FromEnds { .. }) = &built.flange.width {
                    out.notes.push(
                        SldprtLossCode::DesignSheetFlangeExtentAssumed
                            .note(format!(
                                "{}: the stored extent option of the flange along its edge is not \
                             read; its distances from the two ends of the edge are those of its \
                             bend in the final body",
                                features[at].id
                            ))
                            .with_entity(features[at].id.as_str()),
                    );
                }
                if built.flange.width.is_none() {
                    out.notes
                        .push(SldprtLossCode::DesignSheetFlangeExtentUnread.note_about(
                            &features[at].id,
                            "the extent of the flange along its edges is not read",
                        ));
                }
                if built.unplaced {
                    out.notes.push(
                        SldprtLossCode::DesignSheetFlangePositionUnstated.note_about(
                            &features[at].id,
                            "the outer faces of the sheet and the flange meet at the picked \
                             edge, and the flange angle is not 90 degrees; the design states no \
                             bend position",
                        ),
                    );
                }
                if !built.unclassed.is_empty() {
                    out.notes.push(
                        SldprtLossCode::DesignSheetFlangeSheetAssumed
                            .note(format!(
                            "{}: the records between the wall and the flange that state no class \
                             are read as records that do not change the sheet: {}",
                            features[at].id,
                            NamedCount::of(&built.unclassed),
                        ))
                            .with_entity(features[at].id.as_str()),
                    );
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

pub(super) fn length_of(parameters: &[DesignParameter], id: &ParameterId) -> Option<f64> {
    quantity_of(parameters, id, Quantity::LENGTH)
}

pub(super) fn angle_of(parameters: &[DesignParameter], id: &ParameterId) -> Option<f64> {
    quantity_of(parameters, id, Quantity::ANGLE)
}

/// The frame of a sketch in the model.
pub(super) struct SketchFrame {
    origin: Vec3,
    normal: Vec3,
    across: Vec3,
    up: Vec3,
}

impl SketchFrame {
    pub(super) fn of(placement: &SketchPlacement) -> Option<Self> {
        let (origin, normal, across) = placement.resolved()?;
        let (origin, normal, across) = (origin.get(), normal.get(), across.get());
        let normal = sheet::unit([normal.x, normal.y, normal.z])?;
        let across = sheet::unit([across.x, across.y, across.z])?;
        Some(Self {
            origin: [origin.x, origin.y, origin.z],
            normal,
            across,
            up: cross(normal, across),
        })
    }

    pub(super) fn place(&self, point: Point2) -> Vec3 {
        sheet::add(
            self.origin,
            sheet::add(
                sheet::scale(self.across, point.u),
                sheet::scale(self.up, point.v),
            ),
        )
    }
}

fn polygon(
    inputs: &Inputs<'_>,
    sketch: &cadmpeg_ir::design::ids::SketchId,
) -> Option<(Vec<Vec3>, Vec3)> {
    let record = inputs
        .stated
        .sketches
        .iter()
        .find(|record| &record.id == sketch)?;
    let frame = SketchFrame::of(&record.placement)?;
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
        let (mut first, mut second) = (frame.place(start), frame.place(end));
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
    (sheet::dot(closing, closing).sqrt() <= sheet::PICK_TOLERANCE).then_some((ring, frame.normal))
}

fn wall_sketch(kind: &SheetMetalKind) -> Option<&cadmpeg_ir::design::ids::SketchId> {
    let SheetMetalKind::Wall { profile, .. } = kind else {
        return None;
    };
    let Picks::Named(members) = &profile.picks else {
        return None;
    };
    let only = sole(members.as_slice())?;
    match &only.target {
        PickTarget::Sketch(sketch) => Some(sketch),
        _ => None,
    }
}

/// What a feature between the wall and the flange does to the sheet.
enum Between {
    Leaves,
    /// Its record states no class, so it is read as one that leaves the sheet.
    Unclassed,
    Changes,
}

fn between(feature: &Feature, histories: &[crate::records::FeatureHistory]) -> Between {
    let operation = &feature.definition.operation;
    let leaves = match operation {
        FeatureOperation::Native { .. } => {
            let native = feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str);
            let record = histories.iter().find_map(|history| {
                let mut records = history.features.iter();
                let record = records.find(|record| Some(record.id.as_str()) == native)?;
                Some((record, &history.features))
            });
            match record {
                Some((record, all)) if super::sheet_native::is_bookkeeping(record, all) => true,
                Some((record, _)) if record.input_class.is_none() => return Between::Unclassed,
                _ => false,
            }
        }
        FeatureOperation::SheetMetal(sheet) => {
            matches!(sheet.kind, SheetMetalKind::FlatPattern { .. })
        }
        _ => false,
    };
    if leaves || operation.cannot_change_state() {
        Between::Leaves
    } else {
        Between::Changes
    }
}

fn point3(point: Vec3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(point[0], point[1], point[2]))
}

struct PickedEdge {
    start: Vec3,
    end: Vec3,
    thickness: f64,
    rule: SheetMetalRule,
    unclassed: Vec<FeatureId>,
}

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
    let metres = |point: [f64; 3]| point.map(|value| value * NATIVE_TO_IR);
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
            .map(|metres| metres * NATIVE_TO_IR)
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
        let mut unclassed = Vec::new();
        for feature in features {
            if source_of(feature).is_none_or(|at| at <= wall_source || at >= source) {
                continue;
            }
            match between(feature, inputs.histories) {
                Between::Leaves => {}
                Between::Unclassed => unclassed.push(feature.id.clone()),
                Between::Changes => {
                    return Err(
                        "a feature that changes the sheet lies between the wall and the flange",
                    )
                }
            }
        }
        found = Some(PickedEdge {
            start: edge.start,
            end: edge.end,
            thickness,
            rule: rule.clone(),
            unclassed,
        });
    }
    found.ok_or("no edge of a base flange's sheet holds the flange's pick points")
}

/// The dimensions of a bend child that size its flange.
struct Sizes<'a> {
    height: &'a ParameterId,
    height_mm: f64,
    angle: &'a ParameterId,
    angle_rad: f64,
    radius: Option<&'a ParameterId>,
    radius_mm: Option<f64>,
}

impl<'a> Sizes<'a> {
    fn of(
        features: &[Feature],
        flange: &EdgeFlange,
        bend_record: &str,
        inputs: &Inputs<'a>,
    ) -> Result<Self, &'static str> {
        let parameters = inputs.parameters;
        let of_record = |record: &str| {
            features.iter().find(|candidate| {
                candidate
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(record)
            })
        };
        let bend =
            of_record(bend_record).ok_or("the flange's bend child is no member of the timeline")?;
        let height = inputs
            .entries
            .owned(&bend.id, "D7")
            .ok_or("the bend child states no flange length")?;
        let turn = |id: &ParameterId| {
            angle_of(parameters, id).filter(|value| *value > 0.0 && *value <= ANGLE_CEILING)
        };
        let (angle, angle_rad) = inputs
            .entries
            .owned(&bend.id, "D4")
            .and_then(|id| Some((id, turn(id)?)))
            .or_else(|| {
                let id = inputs
                    .entries
                    .owned(&of_record(&flange.feature)?.id, "D4")?;
                let value = turn(id)?;
                ((value - flange.form?.turn).abs() <= EPS_OWN_ANGLE).then_some((id, value))
            })
            .ok_or("the flange angle is not a stored angle in (0, 180] degrees")?;
        // A profile feature that stands for the bend child can have a `D1` of its own, an angle.
        let is_length = |id: &&ParameterId| length_of(parameters, id).is_some();
        let radius = inputs.entries.owned(&bend.id, "D1");
        let radius = radius.filter(is_length).or_else(|| {
            radius?;
            let own = &of_record(&flange.feature)?.id;
            inputs.entries.owned(own, "D1").filter(is_length)
        });
        Ok(Self {
            height,
            height_mm: length_of(parameters, height)
                .filter(|value| *value > 0.0)
                .ok_or("the flange length is not a stored positive length")?,
            angle,
            angle_rad,
            radius,
            radius_mm: radius.and_then(|id| length_of(parameters, id)),
        })
    }

    fn agrees(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64, tolerance: f64| (a - b).abs() <= tolerance;
        near(self.height_mm, other.height_mm, sheet::PICK_TOLERANCE)
            && near(self.angle_rad, other.angle_rad, EPS_FLANGE_ANGLE)
            && match (self.radius_mm, other.radius_mm) {
                (Some(a), Some(b)) => near(a, b, sheet::PICK_TOLERANCE),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

/// The bend position and the height datum that the bend block states. The position is absent for a
/// flange whose outer sharp lies at its edge and whose angle is not 90 degrees.
fn placement(
    flange: &EdgeFlange,
    sizes: &Sizes<'_>,
) -> Result<(Option<BendPosition>, HeightDatum), &'static str> {
    let form = flange.form.ok_or("the flange's bend block is not read")?;
    let position = match form
        .position
        .ok_or("the bend block states no bend position the decoder reads")?
    {
        Position::MaterialInside => Some(BendPosition::MaterialInside),
        Position::MaterialOutside => Some(BendPosition::MaterialOutside),
        Position::AtEdge => Some(BendPosition::AtEdge),
        Position::OuterSharp => ((sizes.angle_rad - std::f64::consts::FRAC_PI_2).abs()
            <= EPS_FLANGE_ANGLE)
            .then_some(BendPosition::MaterialInside),
    };
    let datum = match form
        .datum
        .ok_or("the bend block states no height datum the decoder reads")?
    {
        Datum::OuterSharp => HeightDatum::OuterSharp,
        Datum::InnerSharp => HeightDatum::InnerSharp,
    };
    Ok((position, datum))
}

/// The flange on the edges that its edge records name, one for each bend child. The children agree
/// on the length, the angle and the radius.
fn build_named(
    features: &[Feature],
    flange: &EdgeFlange,
    edges: &[Picked],
    inputs: &Inputs<'_>,
) -> Result<Built, &'static str> {
    if flange.children_disagree {
        return Err("the lanes name different bend children of the flange");
    }
    if flange.bends.len() != edges.len() {
        return Err("the flange has not one edge record for each bend child");
    }
    let bends = flange.bends.iter();
    let sizes = bends
        .map(|bend| Sizes::of(features, flange, bend, inputs))
        .collect::<Result<Vec<_>, _>>()?;
    let (first, rest) = sizes.split_first().ok_or("the flange has no bend child")?;
    if !rest.iter().all(|other| first.agrees(other)) {
        return Err("the bend children of the flange differ in length, angle or radius");
    }
    let (position, datum) = placement(flange, first)?;
    let rule = sole(inputs.rules);
    let radius = match first.radius {
        Some(id) => Some(Dimension::Parameter(id.clone())),
        None => rule.and_then(|rule| rule.bend.radius.clone()),
    }
    .ok_or("the flange's bend radius has no parameter")?;
    if first.radius_mm.is_some_and(|value| value <= 0.0) {
        return Err("the flange's bend radius is not a stored positive length");
    }
    if edges
        .iter()
        .enumerate()
        .any(|(place, edge)| edges[..place].contains(edge))
    {
        return Err("two edge records of the flange name one edge");
    }
    Ok(Built {
        unclassed: Vec::new(),
        unplaced: position.is_none(),
        flange: Flange {
            height: Some(FlangeHeight::Distance(Dimension::Parameter(
                first.height.clone(),
            ))),
            angle: Some(Dimension::Parameter(first.angle.clone())),
            rule: rule.map(|rule| rule.id.clone()),
            height_datum: Some(datum),
            position,
            ..Flange::new(
                selection(edges.to_vec())?,
                BendSpec {
                    radius: Some(radius),
                    radius_side: Some(RadiusSide::Inside),
                    ..BendSpec::new()
                },
            )
        },
    })
}

fn build(
    features: &[Feature],
    at: usize,
    brep: &TopologyRecords<'_>,
    flange: &EdgeFlange,
    inputs: &Inputs<'_>,
) -> Result<Built, &'static str> {
    let parameters = inputs.parameters;
    let feature = &features[at];
    let bend = flange
        .bend
        .as_deref()
        .ok_or("the flange has no single bend child")?;
    let sizes = Sizes::of(features, flange, bend, inputs)?;
    let (position, datum) = placement(flange, &sizes)?;
    let picked = picked_edge(features, flange, inputs)?;
    let own_radius = sizes.radius;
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
        .map(|metres| metres * NATIVE_TO_IR);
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
        unclassed: picked.unclassed,
        unplaced: position.is_none(),
        flange: Flange {
            height: Some(FlangeHeight::Distance(Dimension::Parameter(
                sizes.height.clone(),
            ))),
            angle: Some(Dimension::Parameter(sizes.angle.clone())),
            width: Some(width),
            rule: Some(picked.rule.id),
            height_datum: Some(datum),
            position,
            ..Flange::new(
                edges,
                BendSpec {
                    radius: Some(radius_dimension),
                    radius_side: Some(RadiusSide::Inside),
                    ..BendSpec::new()
                },
            )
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
    let mut picked = Picked::new(PickTarget::Native {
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
    let names = NamedCount::of(named);
    Some(SldprtLossCode::DesignOperandUnread.note(format!(
        "operands of features that the decoder does not read: bend children of an edge flange \
         whose lanes name different children: {names}"
    )))
}

#[cfg(test)]
mod tests;
