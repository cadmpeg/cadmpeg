// SPDX-License-Identifier: Apache-2.0
//! `Part` fillets and chamfers whose edges differ in size.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSize, Fillet, FilletSection, FilletSet, FilletSize,
    StationAt, Stations, ValueStation,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::scalar::{Fraction, NonNegativeLength, PositiveLength};

use crate::design::edge_sizes::ReadEdgeSizes;

use super::dressup::{chamfer_sets, edges};
use super::{Dimension, FeatureOperation, LossNote, Stating};

/// The design fillet of `read`, and whether a stored operand is not in it. The
/// first of two radii is at the start of the edge.
pub(super) fn fillet(
    read: &ReadEdgeSizes,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let mut sets = Vec::new();
    for set in &read.sets {
        let edges: OrderedSelection = edges(&set.edges, stating, &mut dropped);
        let size = if set.sizes[0] == set.sizes[1] {
            Some(FilletSize::Radius(Dimension::Literal(set.sizes[0])))
        } else {
            stations(&edges, set.sizes).map(FilletSize::Variable)
        };
        sets.push(FilletSet::Edges {
            edges,
            section: FilletSection {
                size,
                profile: None,
                weight: None,
            },
            spine: None,
            hold: [None, None],
        });
    }
    note(dropped, stating, losses);
    let operation = FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        controls: BlendControls::default(),
        native_options: NativeOptions::new(),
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
    let mut sets = Vec::new();
    for set in &read.sets {
        let [first, second] = set.sizes.map(Dimension::Literal);
        let size = if set.sizes[0] == set.sizes[1] {
            ChamferSize::Distance(first)
        } else {
            ChamferSize::Distances {
                first: Some(first),
                second: Some(second),
            }
        };
        sets.extend(chamfer_sets(
            &set.edges,
            set.against.as_deref(),
            &size,
            false,
            stating,
            &mut dropped,
        ));
    }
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
