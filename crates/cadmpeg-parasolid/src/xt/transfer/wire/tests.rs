// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::annotations::{AnnotationBuilder, StreamHandle};
use cadmpeg_ir::document::CadIr;

use super::{attach_wire_topology, StreamWire};
use crate::xt::identity::{ParasolidAnnotationProfile, ParasolidIdentityProfile, XtProfiles};
use crate::xt::issue::XtLoss;

#[test]
fn a_stream_that_transfers_no_wire_reports_what_it_drops() {
    let mut ir = CadIr::empty();
    let losses = attach_wire_topology(
        &mut ir,
        &mut AnnotationBuilder::new(),
        XtProfiles::new(
            &ParasolidIdentityProfile::new("test"),
            &ParasolidAnnotationProfile,
        ),
        &[(
            StreamHandle::new(cadmpeg_ir::stream_name!("test:container")),
            StreamWire {
                ordinal: 0,
                bodies: Vec::new(),
                dropped_bodies: 1,
                dropped_edges: 2,
                dropped_vertices: 0,
            },
        )],
    )
    .expect("the wires attach");
    assert_eq!(losses.len(), 1);
    assert!(matches!(
        losses[0],
        XtLoss::WireTopologyNotTransferred {
            stream: 0,
            bodies: 1,
            edges: 2,
            vertices: 0,
        }
    ));
    assert!(ir.geometry.bodies.is_empty());
}
