// SPDX-License-Identifier: Apache-2.0
//! Round-number solids on a circle revolved about its diameter.

use std::f64::consts::{FRAC_PI_2, PI};

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::topology::{FaceLoops, Sense};
use cadmpeg_ir::CadIr;
use cadmpeg_measure::test_support::round_trip::measured;
use cadmpeg_measure::value::Quantity;

use crate::loss::StepLossCode;
use crate::test_support::box_brep::solid_representation;
use crate::test_support::exchange::{decode_inline, written_and_decoded, written_with_losses};
use crate::StepSchema;

fn ball_records() -> String {
    format!(
        "\
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=DIRECTION('',(0.,0.,1.));
#12=DIRECTION('',(1.,0.,0.));
#13=AXIS2_PLACEMENT_3D('',#10,#11,#12);
#14=SPHERICAL_SURFACE('',#13,5.);
#15=CARTESIAN_POINT('',(0.,0.,5.));
#16=VERTEX_POINT('',#15);
#17=VERTEX_LOOP('',#16);
#18=FACE_BOUND('',#17,.T.);
#19=ADVANCED_FACE('sphere',(#18),#14,.T.);
#20=CLOSED_SHELL('',(#19));
#21=MANIFOLD_SOLID_BREP('',#20);
{}",
        solid_representation(1, 21)
    )
}

fn slice_records(zone: bool) -> String {
    let mut text = String::from(
        "\
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=DIRECTION('',(0.,0.,1.));
#12=DIRECTION('',(1.,0.,0.));
#13=AXIS2_PLACEMENT_3D('',#10,#11,#12);
#14=SPHERICAL_SURFACE('',#13,5.);
#30=CARTESIAN_POINT('',(0.,0.,4.));
#31=AXIS2_PLACEMENT_3D('',#30,#11,#12);
#32=CIRCLE('',#31,3.);
#33=CARTESIAN_POINT('',(3.,0.,4.));
#34=VERTEX_POINT('',#33);
#35=EDGE_CURVE('',#34,#34,#32,.T.);
#36=ORIENTED_EDGE('',*,*,#35,.T.);
#37=EDGE_LOOP('',(#36));
#38=FACE_BOUND('',#37,.T.);
#39=PLANE('',#31);
",
    );
    if zone {
        text.push_str(
            "\
#40=CARTESIAN_POINT('',(0.,0.,-4.));
#41=AXIS2_PLACEMENT_3D('',#40,#11,#12);
#42=CIRCLE('',#41,3.);
#43=CARTESIAN_POINT('',(3.,0.,-4.));
#44=VERTEX_POINT('',#43);
#45=EDGE_CURVE('',#44,#44,#42,.T.);
#46=ORIENTED_EDGE('',*,*,#45,.T.);
#47=EDGE_LOOP('',(#46));
#48=FACE_BOUND('',#47,.T.);
#49=PLANE('',#41);
#50=ORIENTED_EDGE('',*,*,#35,.F.);
#51=EDGE_LOOP('',(#50));
#52=FACE_BOUND('',#51,.T.);
#53=ADVANCED_FACE('sphere',(#48,#52),#14,.T.);
#54=ADVANCED_FACE('top',(#38),#39,.T.);
#55=ORIENTED_EDGE('',*,*,#45,.F.);
#56=EDGE_LOOP('',(#55));
#57=FACE_BOUND('',#56,.T.);
#58=ADVANCED_FACE('bottom',(#57),#49,.F.);
#60=CLOSED_SHELL('',(#53,#54,#58));
",
        );
    } else {
        text.push_str(
            "\
#50=ORIENTED_EDGE('',*,*,#35,.F.);
#51=EDGE_LOOP('',(#50));
#52=FACE_BOUND('',#51,.T.);
#53=ADVANCED_FACE('sphere',(#38),#14,.T.);
#54=ADVANCED_FACE('bottom',(#52),#39,.F.);
#60=CLOSED_SHELL('',(#53,#54));
",
        );
    }
    text.push_str("#61=MANIFOLD_SOLID_BREP('',#60);\n");
    text.push_str(&solid_representation(1, 61));
    text
}

