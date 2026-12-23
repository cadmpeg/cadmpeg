// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
use cadmpeg_ir::geometry::{ProceduralSurface, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use crate::{export::write_step, loss::StepLossCode, StepCodec, StepSchema, StepWriteOptions};

fn offset(ir: &mut CadIr, support: SurfaceId, distance: f64) -> Surface {
    let index = ir.geometry.procedural_surfaces.len();
    let construction =
        ProceduralSurfaceId::mint(format!("test:model:construction#offset-{index}")).unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Offset(OffsetSurfaceConstruction::neutral(
            support,
            FiniteReal::new(distance).unwrap(),
        )),
        None,
    ));
    Surface {
        id: SurfaceId::mint(format!("test:model:surface#offset-{index}")).unwrap(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    }
}

fn swept_subset(ir: &mut CadIr, index: usize) -> Surface {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::surface_payloads::{
        ExtrusionSurfaceConstruction, SubsetSurfaceConstruction,
    };
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::Point3;

    let support = ir.geometry.surfaces[index].id.clone();
    let Some(SolvedSurfaceGeometry::Plane(plane)) = ir.geometry.surfaces[index].geometry.solved()
    else {
        panic!("cube plane");
    };
    let origin = plane.origin().get();
    let reference = *plane.frame().reference().as_raw();
    let direction = *plane.frame().binormal().as_raw();
    let shifted = Point3::new(
        origin.x - 2.0 * reference.x - 3.0 * direction.x,
        origin.y - 2.0 * reference.y - 3.0 * direction.y,
        origin.z - 2.0 * reference.z - 3.0 * direction.z,
    );
    let directrix = CurveId::mint(format!("test:model:curve#sweep-{index}")).unwrap();
    ir.geometry.curves.push(Curve {
        id: directrix.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(shifted, reference).unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    ir.geometry
        .add_procedural_surface(
            &support,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint(format!("test:model:construction#sweep-{index}"))
                    .unwrap(),
                ProceduralSurfaceDefinition::Extrusion(
                    ExtrusionSurfaceConstruction::try_new(directrix, None, direction, None, None)
                        .unwrap(),
                ),
                None,
            ),
        )
        .unwrap();
    let SurfaceGeometry::Procedural { cache, .. } = &mut ir.geometry.surfaces[index].geometry
    else {
        panic!("sweep owner");
    };
    *cache = Some(SolvedSurfaceGeometry::Unknown { record: None });
    let construction =
        ProceduralSurfaceId::mint(format!("test:model:construction#subset-{index}")).unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Subset(
            SubsetSurfaceConstruction::try_new(support, [[2.0, 4.0], [3.0, 5.0]], None, None, None)
                .unwrap(),
        ),
        None,
    ));
    Surface {
        id: SurfaceId::mint(format!("test:model:surface#subset-{index}")).unwrap(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    }
}

#[test]
fn neutral_offsets_preserve_a_closed_cube_in_each_schema() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    for index in 0..ir.geometry.surfaces.len() {
        let support = ir.geometry.surfaces[index].clone();
        let subset = swept_subset(&mut ir, index);
        let inner = offset(&mut ir, subset.id.clone(), -2.0);
        let outer = offset(&mut ir, inner.id.clone(), 2.0);
        for face in &mut ir.geometry.faces {
            if face.surface == support.id {
                face.surface = outer.id.clone();
            }
        }
        ir.geometry.surfaces.extend([subset, inner, outer]);
    }
    ir.finalize();
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap214,
        StepSchema::Ap242Edition3,
    ] {
        let mut bytes = Vec::new();
        let report = write_step(&ir, &mut bytes, schema, &StepWriteOptions::default()).unwrap();
        assert!(
            !report.losses.iter().any(|loss| {
                loss.code == StepLossCode::GeometryCarrierNotWritten.kind()
                    || loss.code == StepLossCode::ShellOmittedUnclassifiedFace.kind()
            }),
            "{:?}",
            report.losses
        );
        let text = std::str::from_utf8(&bytes).unwrap();
        assert_eq!(text.matches("OFFSET_SURFACE(").count(), 12);
        assert_eq!(text.matches("SURFACE_OF_LINEAR_EXTRUSION(").count(), 6);
        assert_eq!(text.matches("RECTANGULAR_TRIMMED_SURFACE(").count(), 6);
        assert_eq!(text.matches(",2.,4.,3.,5.,.T.,.T.)").count(), 6);
        assert_eq!(text.matches(",.U.)").count(), 12);
        assert!(text.contains(",-2.,.U.)"));
        assert!(text.contains(",2.,.U.)"));
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 1);
        assert_eq!(text.matches("CLOSED_SHELL(").count(), 1);
        assert!(!text.contains("OPEN_SHELL("));
        let decoded = StepCodec::default()
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap()
            .into_parts()
            .0;
        assert_eq!(decoded.geometry.faces.len(), 6);
        assert_eq!(decoded.geometry.bodies.len(), 1);
        assert_eq!(
            decoded
                .geometry
                .procedural_surfaces
                .iter()
                .filter(|surface| {
                    matches!(
                        surface.definition(),
                        ProceduralSurfaceDefinition::ParallelOffset(_)
                    )
                })
                .count(),
            12
        );
    }
}

