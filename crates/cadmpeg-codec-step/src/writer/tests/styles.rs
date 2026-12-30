// SPDX-License-Identifier: Apache-2.0
//! STEP writer presentation-style ordering tests.

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::CadIr;

use crate::StepSchema;

use super::round_trips::wire_body_ir;
use crate::test_support::exchange::written_step;

fn coloured_wire_bodies_ir(count: usize) -> CadIr {
    use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};

    let template = wire_body_ir(1.0);
    let cube = unit_cube().expect("unit cube fixture is admitted");
    let mut ir = template.clone();
    let edges = cube.geometry.edges[..count].to_vec();
    ir.geometry.edges.clone_from(&edges);
    ir.geometry.curves = cube
        .geometry
        .curves
        .iter()
        .filter(|curve| edges.iter().any(|edge| edge.curve() == Some(&curve.id)))
        .cloned()
        .collect();
    ir.geometry.vertices = cube
        .geometry
        .vertices
        .iter()
        .filter(|vertex| {
            edges.iter().any(|edge| {
                edge.ends.as_ref().unwrap().start == vertex.id
                    || edge.ends.as_ref().unwrap().end == vertex.id
            })
        })
        .cloned()
        .collect();
    ir.geometry.points = cube
        .geometry
        .points
        .iter()
        .filter(|point| ir.geometry.vertices.iter().any(|v| v.point == point.id))
        .cloned()
        .collect();
    ir.geometry.shells.clear();
    ir.geometry.regions.clear();
    ir.geometry.bodies.clear();
    for (index, edge) in edges.iter().enumerate() {
        let shell_id = ShellId::mint(format!("test:model:shell#wire{index}")).expect("shell id");
        let region_id =
            RegionId::mint(format!("test:model:region#wire{index}")).expect("region id");
        let body_id = BodyId::mint(format!("test:model:body#wire{index}")).expect("body id");
        let mut shell = template.geometry.shells[0].clone();
        shell.id = shell_id.clone();
        shell.region = region_id.clone();
        shell.members = vec![cadmpeg_ir::topology::ShellMember::WireEdge {
            id: edge.id.clone(),
        }];
        let mut region = template.geometry.regions[0].clone();
        region.id = region_id.clone();
        region.body = body_id.clone();
        region.set_shells(vec![shell_id]);
        let mut body = template.geometry.bodies[0].clone();
        body.id = body_id;
        let red = f64::from(u8::try_from(index + 1).expect("small count")) / 10.0;
        body.color = Some(cadmpeg_ir::topology::Color::new(red, 0.0, 0.0, 1.0).expect("color"));
        ir.geometry.shells.push(shell);
        ir.geometry.regions.push(region);
        ir.geometry.bodies.push(body);
    }
    ir
}

#[test]
fn whole_body_styles_follow_body_arena_order() {
    const BODIES: usize = 8;
    let ir = coloured_wire_bodies_ir(BODIES);
    let write = || written_step(&ir, StepSchema::Ap214).0;
    let text = write();
    let reds = text
        .lines()
        .filter_map(|line| line.split_once("COLOUR_RGB('',").map(|(_, rest)| rest))
        .map(|rest| {
            rest.split(',')
                .next()
                .and_then(|red| red.parse::<f64>().ok())
                .expect("COLOUR_RGB red channel")
        })
        .collect::<Vec<_>>();
    let expected = (1..=BODIES)
        .map(|index| f64::from(u8::try_from(index).expect("small count")) / 10.0)
        .collect::<Vec<_>>();
    assert_eq!(reds.len(), BODIES, "{text}");
    for (red, wanted) in reds.iter().zip(&expected) {
        assert!((red - wanted).abs() < 1e-6, "{reds:?} != {expected:?}");
    }
    assert_eq!(text.matches("STYLED_ITEM").count(), BODIES);
    for _ in 0..4 {
        assert_eq!(write(), text);
    }
}

#[test]
fn appearance_textures_library_id_and_binding_precedence_charge_losses() {
    use cadmpeg_ir::appearance::{
        Appearance, AppearanceBinding, AppearanceTarget, TextureAssetId, TextureRef,
    };
    use cadmpeg_ir::design::configuration::AppearancePrecedence;
    use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};
    use cadmpeg_ir::topology::Color;

    let mut ir = unit_cube().expect("unit cube");
    let body_id = ir.geometry.bodies[0].id.clone();
    let app_id = AppearanceId::mint("test:model:appearance#tex").expect("appearance id");
    let tex = TextureRef::new(
        TextureAssetId::Guid(cadmpeg_core::text::NonBlankString::new("tex-1").expect("guid")),
        "generic_diffuse".to_owned(),
        "UnifiedBitmapSchema".to_owned(),
        cadmpeg_ir::appearance::TextureMap2d::new(),
    );
    ir.model.appearances.push(Appearance {
        base_color: Some(Color::new(0.2, 0.4, 0.6, 1.0).expect("color")),
        textures: vec![tex],
        library_id: Some("lib".to_owned()),
        ..Appearance::new(app_id.clone())
    });
    let binding_id =
        AppearanceBindingId::mint("test:model:appearance-binding#tex").expect("binding id");
    ir.model.appearance_bindings.push(AppearanceBinding {
        precedence: Some(AppearancePrecedence::Outer),
        ..AppearanceBinding::new(binding_id, AppearanceTarget::Body(body_id), app_id)
    });
    let (_, report) = written_step(&ir, StepSchema::Ap214);
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::StepLossCode::AppearanceReducedToBaseColor.kind()),
        "{:?}",
        report.losses
    );
    assert!(
        report.losses.iter().any(|loss| {
            loss.code == crate::loss::StepLossCode::AppearanceBindingMetadataReduced.kind()
        }),
        "{:?}",
        report.losses
    );
}