fn spin_spheres(ir: &mut CadIr, bounds: Option<[f64; 2]>) {
    for index in 0..ir.geometry.surfaces.len() {
        let Some(SolvedSurfaceGeometry::Sphere(sphere)) =
            ir.geometry.surfaces[index].geometry.solved()
        else {
            continue;
        };
        let profile = CurveId::mint(format!("test:model:profile#{index}")).unwrap();
        let construction = ProceduralSurfaceId::mint(format!("test:model:spin#{index}")).unwrap();
        let center = sphere.center().get();
        let circle = CircleCurve::try_new(
            center,
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            sphere.radius().get().abs(),
        )
        .unwrap();
        ir.geometry.curves.push(Curve {
            parameter_range: bounds.map(|range| IncreasingParameterInterval::new(range).unwrap()),
            ..Curve::new(
                profile.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            )
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::AxisRevolution(
                AxisRevolutionSurfaceConstruction::try_new(
                    profile,
                    center,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            ),
            None,
        ));
        let surface_id = ir.geometry.surfaces[index].id.clone();
        ir.geometry.surfaces[index].geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
        for face in &mut ir.geometry.faces {
            if face.surface == surface_id {
                face.sense = if face.sense == Sense::Forward {
                    Sense::Reversed
                } else {
                    Sense::Forward
                };
            }
        }
    }
    ir.finalize();
}

fn volume(ir: &CadIr) -> (f64, f64) {
    let report = measured("revolved sphere", ir).unwrap();
    let [body] = report.bodies().as_slice() else {
        panic!("one solid");
    };
    let value = body
        .volume()
        .as_ref()
        .and_then(Quantity::measured)
        .expect("measured solid volume");
    (value.value().value.get(), value.numeric_error().get())
}

fn assert_solid(records: &str, expected: f64) {
    let mut ir = decode_inline(records).into_parts().0;
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(text.contains("SPHERICAL_SURFACE("));
    assert!(!text.contains("SURFACE_OF_REVOLUTION("));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::RevolvedSphereUnresolved.kind()));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::GeometryCarrierNotWritten.kind()));
    let face = decoded
        .geometry
        .faces
        .iter()
        .find(|face| face.name.as_deref() == Some("sphere"))
        .unwrap();
    assert_eq!(face.sense, Sense::Forward);
    let (actual, error) = volume(&decoded);
    assert!(
        (actual - expected).abs() <= error + 1.0e-7,
        "{actual} versus {expected}, error {error}"
    );
}

#[test]
fn revolved_sphere_cap_and_zone_keep_their_volumes() {
    assert_solid(&slice_records(false), 14.0 * PI / 3.0);
    assert_solid(&slice_records(true), 472.0 * PI / 3.0);
}

