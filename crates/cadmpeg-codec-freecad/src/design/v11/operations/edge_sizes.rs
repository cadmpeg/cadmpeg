// SPDX-License-Identifier: Apache-2.0
//! `Part` fillets and chamfers whose edges differ in size.

use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Chamfer, ChamferSize, Fillet, FilletSection, FilletSet, FilletSize,
    Stations,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

use crate::design::edge_sizes::ReadEdgeSizes;

use super::dressup::{chamfer_sets, edges};
use super::{Dimension, FeatureOperation, LossNote, Stating};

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
            Some(FilletSize::Variable(stations(&edges, set.sizes)))
        };
        sets.push(FilletSet::Edges {
            edges,
            section: FilletSection {
                size,
                ..FilletSection::new()
            },
            spine: None,
            hold: [None, None],
        });
    }
    note(dropped, stating, losses);
    let operation = FeatureOperation::Fillet(Box::new(Fillet {
        sets,
        ..Fillet::new(BlendControls::default())
    }));
    (operation, false)
}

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
        ..Chamfer::new(BlendControls::default())
    }));
    (operation, false)
}

fn note(mut dropped: Vec<&'static str>, stating: &Stating<'_>, losses: &mut Vec<LossNote>) {
    dropped.sort_unstable();
    dropped.dedup();
    stating.note(&dropped, losses);
}

fn stations(edge: &OrderedSelection, radii: [PositiveLength; 2]) -> Stations<NonNegativeLength> {
    let ends = radii.map(|radius| Some(Dimension::Literal(NonNegativeLength::from(radius))));
    Stations::between(Along::Edge(edge.clone()), ends)
}