#[test]
fn tangent_extended_offset_keeps_its_unwritten_loss() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let support = ir.geometry.surfaces[0].id.clone();
    let surface = offset(&mut ir, support.clone(), 1.0);
    let construction = ir.geometry.procedural_surfaces.last_mut().unwrap();
    *construction = ProceduralSurface::new(
        construction.id.clone(),
        ProceduralSurfaceDefinition::Offset(
            OffsetSurfaceConstruction::neutral(support, FiniteReal::new(1.0).unwrap())
                .with_linear_support_extension(true),
        ),
        None,
    );
    ir.geometry.faces[0].surface = surface.id.clone();
    ir.geometry.surfaces.push(surface);
    ir.finalize();
    let mut bytes = Vec::new();
    let report = write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .unwrap();
    assert!(!std::str::from_utf8(&bytes)
        .unwrap()
        .contains("OFFSET_SURFACE("));
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::GeometryCarrierNotWritten.kind()));
}

#[test]
fn a_tangent_extended_offset_of_a_linear_sweep_is_written_as_an_offset() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
    use cadmpeg_ir::ids::CurveId;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let Some(SolvedSurfaceGeometry::Plane(plane)) = ir.geometry.surfaces[0].geometry.solved()
    else {
        panic!("cube plane");
    };
    let origin = plane.origin().get();
    let reference = *plane.frame().reference().as_raw();
    let direction = *plane.frame().binormal().as_raw();
    let directrix = CurveId::mint("test:model:curve#directrix".to_owned()).unwrap();
    ir.geometry.curves.push(Curve {
        id: directrix.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(origin, reference).unwrap(),
        )),
        parameter_range: None,
        source_object: None,
    });
    let support = ir.geometry.surfaces[0].id.clone();
    ir.geometry
        .add_procedural_surface(
            &support,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("test:model:construction#sweep".to_owned()).unwrap(),
                ProceduralSurfaceDefinition::LinearSweep(
                    LinearSweepSurfaceConstruction::try_new(directrix, direction).unwrap(),
                ),
                None,
            ),
        )
        .unwrap();
    let surface = offset(&mut ir, support.clone(), 1.0);
    let construction = ir.geometry.procedural_surfaces.last_mut().unwrap();
    *construction = ProceduralSurface::new(
        construction.id.clone(),
        ProceduralSurfaceDefinition::Offset(
            OffsetSurfaceConstruction::neutral(support, FiniteReal::new(1.0).unwrap())
                .with_linear_support_extension(true),
        ),
        None,
    );
    ir.geometry.faces[0].surface = surface.id.clone();
    ir.geometry.surfaces.push(surface);
    ir.finalize();
    let mut bytes = Vec::new();
    write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.contains("OFFSET_SURFACE("));
    assert!(text.contains("SURFACE_OF_LINEAR_EXTRUSION("));
}

#[test]
fn nested_offsets_follow_the_written_support_normal() {
    use cadmpeg_ir::geometry::analytic::SphereSurface;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut ir = CadIr::empty();
    let support = SurfaceId::mint("test:model:surface#sphere").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                -8.0,
            )
            .unwrap(),
        )),
        source_object: None,
    });
    let inner = offset(&mut ir, support, -2.0);
    let outer = offset(&mut ir, inner.id.clone(), -3.0);
    ir.geometry.surfaces.extend([inner, outer]);
    ir.finalize();
    let mut bytes = Vec::new();
    let report = write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .unwrap();
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::GeometryCarrierNotWritten.kind()));
    let text = std::str::from_utf8(&bytes).unwrap();
    let offsets: Vec<_> = text
        .lines()
        .filter(|line| line.contains("OFFSET_SURFACE("))
        .collect();
    assert_eq!(offsets.len(), 2);
    assert!(offsets[0].contains(",2.,.U.)"));
    assert!(offsets[1].contains(",3.,.U.)"));
}

#[test]
fn subset_endpoint_order_supplies_missing_senses() {
    use cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction;

    let mut ir = CadIr::empty();
    let support = cadmpeg_ir::examples::unit_cube()
        .unwrap()
        .geometry
        .surfaces
        .remove(0);
    let construction = ProceduralSurface::new(
        ProceduralSurfaceId::mint("test:model:construction#subset").unwrap(),
        ProceduralSurfaceDefinition::Subset(
            SubsetSurfaceConstruction::try_new(
                support.id.clone(),
                [[4.0, 2.0], [3.0, 5.0]],
                None,
                None,
                None,
            )
            .unwrap(),
        ),
        None,
    );
    ir.geometry.surfaces.push(support);
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint("test:model:surface#subset").unwrap(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.id.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(construction);
    ir.finalize();
    let mut bytes = Vec::new();
    let report = write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .unwrap();
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::GeometryCarrierNotWritten.kind()));
    assert!(std::str::from_utf8(&bytes)
        .unwrap()
        .contains(",4.,2.,3.,5.,.F.,.T.)"));
}