#[test]
fn revolved_sphere_without_edges_keeps_its_volume() {
    let mut ir = decode_inline(&ball_records()).into_parts().0;
    ir.geometry.loops.clear();
    ir.geometry.faces[0].loops = FaceLoops::unspecified(Vec::new());
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    let (text, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(text.contains("SPHERICAL_SURFACE("));
    assert!(!text.contains("SURFACE_OF_REVOLUTION("));
    assert_eq!(decoded.geometry.faces[0].sense, Sense::Forward);
    let (actual, error) = volume(&decoded);
    assert!((actual - 500.0 * PI / 3.0).abs() <= error + 1.0e-7);
}

#[test]
fn revolved_sphere_keeps_what_names_its_surface() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::ids::PmiId;
    use cadmpeg_ir::pmi::{
        PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget,
        PmiValue,
    };

    let records = ball_records()
        + "\
#80=COLOUR_RGB('red',1.,0.,0.);
#81=SURFACE_STYLE_RENDERING(#80,$,$,$,$,$);
#82=PRESENTATION_STYLE_ASSIGNMENT((#81));
#83=STYLED_ITEM('',(#82),#14);
#84=PRESENTATION_LAYER_ASSIGNMENT('balls','',(#14));
";
    let mut ir = decode_inline(&records).into_parts().0;
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    ir.model.pmi = vec![PmiAnnotation {
        unstated: None,
        id: PmiId::mint("test:sphere:pmi#size").unwrap(),
        name: Some("size".into()),
        visible: None,
        targets: vec![PmiTarget::Surface {
            surface: ir.geometry.faces[0].surface.clone(),
        }
        .into()],
        definition: PmiDefinition::Dimension({
            let mut dimension = PmiDimension::new(PmiDimensionKind::Size);
            dimension.nominal = Some(Dimension::Literal(
                PmiValue::new(10.0, PmiQuantity::Length).unwrap(),
            ));
            dimension
        }),
        native_ref: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }];
    let (text, _) = written_with_losses(&ir, StepSchema::Ap242Edition3);
    let instances: Vec<(&str, &str)> = text
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .collect();
    let (sphere, _) = instances
        .iter()
        .find(|(_, body)| body.starts_with("SPHERICAL_SURFACE("))
        .expect("one sphere");
    for entity in [
        "STYLED_ITEM(",
        "PRESENTATION_LAYER_ASSIGNMENT(",
        "GEOMETRIC_ITEM_SPECIFIC_USAGE(",
    ] {
        assert!(
            instances.iter().any(|(_, body)| {
                body.starts_with(entity)
                    && body
                        .split(['(', ')', ',', ';'])
                        .any(|field| field.trim() == *sphere)
            }),
            "{entity} names {sphere}: {text}"
        );
    }
}

#[test]
fn revolved_sphere_hollow_keeps_the_inward_face() {
    let records = ball_records().replace(
        "#21=MANIFOLD_SOLID_BREP('',#20);",
        "\
#70=SPHERICAL_SURFACE('',#13,10.);
#71=CARTESIAN_POINT('',(0.,0.,10.));
#72=VERTEX_POINT('',#71);
#73=VERTEX_LOOP('',#72);
#74=FACE_BOUND('',#73,.T.);
#75=ADVANCED_FACE('outer',(#74),#70,.T.);
#76=CLOSED_SHELL('',(#75));
#77=ORIENTED_CLOSED_SHELL('',*,#20,.F.);
#21=BREP_WITH_VOIDS('',#76,(#77));",
    );
    let mut ir = decode_inline(&records).into_parts().0;
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    let (text, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(!text.contains("SURFACE_OF_REVOLUTION("));
    let inner = decoded
        .geometry
        .faces
        .iter()
        .find(|face| face.name.as_deref() == Some("sphere"))
        .unwrap();
    assert_eq!(inner.sense, Sense::Reversed);
    let (actual, error) = volume(&decoded);
    assert!((actual - 3500.0 * PI / 3.0).abs() <= error + 1.0e-7);
}

#[test]
fn revolved_sphere_without_profile_bounds_keeps_the_revolution_and_reports_loss() {
    let mut ir = decode_inline(&slice_records(false)).into_parts().0;
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    let circle = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id.as_str().starts_with("test:"))
        .unwrap();
    circle.parameter_range = None;
    let (text, losses) = written_with_losses(&ir, StepSchema::Ap214);
    assert!(text.contains("SURFACE_OF_REVOLUTION("));
    assert!(
        text.contains("MANIFOLD_SOLID_BREP("),
        "the shell stays closed"
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == StepLossCode::RevolvedSphereUnresolved.kind()));
}

#[test]
fn revolved_sphere_with_no_winding_axis_reports_loss() {
    use crate::test_support::revolved_wedge::{revolved_wedge, Piece};
    let mut ir = revolved_wedge(
        [5.0, 0.0],
        &[
            Piece::Arc {
                to: [3.0, 4.0],
                center: [0.0, 0.0],
                material_inside: true,
            },
            Piece::Line { to: [1.0, 4.0] },
            Piece::Line { to: [1.0, 0.0] },
            Piece::Line { to: [5.0, 0.0] },
        ],
        [0.0, FRAC_PI_2],
    );
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    let (text, losses) = written_with_losses(&ir, StepSchema::Ap214);
    assert!(text.contains("SURFACE_OF_REVOLUTION("));
    assert!(
        text.contains("MANIFOLD_SOLID_BREP("),
        "the shell stays closed"
    );
    assert!(text.contains("TRIMMED_CURVE("));
    assert!(losses
        .iter()
        .any(|loss| loss.code == StepLossCode::RevolvedSphereUnresolved.kind()));
}

