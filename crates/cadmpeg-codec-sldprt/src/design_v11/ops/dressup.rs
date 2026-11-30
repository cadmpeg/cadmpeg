// SPDX-License-Identifier: Apache-2.0
//! Fillets and chamfers.
//!
//! The dimensions of the record are the sizes: the radius of a fillet, and
//! the setbacks or the setback and the angle of a chamfer, told apart by
//! their text. The edges and the faces are the vectors its lane stores.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, RoundSide, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Fraction, NonNegativeLength};

use super::super::read::selections::StoredEdges;
use super::Reader;
use crate::history::literals::{parse_bounded_angle_rad, parse_positive_dimension_length_mm};
use crate::history::project::modify::variable_fillet;
use crate::resolved_features::projections::RadiusStation;

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

pub(super) fn fillet(mut reader: Reader<'_>) -> Option<FeatureOperation> {
    let context = reader.context;
    let stored = context.read.edges(reader.record);
    let faces = context.read.faces(reader.record);
    let sets = match (&stored, &faces[..]) {
        (None, [center, first, second]) if reader.record.parameters.is_empty() => {
            vec![FilletSet::FullRound {
                center: reader.faces([center])?,
                first: RoundSide::Faces(reader.faces([first])?),
                second: RoundSide::Faces(reader.faces([second])?),
            }]
        }
        (Some(stored), _) if !stored.radii.is_empty() => variable_sets(&mut reader, stored)?,
        (stored, _) => {
            let edges = edges(&mut reader, stored.as_ref())?;
            let size = radius(&mut reader);
            vec![edge_set(edges, size)]
        }
    };
    Some(FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        controls: controls(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

fn edges(reader: &mut Reader<'_>, stored: Option<&StoredEdges<'_>>) -> Option<OrderedSelection> {
    match stored {
        Some(stored) => reader.edges(&stored.edges, &stored.native),
        None => Some(reader.unread_picks("the edges")),
    }
}

fn edge_set(edges: OrderedSelection, size: Option<FilletSize>) -> FilletSet {
    FilletSet::Edges {
        edges,
        section: FilletSection {
            size,
            profile: None,
            weight: None,
        },
        spine: None,
        hold: [None, None],
    }
}

/// The radius of a fillet of one radius: its one dimension, or the first of
/// several.
fn radius(reader: &mut Reader<'_>) -> Option<FilletSize> {
    let dimensions = reader.dimensions();
    let dimension = match &dimensions[..] {
        [dimension] => Some(dimension),
        many => many
            .iter()
            .find(|(name, _)| name == "D1" && !variable_fillet(reader.record)),
    };
    let radius = dimension
        .and_then(|(name, text)| Some((name, parse_positive_dimension_length_mm(text)?)))
        .map(|(name, value)| FilletSize::Radius(reader.dimension(name, Quantity::LENGTH, value)));
    if radius.is_none() {
        reader.unread("the radius of a fillet");
    }
    radius
}

/// The sets of a variable fillet, one for each group of edges that share
/// their radii.
fn variable_sets(reader: &mut Reader<'_>, stored: &StoredEdges<'_>) -> Option<Vec<FilletSet>> {
    stored
        .radii
        .iter()
        .map(|(group, radii)| {
            let edges = group.iter().map(|&edge| &stored.edges[edge]);
            let edges = reader.edges(edges, &stored.native)?;
            let points = radii
                .iter()
                .map(|station| value_station(reader, station))
                .collect::<Option<Vec<_>>>()?;
            let size = FilletSize::Variable(Stations {
                points,
                law: None,
                chain_start: None,
            });
            Some(edge_set(edges, Some(size)))
        })
        .collect()
}

fn value_station(
    reader: &mut Reader<'_>,
    station: &RadiusStation,
) -> Option<ValueStation<NonNegativeLength>> {
    let radius = NonNegativeLength::from(station.radius);
    Some(ValueStation {
        at: StationAt::Parameter {
            along: Along::Chain {},
            fraction: Some(Dimension::Literal(Fraction::new(station.position)?)),
        },
        value: Some(reader.dimension(&station.dimension, Quantity::LENGTH, radius)),
    })
}

pub(super) fn chamfer(mut reader: Reader<'_>) -> Option<FeatureOperation> {
    let stored = reader.context.read.edges(reader.record);
    let edges = match &stored {
        Some(stored) => reader.edges(&stored.edges, &stored.native)?,
        None => reader.unread_picks("the edges"),
    };
    let size = chamfer_size(&mut reader);
    Some(FeatureOperation::Chamfer(Box::new(Chamfer {
        sets: vec![ChamferSet {
            edges,
            size,
            reference: None,
            flip: None,
            measure: None,
        }],
        controls: controls(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

fn chamfer_size(reader: &mut Reader<'_>) -> Option<ChamferSize> {
    let dimensions = reader.dimensions();
    let mut lengths = Vec::new();
    let mut angles = Vec::new();
    for (name, text) in &dimensions {
        if let Some(angle) = parse_bounded_angle_rad(text) {
            angles.push((name, angle));
        } else if let Some(length) = parse_positive_dimension_length_mm(text) {
            lengths.push((name, length));
        }
    }
    let size = match (&lengths[..], &angles[..]) {
        (&[(name, length)], []) if dimensions.len() == 1 => {
            ChamferSize::Distance(reader.dimension(name, Quantity::LENGTH, length))
        }
        (&[(name, length)], &[(angle_name, angle)]) if dimensions.len() == 2 => {
            reader.unread("the reference face and the flip of a chamfer");
            ChamferSize::DistanceAngle {
                distance: Some(reader.dimension(name, Quantity::LENGTH, length)),
                angle: Some(reader.dimension(angle_name, Quantity::ANGLE, angle)),
            }
        }
        (&[(first, first_length), (second, second_length)], []) if dimensions.len() == 2 => {
            reader.unread("the reference face and the flip of a chamfer");
            ChamferSize::Distances {
                first: Some(reader.dimension(first, Quantity::LENGTH, first_length)),
                second: Some(reader.dimension(second, Quantity::LENGTH, second_length)),
            }
        }
        _ => {
            reader.unread("the size of a chamfer");
            return None;
        }
    };
    Some(size)
}
