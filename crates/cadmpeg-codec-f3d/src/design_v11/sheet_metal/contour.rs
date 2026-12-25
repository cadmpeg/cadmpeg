// SPDX-License-Identifier: Apache-2.0
//! The typed form of a version-7 contour flange (§6.6).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, RadiusSide, SheetMetalKind};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::{
    NativeOption, NativeOptions, SymmetricMeasure, Thickness, WallSide,
};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{Ordered, PickTarget, Picked, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Length, PositiveLength};

use super::{
    bend_radius, is_rule_thickness, length_option, positive, rule_bend_radius, rule_thickness,
    sheet_metal, typed_bend_radius, wall_thickness, MM_PER_CM,
};
use crate::design_v11::body::Source;
use crate::design_v11::extrude::chain;
use crate::design_v11::{read, selections};
use crate::loss::F3dLossCode;
use crate::records::feature::sheet_metal::contour::{
    DesignContourCurrentFrame, DesignContourExtent, DesignContourFlangeOperation,
    DesignContourTravel,
};
use crate::records::feature::sheet_metal::DesignFlangeSide;

/// The deviation of a stored unit vector from the sketch normal or its
/// opposite, as the cosine, within which it is parallel to the normal.
const EPS_TRAVEL_COSINE: f64 = 1.0e-9;

/// The sketch curves of a profile, in picked order.
struct Profile<'a> {
    selection: Selection<Ordered>,
    /// Their geometry, where each is a planar curve that reads.
    curves: Option<Vec<&'a PlanarCurve>>,
}

/// The profile of `current`, where each of its curves is a curve of a sketch
/// before the feature and the curves form an open chain.
fn profile<'a>(current: &DesignContourCurrentFrame, source: &Source<'a>) -> Option<Profile<'a>> {
    let picks = current
        .profile_curves
        .iter()
        .map(|curve| {
            let target = source.read.sketch_curve_target(
                source.scope,
                curve.sketch,
                curve.curve,
                source.feature,
            )?;
            Some(read::named(target, curve.record_index))
        })
        .collect::<Option<Vec<Picked>>>()?;
    let entities = picks
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::SketchEntity(entity) => Some(entity),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let curves = source.read.planar_curves(&entities);
    if curves.as_deref().and_then(chain::is_open) == Some(false) {
        return None;
    }
    Some(Profile {
        curves,
        selection: selections::selection(picks).ok()?,
    })
}

/// The signed value of the length that owner record `record` holds.
fn stored_length(record: u32, source: &Source<'_>) -> Option<f64> {
    if let Some(owner) = source.read.scalar_owner(source.scope, record) {
        return Some(owner.evaluated_value().get());
    }
    let parameter = source.owner(record, &ValueKind::Quantity(Quantity::LENGTH))?;
    match &parameter.value {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    }
}

/// The magnitude of the length that owner record `record` holds, and its sign.
/// A length of zero has none.
fn magnitude(record: u32, source: &mut Source<'_>) -> Option<(Dimension<Length>, f64)> {
    let value = stored_length(record, source).filter(|value| *value != 0.0)?;
    let length = source.scalar(record, Quantity::LENGTH, |value| {
        Length::new(value * MM_PER_CM)
    })?;
    let length = match length {
        length if value > 0.0 => length,
        Dimension::Parameter(parameter) => Dimension::Negated(parameter),
        Dimension::Negated(parameter) => Dimension::Parameter(parameter),
        Dimension::Literal(length) => Dimension::Literal(Length::new(-length.get())?),
    };
    Some((length, value.signum()))
}

/// Whether the flange travels along the normal of its sketch, `1`, or against
/// it, `-1`. A stored unit vector states the direction of travel.
fn sense(
    current: &DesignContourCurrentFrame,
    travel: &DesignContourTravel,
    source: &Source<'_>,
) -> Option<f64> {
    let Some(direction) = &travel.direction else {
        return Some(1.0);
    };
    let sketch = current.profile_curves.first()?.sketch;
    let normal = source.read.sketch_normal(source.scope, sketch)?;
    let cosine = direction.value.get().dot(normal);
    ((cosine.abs() - 1.0).abs() <= EPS_TRAVEL_COSINE).then_some(cosine.signum())
}

