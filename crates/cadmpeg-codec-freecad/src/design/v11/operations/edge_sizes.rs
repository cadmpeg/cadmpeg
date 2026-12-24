// SPDX-License-Identifier: Apache-2.0
//! `Part` fillets and chamfers whose edges differ in size.
//!
//! The properties state two radii of an edge and not the end that each one is
//! at: the stored result does (`shown`). A radius law that the result does not
//! show keeps its two values as a native option.

mod shown;

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSet, ChamferSize, Fillet, FilletSection, FilletSet,
    FilletSize, StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::scalar::{Fraction, NonNegativeLength, PositiveLength};

use crate::design::edge_sizes::{ReadEdgeSizes, ReadSizedEdges};
use crate::design::operand::ReadEdges;

use self::shown::Shown;
use super::dressup::edges;
use super::{Dimension, FeatureOperation, Length, LossNote, NativeOption, NativeOptions, Stating};

/// The design fillet of `read`, and whether a stored operand is not in it.
pub(super) fn fillet(
    read: &ReadEdgeSizes,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let mut kept = Vec::new();
    let varies = read.sets.iter().any(|set| set.sizes[0] != set.sizes[1]);
    let shown = stating
        .context
        .features
        .get(stating.feature)
        .filter(|_| varies)
        .and_then(|feature| Shown::of(stating.context.geometry, &feature.outputs));
    let mut sets = Vec::new();
    for set in &read.sets {
        let edges: OrderedSelection = edges(&set.edges, stating, &mut dropped);
        let size = if set.sizes[0] == set.sizes[1] {
            FilletSize::Radius(Dimension::Literal(set.sizes[0]))
        } else {
            let law = shown
                .as_ref()
                .and_then(|shown| shown.radii(set))
                .and_then(|radii| stations(&edges, radii));
            law.map_or_else(
                || {
                    kept.push(stored_values(set));
                    FilletSize::Native(cadmpeg_core::nonblank_literal!("fcstd:Edges"))
                },
                FilletSize::Variable,
            )
        };
        sets.push(FilletSet::Edges {
            edges,
            section: FilletSection {
                size: Some(size),
                profile: None,
                weight: None,
            },
            spine: None,
            hold: [None, None],
        });
    }
    let mut native_options = NativeOptions::new();
    if !kept.is_empty() {
        dropped.push("end of the edge that each of its two radii is at");
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Edges"),
            NativeOption::List(kept),
        );
    }
    note(dropped, stating, losses);
    let operation = FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        controls: BlendControls::default(),
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The design chamfer of `read`, and whether a stored operand is not in it.
pub(super) fn chamfer(
    read: &ReadEdgeSizes,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let sets = read
        .sets
        .iter()
        .map(|set| {
            let [first, second] = set.sizes.map(Dimension::Literal);
            ChamferSet {
                edges: edges(&set.edges, stating, &mut dropped),
                size: Some(if set.sizes[0] == set.sizes[1] {
                    ChamferSize::Distance(first)
                } else {
                    ChamferSize::Distances {
                        first: Some(first),
                        second: Some(second),
                    }
                }),
                reference: None,
                flip: Some(Dimension::Literal(false)),
                measure: None,
            }
        })
        .collect();
    note(dropped, stating, losses);
    let operation = FeatureOperation::Chamfer(Box::new(Chamfer {
        sets,
        controls: BlendControls::default(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// One loss per kind of operand, however many sets lack it.
fn note(mut dropped: Vec<&'static str>, stating: &Stating<'_>, losses: &mut Vec<LossNote>) {
    dropped.sort_unstable();
    dropped.dedup();
    stating.note(&dropped, losses);
}

/// The radius law of the one edge `edge`: `radii` at its start and its end.
fn stations(
    edge: &OrderedSelection,
    radii: [PositiveLength; 2],
) -> Option<Stations<NonNegativeLength>> {
    let points = [0.0, 1.0]
        .into_iter()
        .zip(radii)
        .map(|(at, radius)| {
            Some(ValueStation {
                at: StationAt::Parameter {
                    along: Along::Edge(edge.clone()),
                    fraction: Some(Dimension::Literal(Fraction::new(at)?)),
                },
                value: Some(Dimension::Literal(NonNegativeLength::from(radius))),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Stations {
        points,
        law: None,
        chain_start: None,
    })
}

/// The number of the edge of `set` and its two radii, as the file stores them.
fn stored_values(set: &ReadSizedEdges) -> NativeOption {
    let numbers = match &set.edges {
        ReadEdges::Named {
            numbers: Some((_, numbers)),
            ..
        } => numbers.as_slice(),
        ReadEdges::Named { numbers: None, .. } | ReadEdges::All(_) => &[],
    };
    let radii = set
        .sizes
        .map(|size| NativeOption::Length(Dimension::Literal(Length::from(size))));
    NativeOption::List(
        numbers
            .iter()
            .map(|number| NativeOption::Integer(Dimension::Literal(i64::from(*number))))
            .chain(radii)
            .collect(),
    )
}
