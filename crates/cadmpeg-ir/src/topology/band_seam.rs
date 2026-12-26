// SPDX-License-Identifier: Apache-2.0
//! The seam that makes one loop of the two rings of a band face.

use super::{Coedge, CoedgeId, Edge, LoopId, LoopRing, LoopRingError, Sense};

/// A seam edge between the two rings of a band face, its two uses, and the
/// loop that they and the rings make.
#[derive(Debug, Clone)]
pub struct BandSeam {
    /// The seam edge, from the vertex of the first ring to that of the second.
    pub edge: Edge,
    /// The use after the first ring, along the edge, and the use after the
    /// second ring, against it.
    pub coedges: [Coedge; 2],
    /// The first ring, the seam, the second ring and the seam back.
    pub ring: LoopRing,
}

impl BandSeam {
    /// Joins the rings, each one closed coedge, with `edge` in the loop
    /// `owner`. The rings must run opposite ways about the axis of the band:
    /// two rings that run the same way make a loop that turns twice.
    ///
    /// # Errors
    ///
    /// An identity that occurs twice among the rings and the uses of the seam.
    pub fn new(
        owner: &LoopId,
        [first, second]: [&CoedgeId; 2],
        edge: Edge,
        [forward, reversed]: [CoedgeId; 2],
    ) -> Result<Self, LoopRingError> {
        let ring = LoopRing::new(
            vec![
                first.clone(),
                forward.clone(),
                second.clone(),
                reversed.clone(),
            ],
            Vec::new(),
        )?;
        let seam_use = |id: CoedgeId, partner: CoedgeId, sense| Coedge {
            id,
            owner_loop: owner.clone(),
            edge: edge.id.clone(),
            radial_next: partner,
            sense,
            use_curve: None,
            pcurves: Vec::new(),
        };
        let coedges = [
            seam_use(forward.clone(), reversed.clone(), Sense::Forward),
            seam_use(reversed, forward, Sense::Reversed),
        ];
        Ok(Self {
            edge,
            coedges,
            ring,
        })
    }
}
