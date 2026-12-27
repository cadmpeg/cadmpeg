// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use super::{design_findings, with};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::Form;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::subd::{SubdEdge, SubdEdgeTag};

#[test]
fn a_form_cage_meets_the_subdivision_scheme_rules() {
    let form = |intervals: [f64; 2]| {
        let mut cage = Topology::default();
        let mut subd = cadmpeg_ir::examples::directed_subd_sum()
            .unwrap()
            .geometry
            .subds
            .remove(0);
        subd.cage
            .edit_edges(|edges| {
                edges[0] = SubdEdge::new(
                    [0, 1],
                    [0.25, 0.75],
                    SubdEdgeTag::Crease,
                    Some(intervals[0]),
                    [0.125, 0.875],
                )?;
                edges[1] = SubdEdge::new(
                    [1, 2],
                    [0.0, 0.5],
                    SubdEdgeTag::SmoothX,
                    Some(intervals[1]),
                    [0.25, 0.75],
                )?;
                Ok(())
            })
            .unwrap();
        let subd_id = subd.id.as_str().to_owned();
        cage.subds.push(subd);
        let ir = with(FeatureOperation::Form(Box::new(Form {
            cage,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })));
        (ir, subd_id)
    };
    let (ir, subd_id) = form([1.0, 1.0]);
    assert!(design_findings(&ir).iter().all(|finding| {
        finding.rule.as_str() != "topology.catmull-clark-cage-edges-state-different"
    }));
    let (ir, subd_id_two) = form([1.0, 2.0]);
    assert_eq!(subd_id, subd_id_two);
    assert!(design_findings(&ir).iter().any(|finding| {
        finding.rule.as_str() == "topology.catmull-clark-cage-edges-state-different"
            && finding.message.contains(&subd_id)
    }));
}