/// The extent from the plane of the profile, along its normal.
fn extent(
    current: &DesignContourCurrentFrame,
    travel: &DesignContourTravel,
    source: &mut Source<'_>,
) -> Option<Span<Length>> {
    let sense = sense(current, travel, source)?;
    let (along, sign) = magnitude(travel.owner.value, source)?;
    let ends = |sense: f64, along, against| {
        let (start, end) = if sense > 0.0 {
            (against, along)
        } else {
            (along, against)
        };
        Span::Between {
            start: Box::new(start),
            end: Box::new(end),
        }
    };
    Some(match current.extent {
        DesignContourExtent::OneSide => ends(sense * sign, Limit::Amount(along), Limit::AtOrigin),
        DesignContourExtent::Symmetric => Span::Symmetric {
            amount: Some(along),
            measure: Some(SymmetricMeasure::PerSide),
            limit: None,
        },
        DesignContourExtent::TwoSides => {
            let owner = current.against_owner.as_ref()?.value;
            let (against, against_sign) = magnitude(owner, source)?;
            if sign < 0.0 || against_sign < 0.0 {
                return None;
            }
            ends(sense, Limit::Amount(along), Limit::Amount(against))
        }
    })
}

/// The thickness that `settings` gives by its rule. It governs over `copy`,
/// the copy of the scope in centimetres, and a copy that differs is kept
/// beside it. Without a readable thickness of the rule the copy is the
/// thickness.
fn thickness_value(
    (copy, length): (f64, PositiveLength),
    settings: Option<u32>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<Dimension<PositiveLength>> {
    let stored = source.read.settings(source.scope, settings);
    let Some(ruled) = stored.and_then(rule_thickness) else {
        let copy = Some((copy, source.scope.record_index));
        return wall_thickness(settings, copy, source);
    };
    if !is_rule_thickness(length.get(), settings, source) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:contour_flange_thickness"),
            length_option(Dimension::Literal(length)),
        );
    }
    Some(Dimension::Literal(ruled))
}

/// The thickness and where it lies. Side One is the right of the first curve in its
/// drawn direction, which is the direction of the chain where the picks walk
/// it in that direction.
fn thickness(
    stored: &DesignContourFlangeOperation,
    side: DesignFlangeSide,
    curves: Option<&[&PlanarCurve]>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<Thickness> {
    let copy = stored.inline_thickness.as_ref()?.value.get();
    let copy = (copy, positive(copy)?);
    let settings = stored.settings.as_ref().map(|settings| settings.value);
    let value = thickness_value(copy, settings, native_options, source);
    let (name, side) = match side {
        DesignFlangeSide::Centered => return value.map(Thickness::Symmetric),
        DesignFlangeSide::SideOne => (cadmpeg_core::nonblank_literal!("side_one"), WallSide::Right),
        DesignFlangeSide::SideTwo => (cadmpeg_core::nonblank_literal!("side_two"), WallSide::Left),
    };
    let walks = curves.is_some_and(|curves| chain::wall_sides(curves).is_some());
    if !walks {
        keep_side(name, native_options);
        source.unstated("the side of the thickness");
    }
    Some(Thickness::OneSide {
        value,
        side: walks.then_some(side),
    })
}

fn keep_side(name: NonBlankString, native_options: &mut NativeOptions) {
    native_options.insert(
        cadmpeg_ir::codec_name!("f3d:contour_flange_side"),
        NativeOption::Text(Dimension::Literal(name)),
    );
}

/// The typed form of `stored`. `None` where its frame is of an earlier
/// version, or its rule, its profile or its extent does not read.
pub(super) fn typed(
    stored: &DesignContourFlangeOperation,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let current = stored.current.as_ref()?;
    let travel = stored.travel.as_ref()?;
    let settings = stored.settings.as_ref()?.value;
    let ruling = source.read.settings(source.scope, Some(settings))?;
    let ruled = source.read.rule(source.scope, ruling)?;
    let Profile { selection, curves } = profile(current, source)?;
    let assumed = source.assumed.len();
    let Some(extent) = extent(current, travel, source) else {
        source.assumed.truncate(assumed);
        return None;
    };
    let mut native_options = NativeOptions::from([(
        cadmpeg_ir::codec_name!("f3d:contour_flange_operation"),
        NativeOption::Integer(Dimension::Literal(i64::from(stored.operation.value))),
    )]);
    let thickness = thickness(
        stored,
        current.side,
        curves.as_deref(),
        &mut native_options,
        source,
    )?;
    if travel.direction.is_some() {
        source.assume(
            F3dLossCode::ContourOwnerVectorDirectionAssumed,
            "the unit vector before the AlongDistance owner is read as the direction of travel",
        );
    }
    let overridden = current.bend_radius_override || ruling.overrides_bend_radius();
    let radius = bend_radius(
        None,
        rule_bend_radius(ruling).is_some() && !overridden,
        source,
    );
    let radius = typed_bend_radius(radius, overridden, &mut native_options);
    Some(sheet_metal(
        SheetMetalKind::ContourFlange {
            profile: selection,
            edges: None,
            width: None,
            extent: Some(extent),
            thickness: Some(thickness),
            bend: BendSpec {
                radius,
                radius_side: Some(RadiusSide::Inside),
                relief: None,
            },
            vertex_bends: Vec::new(),
            rule: Some(ruled),
        },
        native_options,
    ))
}
