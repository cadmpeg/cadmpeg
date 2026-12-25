use crate::families::e5::decode::drop_unowned_e5_constructions;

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
