// SPDX-License-Identifier: Apache-2.0
//! Base walls and folds of the sheet metal add-on.
//!
//! The properties state the sizes. They do not state on which side of the
//! profile the sheet lies, which radius of the bend `Radius` is, or which side
//! of the fold line stays put: the stored result does (`shown`). An object
//! whose result does not show them keeps its native kind. A fold on the bend of
//! an unfolded wall is a refold where its result shows that bend folded back.

mod shown;

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSet, BendSpec, RadiusSide, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::NonNegativeLength;

use crate::design::sheet_metal::{ReadBaseWall, ReadFold, NEUTRAL_FACTOR};
use crate::design::sketch_curve::ReadEntity;
use crate::design::v11::sketches::StoredSketch;

use self::shown::{Fold, Sheet, Wall, WallPlace};
use super::{
    pick, picked, Anchor, Angle, FeatureOperation, FrameValue, FreecadLossCode, Length, Limit,
    LossNote, Members, NativeOption, PickTarget, Picks, Selection, Span, Stating, SymmetricMeasure,
    Transform, Vector3,
};

/// The distance in millimetres below which two ends of profile curves are one
/// corner.
const CORNER_TOLERANCE: f64 = 1.0e-6;

/// The most curves a base wall profile has here. The chain check is quadratic
/// in their number.
const PROFILE_CURVE_LIMIT: usize = 512;

/// The contour flange of `read`, and whether a stored operand is not in it.
/// `None`, with a loss that names the cause, where the wall stays native.
pub(super) fn base_wall(
    read: &ReadBaseWall,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    match contour_flange(read, stating) {
        Ok((operation, radius_shown)) => {
            if !radius_shown {
                stating.note(&["side of the bend radius"], losses);
            }
            Some((operation, !radius_shown))
        }
        Err(cause) => {
            refuse(stating, cause, losses);
            None
        }
    }
}

/// The bend or the refold of `read`, and whether a stored operand is not in it. `None`, with
/// a loss that names the cause, where the fold stays native.
pub(super) fn fold(
    read: &ReadFold,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Option<(FeatureOperation, bool)> {
    let stated = match read.refold {
        Some(Ok(())) => refold(read, stating, losses),
        Some(Err(cause)) => Err(cause),
        None => bend(read, stating),
    };
    match stated {
        Ok(operation) => Some((operation, false)),
        Err(cause) => {
            refuse(stating, cause, losses);
            None
        }
    }
}

fn refuse(stating: &Stating<'_>, cause: &str, losses: &mut Vec<LossNote>) {
    losses.push(
        FreecadLossCode::FeatureSheetMetalNotTransferred.note(format!(
            "sheet metal feature {} stays native: {cause}",
            stating.feature
        )),
    );
}

fn contour_flange(
    read: &ReadBaseWall,
    stating: &Stating<'_>,
) -> Result<(FeatureOperation, bool), &'static str> {
    if read.has_base {
        return Err("it adds its wall to another feature");
    }
    let (sketch, frame) = placed_sketch(&read.profile, stating)?;
    let curves = profile_curves(sketch)?;
    let ends = curves
        .iter()
        .map(|(_, curve)| curve_ends(curve))
        .collect::<Option<Vec<_>>>()
        .ok_or("a curve of its profile is neither a line nor an arc")?;
    if !is_open_chain(&ends) {
        return Err("its profile is not one open chain");
    }
    let Some((_, PlanarCurve::Line { start, end })) = curves.first() else {
        return Err("the first curve of its profile is no line");
    };
    let result = result(stating)?;
    let wall = Wall {
        start: in_space(frame, start.get()),
        end: in_space(frame, end.get()),
        normal: Vector3::from(frame.z_axis),
        thickness: read.thickness.get(),
        radius: read.radius.get(),
        extent: match (read.mid_plane, read.reverse) {
            (true, _) => [-read.length.get() / 2.0, read.length.get() / 2.0],
            (false, true) => [-read.length.get(), 0.0],
            (false, false) => [0.0, read.length.get()],
        },
        bent: curves.len() > 1,
    };
    let shown = result.wall(&wall)?;
    let thickness = stating.dimension("Thickness", read.thickness, read.thickness.get());
    let amount = stating.dimension("Length", Length::from(read.length), read.length.get());
    let one_side = |start, end| Span::Between {
        start: Box::new(start),
        end: Box::new(end),
    };
    let kind = SheetMetalKind::ContourFlange {
        profile: picked(PickTarget::Sketch(read.profile.clone()), &stating.anchor),
        edges: None,
        width: None,
        extent: Some(if read.mid_plane {
            Span::Symmetric {
                amount: Some(amount),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            }
        } else if read.reverse {
            one_side(Limit::Amount(amount), Limit::AtOrigin)
        } else {
            one_side(Limit::AtOrigin, Limit::Amount(amount))
        }),
        thickness: Some(match shown.place {
            WallPlace::Left => Thickness::OneSide {
                value: Some(thickness),
                side: Some(WallSide::Left),
            },
            WallPlace::Right => Thickness::OneSide {
                value: Some(thickness),
                side: Some(WallSide::Right),
            },
            WallPlace::Middle => Thickness::Symmetric(thickness),
        }),
        bend: BendSpec {
            radius: Some(stating.dimension(
                "Radius",
                NonNegativeLength::from(read.radius),
                read.radius.get(),
            )),
            radius_side: shown.radius_side,
            relief: None,
        },
        vertex_bends: Vec::new(),
        rule: None,
    };
    let operation = sheet_metal(kind, BTreeMap::new());
    Ok((operation, shown.radius_side.is_some()))
}

