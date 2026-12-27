// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::ids::{BodyId, RegionId, ShellId, SubdId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::subd::{
    SubdEdge, SubdEdgeTag, SubdEdgeUse, SubdFace, SubdScheme, SubdSurface, SubdVertex,
    SubdVertexTag,
};
use cadmpeg_ir::CadIr;

#[test]
fn subd_round_trip_and_directed_ring_validation() {
    let mut ir = CadIr::empty();
    let surface = SubdSurface {
        id: SubdId::mint("synthetic:subd:surface#0").expect("valid identity"),
        scheme: SubdScheme::CatmullClark,
        source_object: None,
        cage: cadmpeg_ir::subd::SubdCage::new(
            vec![
                SubdVertex::new(Point3::new(0.0, 0.0, 0.0), SubdVertexTag::Smooth, None).unwrap(),
                SubdVertex::new(Point3::new(1.0, 0.0, 0.0), SubdVertexTag::Smooth, None).unwrap(),
                SubdVertex::new(Point3::new(0.0, 1.0, 0.0), SubdVertexTag::Smooth, None).unwrap(),
            ],
            vec![
                SubdEdge::new([0, 1], [0.0, 0.25], SubdEdgeTag::Smooth, None, [1.0, 1.0]).unwrap(),
                SubdEdge::new([1, 2], [0.25, 0.0], SubdEdgeTag::SmoothX, None, [1.0, 1.0]).unwrap(),
                SubdEdge::new([2, 0], [0.0, 0.0], SubdEdgeTag::Smooth, None, [1.0, 1.0]).unwrap(),
            ],
            vec![SubdFace::from_edge_uses(vec![
                SubdEdgeUse {
                    edge: 0,
                    reversed: false,
                },
                SubdEdgeUse {
                    edge: 1,
                    reversed: false,
                },
                SubdEdgeUse {
                    edge: 2,
                    reversed: false,
                },
            ])
            .unwrap()],
            Vec::new(),
        )
        .unwrap(),
    };
    ir.geometry.push_cage_object(
        surface,
        BodyId::mint("synthetic:subd:body#0").unwrap(),
        RegionId::mint("synthetic:subd:region#0").unwrap(),
        ShellId::mint("synthetic:subd:shell#0").unwrap(),
    );
    cadmpeg_ir::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .is_ok());
    let parsed = CadIr::from_json(&ir.to_canonical_json().unwrap()).unwrap();
    assert_eq!(parsed, ir);
    let wire = json::to_value(&ir.geometry.subds[0]).unwrap();
    assert!(wire.get("vertices").is_none());
    assert_eq!(wire["cage"]["vertices"].as_array().unwrap().len(), 3);
    assert_eq!(wire["cage"]["edges"].as_array().unwrap().len(), 3);
    assert_eq!(
        wire["cage"]["faces"][0]["sides"].as_array().unwrap().len(),
        3
    );
    assert_eq!(
        json::to_value(SubdEdgeTag::SmoothX).unwrap(),
        cadmpeg_core::json!("smooth_x")
    );
    let cage = &ir.geometry.subds[0].cage;
    let mut edges: Vec<_> = cage.faces()[0].edge_uses().copied().collect();
    edges[1].reversed = true;
    assert!(cadmpeg_ir::subd::SubdCage::new(
        cage.vertices().to_vec(),
        cage.edges().to_vec(),
        vec![SubdFace::from_edge_uses(edges).unwrap()],
        Vec::new(),
    )
    .is_err());
}
