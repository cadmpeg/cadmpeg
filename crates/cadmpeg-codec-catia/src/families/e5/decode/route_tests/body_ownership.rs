use crate::families::e5::tests::e5_loop_members;

use crate::families::e5::decode::{drop_unowned_e5_constructions, resolve_e5_ownership};

use crate::families::e5::graph::E5Loop;

use crate::families::e5::graph::E5Face;

use crate::families::e5::graph::E5OrientedMember;

use crate::families::e5::graph::E5Edge;

use crate::families::e5::graph::E5Topology;

#[test]
fn faces_sharing_an_edge_form_one_body_component() {
    use cadmpeg_core::decode::DecodeArena;
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_core::decode::DecodePolicy;
    use std::collections::BTreeMap;
    let face = |record_id| E5Face {
        record_id,
        surface: 100 + record_id,
        trailer_sign: crate::families::e5::graph::Sign::Positive,
        loops: vec![E5Loop {
            record_id: 200 + record_id,
            surface: 100 + record_id,
            members: e5_loop_members(&[300 + record_id], &[10], &[false]),
            oriented_members: Some(vec![E5OrientedMember {
                serialized_index: 0,
                reversed: false,
            }]),
            outer: true,
            absolute_orientation: crate::families::e5::graph::Sign::Positive,
        }],
    };
    let topology = E5Topology {
        bodies: vec![crate::families::e5::graph::E5Body {
            record_id: 500,
            skin: false,
            faces: [1, 2]
                .map(|record_id| crate::families::e5::graph::E5BodyFace {
                    record_id,
                    orientation: crate::families::e5::graph::Sign::Positive,
                })
                .into(),
        }],
        faces: vec![face(1), face(2)],
        edges: [(
            10,
            E5Edge {
                support: 20,
                start_vertex: 30,
                end_vertex: 31,
                parameter_start: 40,
                parameter_end: 41,
            },
        )]
        .into(),
        pcurves: BTreeMap::new(),
        bounds: BTreeMap::new(),
        curve_supports: BTreeMap::new(),
        vertex_refs: Vec::new(),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[0], &arena, &policy).expect("fixture fits input limit");
    let ownership = resolve_e5_ownership(&ctx, &topology)
        .expect("resolve E5 ownership")
        .expect("connected body plan");
    assert_eq!(ownership.bodies[0].components, vec![vec![1, 2]]);
}

#[test]
fn a_dropped_procedural_surface_drops_its_construction() {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::AnnotationBuilder;

    let stream = crate::test_support::test_e5::e5_d8_rolling_ball_stream();
    let jets = crate::families::e5::records::e5_rolling_ball_jets(&stream);
    let definition = jets[0].definition().expect("rolling-ball definition");
    let ids = ["dropped", "kept"].map(|name| {
        ProceduralSurfaceId::mint(format!("catia:e5:procedural-surf#{name}"))
            .expect("construction identity")
    });
    let mut ir = CadIr::empty();
    for id in &ids {
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            id.clone(),
            definition.clone(),
            None,
        ));
    }
    let dropped = [Surface {
        id: SurfaceId::mint("catia:e5:surf#dropped".to_owned()).expect("surface identity"),
        geometry: SurfaceGeometry::Procedural {
            construction: ids[0].clone(),
            cache: None,
        },
        source_object: None,
    }];
    drop_unowned_e5_constructions(&mut ir, &mut AnnotationBuilder::new(), &dropped);
    let kept: Vec<_> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|procedural| &procedural.id)
        .collect();
    assert_eq!(kept, [&ids[1]]);
}