fn bend(read: &ReadFold, stating: &Stating<'_>) -> Result<FeatureOperation, &'static str> {
    if read.unfold {
        return Err("it shows the sheet unfolded");
    }
    if stating.anchor != Anchor::Input {
        return Err("it is no member of a Body");
    }
    let (sketch, frame) = placed_sketch(&read.line, stating)?;
    let curves = profile_curves(sketch)?;
    let [(line, PlanarCurve::Line { start, end })] = curves.as_slice() else {
        return Err("its bend line sketch does not hold exactly one line");
    };
    let shown = result(stating)?.fold(&Fold {
        start: in_space(frame, start.get()),
        end: in_space(frame, end.get()),
        normal: Vector3::from(frame.z_axis),
        angle: read.angle.get(),
        radius: read.radius.get(),
        neutral_factor: read.neutral_factor.get(),
    })?;
    let line = Members::new(vec![pick(PickTarget::SketchEntity(line.id.clone()), None)])
        .map_err(|_| "its bend line is not selected")?;
    let kind = SheetMetalKind::Bend {
        line: Selection {
            at: stating.anchor.clone(),
            picks: Picks::Named(line),
            native: None,
        },
        angle: Some(stating.dimension("angle", Angle::from(read.angle), read.angle.get())),
        radius: Some(stating.dimension(
            "radius",
            NonNegativeLength::from(read.radius),
            read.radius.get(),
        )),
        radius_side: Some(RadiusSide::Inside),
        flat_length: None,
        zone: Some(shown.zone),
        line_face: Some(shown.line_face),
        fixed_side: Some(shown.fixed_side),
    };
    let factor = NativeOption::Real(stating.dimension(
        NEUTRAL_FACTOR,
        read.neutral_factor,
        read.neutral_factor.get(),
    ));
    Ok(sheet_metal(
        kind,
        BTreeMap::from([(cadmpeg_ir::codec_name!("fcstd:kfactor"), factor)]),
    ))
}

/// The refold of `read`. The wall holds the sizes of the bend, so those of the
/// fold, which are equal to them, are native options.
fn refold(
    read: &ReadFold,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<FeatureOperation, &'static str> {
    let (sketch, _) = placed_sketch(&read.line, stating)?;
    let curves = profile_curves(sketch)?;
    let [(line, PlanarCurve::Line { .. })] = curves.as_slice() else {
        return Err("its bend line sketch does not hold exactly one line");
    };
    let line = Members::new(vec![pick(PickTarget::SketchEntity(line.id.clone()), None)])
        .map_err(|_| "its bend line is not selected")?;
    stating.note(
        &["bend line", "bend angle", "bend radius", "K-factor"],
        losses,
    );
    Ok(sheet_metal(
        SheetMetalKind::Refold {
            bends: Some(BendSet::All),
        },
        BTreeMap::from([
            (
                cadmpeg_ir::codec_name!("fcstd:BendLine"),
                NativeOption::Selection(Selection {
                    at: stating.anchor.clone(),
                    picks: Picks::Named(line),
                    native: None,
                }),
            ),
            (
                cadmpeg_ir::codec_name!("fcstd:angle"),
                NativeOption::Angle(stating.dimension(
                    "angle",
                    Angle::from(read.angle),
                    read.angle.get(),
                )),
            ),
            (
                cadmpeg_ir::codec_name!("fcstd:radius"),
                NativeOption::Length(stating.dimension(
                    "radius",
                    Length::from(read.radius),
                    read.radius.get(),
                )),
            ),
            (
                cadmpeg_ir::codec_name!("fcstd:kfactor"),
                NativeOption::Real(stating.dimension(
                    NEUTRAL_FACTOR,
                    read.neutral_factor,
                    read.neutral_factor.get(),
                )),
            ),
        ]),
    ))
}

fn sheet_metal(
    kind: SheetMetalKind,
    native_options: cadmpeg_ir::design::options::NativeOptions,
) -> FeatureOperation {
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        native_options,
        source_settings: BTreeMap::new(),
    }))
}