#[test]
fn revolved_sphere_on_the_other_profile_half_keeps_its_outward_normal() {
    let mut ir = decode_inline(&slice_records(false)).into_parts().0;
    spin_spheres(&mut ir, Some([FRAC_PI_2, 3.0 * FRAC_PI_2]));
    let sphere_face = ir
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.name.as_deref() == Some("sphere"))
        .unwrap();
    sphere_face.sense = Sense::Forward;
    let (text, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(text.contains("SPHERICAL_SURFACE("));
    assert!(!text.contains("SURFACE_OF_REVOLUTION("));
    let sphere_face = decoded
        .geometry
        .faces
        .iter()
        .find(|face| face.name.as_deref() == Some("sphere"))
        .unwrap();
    assert_eq!(sphere_face.sense, Sense::Forward);
    let (actual, error) = volume(&decoded);
    assert!((actual - 14.0 * PI / 3.0).abs() <= error + 1.0e-7);
}

#[test]
fn revolved_sphere_uses_the_rim_axis_instead_of_the_spin_axis() {
    let mut ir = decode_inline(&slice_records(false)).into_parts().0;
    spin_spheres(&mut ir, Some([-FRAC_PI_2, FRAC_PI_2]));
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id.as_str().starts_with("test:"))
        .unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            5.0,
        )
        .unwrap(),
    ));
    let ProceduralSurfaceDefinition::AxisRevolution(spin) =
        ir.geometry.procedural_surfaces[0].definition().clone()
    else {
        panic!("a revolution");
    };
    let construction = ir.geometry.procedural_surfaces[0].id.clone();
    ir.geometry.procedural_surfaces[0] = ProceduralSurface::new(
        construction,
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                spin.directrix().clone(),
                spin.axis_origin().get(),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
        None,
    );
    ir.geometry
        .faces
        .iter_mut()
        .find(|face| face.name.as_deref() == Some("sphere"))
        .unwrap()
        .sense = Sense::Forward;
    let (_, _, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    let sphere = decoded
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Sphere(sphere)) => Some(sphere),
            _ => None,
        })
        .unwrap();
    assert_eq!(*sphere.frame().axis().as_raw(), Vector3::new(0.0, 0.0, 1.0));
    let (actual, error) = volume(&decoded);
    assert!((actual - 14.0 * PI / 3.0).abs() <= error + 1.0e-7);
}

#[test]
fn a_circle_beside_the_axis_keeps_its_revolution() {
    let records = ball_records()
        .replace(
            "SPHERICAL_SURFACE('',#13,5.)",
            "TOROIDAL_SURFACE('',#13,10.,5.)",
        )
        .replace("(0.,0.,5.)", "(15.,0.,0.)");
    let mut torus = decode_inline(&records).into_parts().0;
    torus.geometry.loops.clear();
    torus.geometry.faces[0].loops = FaceLoops::unspecified(Vec::new());
    let (_, _, mut ir) = written_and_decoded(&torus, StepSchema::Ap214);
    let profile = CurveId::mint("test:model:curve#torus-profile").unwrap();
    let construction = ProceduralSurfaceId::mint("test:model:spin#torus").unwrap();
    ir.geometry.curves.push(Curve::new(
        profile.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(0.0, -1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                profile,
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        None,
    ));
    for surface in &mut ir.geometry.surfaces {
        if matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Torus(_))
        ) {
            surface.geometry = SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            };
        }
    }
    ir.finalize();
    let (text, report, decoded) = written_and_decoded(&ir, StepSchema::Ap214);
    assert!(text.contains("SURFACE_OF_REVOLUTION("));
    assert!(!text.contains("SPHERICAL_SURFACE("));
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::RevolvedSphereUnresolved.kind()));
    assert_eq!(decoded.geometry.faces[0].sense, Sense::Forward);
}
