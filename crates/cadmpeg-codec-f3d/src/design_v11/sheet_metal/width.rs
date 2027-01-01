// SPDX-License-Identifier: Apache-2.0
//! The width of an edge flange whose sides lie at distances from the middle of
//! the selected edge.

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sheet_metal::FlangeWidth;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, Length, PositiveLength};

use super::MM_PER_CM;
use crate::design_v11::body::{self, Source};
use crate::design_v11::selections;
use crate::loss::F3dLossCode;

const VALUE: &str = "a value of the width";

/// The distance from the middle of an edge to one side of the wall.
struct Distance {
    millimeters: f64,
    stated: Dimension<Length>,
}

fn distance(record: u32, source: &mut Source<'_>) -> Option<Distance> {
    let stored = source
        .read
        .scalar_owner(source.scope, record)
        .map(|owner| owner.evaluated_value().get() * MM_PER_CM);
    let stated = source.scalar(record, Quantity::LENGTH, |value| {
        Length::new(value * MM_PER_CM)
    });
    let distance = stored.zip(stated).map(|(millimeters, stated)| Distance {
        millimeters,
        stated,
    });
    if distance.is_none() {
        source.unstated(VALUE);
    }
    distance
}

/// The distances that the owner `records` hold, and the native option that
/// keeps their parameters.
fn distances(
    records: impl IntoIterator<Item = u32>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Vec<Option<Distance>> {
    let distances = records
        .into_iter()
        .map(|record| distance(record, source))
        .collect::<Vec<_>>();
    let stated = distances
        .iter()
        .map(|distance| Some(NativeOption::Length(distance.as_ref()?.stated.clone())))
        .collect::<Option<Vec<_>>>();
    if let Some(stated) = stated {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:flange_distances_from_middle"),
            NativeOption::List(stated),
        );
    }
    distances
}

/// The width of a wall that reaches equally far to both sides of the middle of
/// its edge. Each owner holds the distance to one side. Several owners are
/// those of several edges, in their order.
pub(super) fn symmetric(
    owners: Vec<u32>,
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> FlangeWidth {
    let distances = distances(owners, native_options, source);
    let mut widths = Vec::new();
    for distance in &distances {
        let width = distance.as_ref().and_then(|distance| {
            let width = PositiveLength::new(2.0 * distance.millimeters);
            if width.is_none() {
                source.unstated(VALUE);
            }
            width
        });
        widths.push(width.map(Dimension::Literal));
    }
    if widths.iter().any(Option::is_some) {
        source.assume(
            F3dLossCode::EdgeWidthFromMiddleAssumed,
            "EdgeWidth is read as the distance from the middle of the edge to each side, and the width is stated as a fixed value, which is twice that distance (DR-564)",
        );
    }
    match widths.as_mut_slice() {
        [width] => FlangeWidth::Centered {
            width: width.take(),
        },
        _ => FlangeWidth::CenteredPerEdge(widths),
    }
}

/// The edge that the sole member of the group at `group` picks.
fn edge(group: u32, source: &Source<'_>) -> Option<Picked> {
    let Some(stored) = source.read.group_at(source.scope, group) else {
        return Some(source.read.pick(source.scope, group));
    };
    let picks = source.read.members(source.scope, stored);
    <[Picked; 1]>::try_from(picks).ok().map(|[pick]| pick)
}

fn ends(edge: &Picked) -> Option<[Point3; 2]> {
    let ends = edge.witness.as_ref()?.endpoints?;
    Some(ends.map(FinitePoint3::get))
}

fn assume_sides(source: &mut Source<'_>) {
    source.assume(
        F3dLossCode::EdgeWidthFromMiddleAssumed,
        "EdgeWidth_1 and EdgeWidth_2 are read as the distances from the middle of the edge to the side at its start and to the side at its end, and the width is stated as a fixed value (DR-564)",
    );
}

/// The width of a wall on the edge of each group. The first owner of an edge
/// holds the distance from the middle of the edge to the side at its start, the
/// second the distance to the side at its end. A negative distance places the
/// side beyond the middle.
pub(super) fn two_sides(
    edges: &[(u32, [u32; 2])],
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<FlangeWidth> {
    if let [(group, owners)] = edges {
        on_one_edge(*group, *owners, native_options, source)
    } else {
        on_each_edge(edges, native_options, source)
    }
}

fn on_one_edge(
    group: u32,
    owners: [u32; 2],
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<FlangeWidth> {
    let distances = distances(owners, native_options, source);
    let [Some(first), Some(second)] = distances.as_slice() else {
        return None;
    };
    let span = first.millimeters + second.millimeters;
    let width = PositiveLength::new(span.abs())
        .filter(|width| width.get() > source.read.tolerances.linear.get())?;
    let edge = edge(group, source)?;
    let middle = ends(&edge).and_then(|[start, end]| {
        FinitePoint3::new(Point3::new(
            f64::midpoint(start.x, end.x),
            f64::midpoint(start.y, end.y),
            f64::midpoint(start.z, end.z),
        ))
    });
    let input = ConstructionInput {
        value: Some(ScalarDimension::Ratio(Dimension::Literal(FiniteReal::HALF))),
        ..body::input(
            selections::selection(vec![edge]).ok()?,
            Some((Subject::Whole, Relation::AtParameter)),
        )
    };
    let offset = match first.stated.clone() {
        Dimension::Literal(length) => Dimension::Literal(length.negated()),
        Dimension::Parameter(parameter) => Dimension::Negated(parameter),
        Dimension::Negated(parameter) => Dimension::Parameter(parameter),
    };
    assume_sides(source);
    Some(FlangeWidth::FromReference {
        from: Box::new(Construction::new(vec![input], middle)),
        offset: Some(offset),
        width: Some(Dimension::Literal(width)),
        reversed: Some(span < 0.0),
    })
}

/// The setbacks of a wall on each edge from the ends of that edge, where the
/// length of each edge is known and each side lies inside its edge.
fn on_each_edge(
    edges: &[(u32, [u32; 2])],
    native_options: &mut NativeOptions,
    source: &mut Source<'_>,
) -> Option<FlangeWidth> {
    let owners = edges.iter().flat_map(|(_, owners)| *owners);
    let distances = distances(owners, native_options, source);
    let tolerance = source.read.tolerances.linear.get();
    let setbacks = edges
        .iter()
        .zip(distances.chunks_exact(2))
        .map(|((group, _), sides)| {
            let [Some(first), Some(second)] = sides else {
                return None;
            };
            let [start, end] = ends(&edge(*group, source)?)?;
            let half = start.distance(end) / 2.0;
            let setback = |side: &Distance| {
                PositiveLength::new(half - side.millimeters)
                    .filter(|setback| setback.get() > tolerance)
                    .map(Dimension::Literal)
            };
            Some([Some(setback(first)?), Some(setback(second)?)])
        })
        .collect::<Option<Vec<_>>>()?;
    assume_sides(source);
    Some(FlangeWidth::PerEdge(setbacks))
}
