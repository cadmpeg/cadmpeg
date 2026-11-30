// SPDX-License-Identifier: Apache-2.0
//! Selections of the operands of projected features.

use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::features::evaluation::{
    HistoricalEdgeGeometry, HistoricalFaceGeometry, HistoricalFaceSurface,
};
use cadmpeg_ir::geometry::InlineSurface;

pub(super) type Projected<T> = Result<T, &'static str>;

pub(super) fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
    }
}

pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Projected<Selection<O>> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks)?),
        native: None,
    })
}

pub(super) fn unread<O: MemberOrder>(native: Option<&str>) -> Projected<Selection<O>> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: native
            .map(|text| {
                vec![text.to_owned()]
                    .try_into()
                    .map_err(|_| "blank native selection")
            })
            .transpose()?,
    })
}

pub(super) fn unread_empty<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

/// The geometry that an input state holds for an edge.
pub(super) fn edge_witness(sample: &HistoricalEdgeGeometry) -> Witness {
    Witness {
        point: Some(sample.interior),
        direction: sample.tangent,
        endpoints: sample
            .start
            .zip(sample.end)
            .map(|(start, end)| [start, end]),
        ..Witness::default()
    }
}

/// The geometry that an input state holds for a face.
pub(super) fn face_witness(sample: &HistoricalFaceGeometry) -> Witness {
    let surface = match &sample.surface {
        HistoricalFaceSurface::Plane(value) => InlineSurface::Plane(*value),
        HistoricalFaceSurface::Cylinder(value) => InlineSurface::Cylinder(*value),
        HistoricalFaceSurface::Cone(value) => InlineSurface::Cone(*value),
        HistoricalFaceSurface::Sphere(value) => InlineSurface::Sphere(*value),
        HistoricalFaceSurface::Torus(value) => InlineSurface::Torus(*value),
        HistoricalFaceSurface::Nurbs(value) => InlineSurface::Nurbs(value.clone()),
    };
    Witness {
        surface: Some(surface),
        ..Witness::default()
    }
}
