// SPDX-License-Identifier: Apache-2.0
//! Parameter-lane equivalence for offset supports.

use crate::decode::support_uv::{
    complete_parameterization_equivalent_support_uv, parameterization_equivalent_surfaces,
};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::Point2;
use cadmpeg_test_support::edit;

#[test]
fn equivalent_offset_supports_share_a_complete_parameter_lane() {
    use cadmpeg_ir::geometry::{ProceduralCurve, ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let supports = [
        SurfaceId::mint("test:model:entity#support-a").expect("identity grammar"),
        SurfaceId::mint("test:model:entity#support-b").expect("identity grammar"),
    ];
    for support in &supports {
        ir.geometry.surfaces.push(Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
            native_ref: None,
        });
    }
    let offsets = [
        SurfaceId::mint("test:model:entity#offset-a").expect("identity grammar"),
        SurfaceId::mint("test:model:entity#offset-b").expect("identity grammar"),
    ];
    for (ordinal, (surface, support)) in offsets.iter().zip(&supports).enumerate() {
        let construction =
            ProceduralSurfaceId::mint(format!("test:model:entity#offset-construction-{ordinal}"))
                .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
            native_ref: None,
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                    support.clone(),
                    30.0,
                    cadmpeg_ir::geometry::surface_payloads::OffsetAsm {
                        u_sense: Some(0),
                        v_sense: Some(0),
                        linear_support_extension: Some(false),
                        extension: cadmpeg_ir::geometry::OffsetExtension::Legacy {
                            flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                            cache: None,
                        },
                    },
                )
                .unwrap(),
            ),
            None,
        ));
    }
    let carrier = CurveId::mint("test:model:entity#curve").expect("identity grammar");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: carrier.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        source_object: None,
        native_ref: None,
    });
    let _attached = ir.geometry.add_procedural_curve(
        &carrier,
        ProceduralCurve::new(
            ProceduralCurveId::mint("test:model:entity#intersection").expect("identity grammar"),
            ProceduralCurveDefinition::Intersection {
                context:
                    cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::try_new(
                        [
                            cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                surface: Some(offsets[0].clone()),
                                pcurve: None,
                            },
                            cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                surface: Some(offsets[1].clone()),
                                pcurve: Some(
                                    PcurveGeometry::Line(
                                        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                                            Point2::new(1.0, 2.0),
                                            Point2::new(3.0, 4.0),
                                        )
                                        .unwrap(),
                                    )
                                    .into(),
                                ),
                            },
                        ],
                        [0.0, 1.0],
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap(),
                discontinuity_flag: false,
                cache: None,
            },
        ),
    );

    assert!(parameterization_equivalent_surfaces(
        &ir,
        &offsets[0],
        &offsets[1]
    ));
    complete_parameterization_equivalent_support_uv(&mut ir).expect("equivalent support copy");
    let ProceduralCurveDefinition::Intersection { context, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        panic!("intersection");
    };
    assert_eq!(context.sides()[0].pcurve, context.sides()[1].pcurve);

    ir.geometry.procedural_surfaces[1].edit_definition(|definition| {
        if let ProceduralSurfaceDefinition::Offset(definition_payload) = definition {
            {
                let replacement = true;
                edit::replace(definition_payload, |previous| {
                    let mut asm = previous.asm().expect("stated ASM form").to_raw();
                    asm.linear_support_extension = Some(replacement);
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        previous.support().clone(),
                        previous.distance().get(),
                        asm,
                    )
                })
                .unwrap();
            };
        }
    });
    assert!(!parameterization_equivalent_surfaces(
        &ir,
        &offsets[0],
        &offsets[1]
    ));
    ir.geometry.procedural_surfaces[1].edit_definition(|definition| {
        if let ProceduralSurfaceDefinition::Offset(definition_payload) = definition {
            {
                let replacement = false;
                edit::replace(definition_payload, |previous| {
                    let mut asm = previous.asm().expect("stated ASM form").to_raw();
                    asm.linear_support_extension = Some(replacement);
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        previous.support().clone(),
                        previous.distance().get(),
                        asm,
                    )
                })
                .unwrap();
            };
            {
                let replacement = 31.0;
                edit::replace(definition_payload, |previous| {
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                        previous.support().clone(),
                        replacement,
                        previous.asm().expect("stated ASM form").to_raw(),
                    )
                })
            }
            .unwrap();
        }
    });
    assert!(!parameterization_equivalent_surfaces(
        &ir,
        &offsets[0],
        &offsets[1]
    ));
}

#[test]
fn cyclic_offset_supports_are_not_parameterization_equivalent() {
    use cadmpeg_ir::geometry::{ProceduralSurface, Surface};
    use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};

    let surfaces = [
        SurfaceId::mint("test:model:entity#cycle-a").expect("identity grammar"),
        SurfaceId::mint("test:model:entity#cycle-b").expect("identity grammar"),
    ];
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    for (index, surface) in surfaces.iter().enumerate() {
        let construction =
            ProceduralSurfaceId::mint(format!("test:model:entity#cycle-construction-{index}"))
                .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
            native_ref: None,
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::try_new(
                    surfaces[1 - index].clone(),
                    30.0,
                    cadmpeg_ir::geometry::surface_payloads::OffsetAsm {
                        u_sense: Some(0),
                        v_sense: Some(0),
                        linear_support_extension: Some(false),
                        extension: cadmpeg_ir::geometry::OffsetExtension::Legacy {
                            flags: cadmpeg_ir::geometry::LegacyExtensionFlags::Absent {},
                            cache: None,
                        },
                    },
                )
                .expect("offset construction"),
            ),
            None,
        ));
    }

    assert!(!parameterization_equivalent_surfaces(
        &ir,
        &surfaces[0],
        &surfaces[1],
    ));
}