/// The stored sketch `id`, which the design holds, and its frame.
fn placed_sketch<'a>(
    id: &SketchId,
    stating: &Stating<'a>,
) -> Result<(&'a StoredSketch, &'a FrameValue), &'static str> {
    let sketch = stating
        .context
        .scope
        .stored
        .sketches
        .iter()
        .find(|sketch| sketch.id == *id)
        .filter(|_| stating.context.sketches.contains_key(id.as_str()))
        .ok_or("the design does not hold its sketch")?;
    let frame = sketch.frame.as_ref().ok_or("its sketch has no frame")?;
    Ok((sketch, frame))
}

/// The curves of `sketch` that are no construction geometry and no points.
fn profile_curves(sketch: &StoredSketch) -> Result<Vec<(&ReadEntity, &PlanarCurve)>, &'static str> {
    let curves = sketch
        .entities
        .iter()
        .filter(|entity| !entity.construction && !entity.geometry.is_point())
        .take(PROFILE_CURVE_LIMIT + 1)
        .map(|entity| Some((entity, entity.planar.as_ref()?)))
        .collect::<Option<Vec<_>>>()
        .ok_or("a curve of its sketch is not read")?;
    if curves.len() > PROFILE_CURVE_LIMIT {
        return Err("its sketch holds too many curves");
    }
    Ok(curves)
}

/// The two ends of a line or an arc.
fn curve_ends(curve: &PlanarCurve) -> Option<[Point2; 2]> {
    match curve {
        PlanarCurve::Line { start, end } => Some([start.get(), end.get()]),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let center = center.get();
            let at = |angle: Angle| {
                let (sin, cos) = angle.get().portable_sin_cos();
                Point2::new(
                    radius.get().mul_add(cos, center.u),
                    radius.get().mul_add(sin, center.v),
                )
            };
            Some([at(*start), at(*end)])
        }
        _ => None,
    }
}

/// Whether the curves with these ends form one chain with two free ends.
fn is_open_chain(curves: &[[Point2; 2]]) -> bool {
    let mut corners = Vec::<Point2>::new();
    let mut at_corner = HashMap::<usize, Vec<usize>>::new();
    let mut corners_of = Vec::new();
    for (curve, ends) in curves.iter().enumerate() {
        let ends = ends.map(|end| {
            let known = corners.iter().position(|corner| {
                (corner.u - end.u).portable_hypot(corner.v - end.v) <= CORNER_TOLERANCE
            });
            let corner = known.unwrap_or_else(|| {
                corners.push(end);
                corners.len() - 1
            });
            at_corner.entry(corner).or_default().push(curve);
            corner
        });
        corners_of.push(ends);
    }
    // A connected graph with one corner more than curves is a tree, and a tree
    // with no corner of three curves is a chain.
    if corners.len() != curves.len() + 1 || at_corner.values().any(|curves| curves.len() > 2) {
        return false;
    }
    let mut seen = vec![false; curves.len()];
    let mut open = vec![0_usize];
    while let Some(curve) = open.pop() {
        let Some(slot) = seen.get_mut(curve) else {
            return false;
        };
        if std::mem::replace(slot, true) {
            continue;
        }
        for corner in corners_of[curve] {
            open.extend(at_corner.get(&corner).into_iter().flatten());
        }
    }
    seen.into_iter().all(|seen| seen)
}

/// The point of the sketch plane of `frame` at `point`.
fn in_space(frame: &FrameValue, point: Point2) -> Point3 {
    frame
        .origin
        .get()
        .translated(Vector3::from(frame.x_axis), point.u)
        .translated(Vector3::from(frame.y_axis), point.v)
}

/// The one body the feature stores, in the space of its sketch.
fn result(stating: &Stating<'_>) -> Result<Sheet, &'static str> {
    if stating.placement() != Some(Transform::identity()) {
        return Err("its own placement moves it from its sketch");
    }
    let outputs = stating
        .context
        .features
        .get(stating.feature)
        .map_or(&[][..], |read| read.outputs.as_slice());
    let [body] = outputs else {
        return Err("it stores no single body");
    };
    Sheet::of(stating.context.geometry, body).ok_or("the body it stores is not read")
}

#[cfg(test)]
mod tests;
