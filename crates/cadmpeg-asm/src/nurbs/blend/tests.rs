// SPDX-License-Identifier: Apache-2.0

use super::{var_blend_spl_sur, EmbeddedBlendSurface, SupportCaches};
use crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition;
use crate::nurbs::toks::SubtypeTable;
use crate::test_support::{variable_blend::tokens, with_service_context};
use cadmpeg_ir::geometry::variable_blends::{VariableBlendRadii, VariableBlendValuePayload};

#[test]
fn a_cacheless_extrusion_keeps_the_blend_and_its_native_support() {
    let tokens = tokens(false, false, false);
    let table = SubtypeTable::from_definitions(Vec::new());
    with_service_context(&[], |ctx| {
        let parsed = var_blend_spl_sur(ctx, &tokens, SupportCaches::Resolve(ctx, Some(&table)))
            .expect("complete graph")
            .expect("admitted graph");
        let marker = parsed.current_cache_marker.expect("current solved cache");
        let (cache, _) = crate::nurbs::core::surface_block(&tokens, marker).unwrap();
        for (boundary, offset) in [(0.0, 2.0), (1.0, 3.0)] {
            let contact = cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, &cache, boundary, 0.5)
                .unwrap()
                .get();
            let slice = cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0);
            assert!((contact.distance(slice) - offset).abs() < 1.0e-9);
        }
        let decoded = parsed.surface.expect("typed blend");
        let DecodedProceduralSurfaceDefinition::VariableBlend(blend) = decoded.definition() else {
            panic!("variable blend");
        };
        let VariableBlendRadii::Two { first, second } = &blend.radii else {
            panic!("two ordered laws");
        };
        for (law, expected) in [(first, 2.0), (second, 3.0)] {
            let VariableBlendValuePayload::EdgeOffset {
                scalars, lengths, ..
            } = law.payload
            else {
                panic!("edge offset law");
            };
            assert_eq!(scalars, [0.0, 1.0]);
            assert_eq!(lengths, [expected]);
        }
        let EmbeddedBlendSurface::Extrusion(support) =
            &blend.sides[0].surface.as_ref().unwrap().surface
        else {
            panic!("native extrusion support");
        };
        let DecodedProceduralSurfaceDefinition::Extrusion {
            parameter_interval,
            native_position,
            revision_form,
            ..
        } = support.definition()
        else {
            panic!("extrusion");
        };
        assert_eq!(*parameter_interval, [0.0, 1.0]);
        assert_eq!(
            *native_position,
            cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0)
        );
        assert!(matches!(
            &revision_form.as_ref().unwrap().cache,
            cadmpeg_ir::geometry::revision_forms::RevisionCacheForm::Parameterization(_)
        ));
    })
    .unwrap();
}

#[test]
fn a_contradictory_support_or_unrepresentable_bound_keeps_the_cache() {
    for (contradiction, incomplete, finite_upper) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let tokens = tokens(contradiction, incomplete, finite_upper);
        let table = SubtypeTable::from_definitions(Vec::new());
        with_service_context(&[], |ctx| {
            let parsed = var_blend_spl_sur(ctx, &tokens, SupportCaches::Resolve(ctx, Some(&table)))
                .expect("cache remains readable")
                .expect("admitted cache");
            assert!(parsed.surface.is_none());
            assert!(parsed.current_cache_marker.is_some());
        })
        .unwrap();
    }
}

#[test]
fn two_owned_variable_blend_matches_keep_both_native() {
    let mut tokens = tokens(false, false, false);
    tokens.extend(tokens.clone());
    let table = SubtypeTable::from_definitions(Vec::new());
    with_service_context(&[], |ctx| {
        assert!(
            var_blend_spl_sur(ctx, &tokens, SupportCaches::Resolve(ctx, Some(&table))).is_none()
        );
    })
    .unwrap();
}
