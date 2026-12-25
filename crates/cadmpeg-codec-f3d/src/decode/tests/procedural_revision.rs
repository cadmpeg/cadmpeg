// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::serde_erase::json;

use cadmpeg_test_support::edit;

use std::io::{Cursor, Write};

use cadmpeg_asm::asm_header;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use zip::CompressionMethod;

use crate::loss::F3dLossCode;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::procedural_fixture::{
    push_optional_value_quartet, push_revision_cl_scale,
};
use crate::test_support::procedural_support::variable_blend_construction;
use crate::test_support::round_trip::rewrite_and_decode;
use crate::test_support::round_trip::{decode_smbh, into_source_less, write_and_decode};
use crate::test_support::smbh_blends_fixture::{
    append_generated_blend_side, synthetic_rational_cyl_spl_sur_smbh,
    synthetic_ref_cyl_spl_sur_smbh, synthetic_revision_ref_directrix_cyl_spl_sur_smbh,
    synthetic_variable_blend_smbh_with_selector, synthetic_vertex_blend_smbh,
};
use crate::test_support::smbh_blocks_fixture::{
    generated_curve_block, generated_pcurve_block, generated_surface_block,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::smbh_revision_fixture::{
    assert_parameterized_tail, push_parameterized_revision_surface_tail,
    push_revision_surface_tail, push_solved_revision_surface_tail, synthetic_revision_surface_smbh,
};
use crate::test_support::smbh_surfaces_fixture::{
    synthetic_cyl_spl_sur_smbh, synthetic_versioned_cyl_spl_sur_smbh,
    synthetic_versioned_cyl_spl_sur_with_trailing_token_smbh,
};
use crate::test_support::tokens_fixture::{
    push_native_enum, push_tagged_i64, t_dbl, t_ident, t_long, t_pos, t_u16_string, t_vec,
};
use crate::test_support::zip_fixture::{assert_revision_surface_round_trip, f3d_with_smbh};
use crate::F3dCodec;

#[test]
fn generated_revision_exact_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("exact_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        push_optional_value_quartet(surface);
        push_tagged_i64(surface, 0x15, 0);
    });
    assert_revision_surface_round_trip(smbh, "exact");
}

#[test]
fn generated_revision_exact_surface_carries_two_unextended_intervals() {
    use cadmpeg_ir::geometry::procedural_surfaces::{ExactSpline, ProceduralSurfaceDefinition};

    // Two distinct non-[0,1] unextended parameter intervals: U then V.
    let smbh = synthetic_revision_surface_smbh("exact_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        for value in [0.0, std::f64::consts::FRAC_PI_2, 0.5, 2.0] {
            surface.push(0x0a);
            t_dbl(surface, value);
        }
        push_tagged_i64(surface, 0x15, 0);
    });
    let result = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("revision exact decode");
    let procedural = result.ir().geometry.procedural_surfaces.first().unwrap();
    let ProceduralSurfaceDefinition::Exact(definition_payload) = procedural.definition() else {
        panic!("expected exact definition");
    };
    let asm = definition_payload
        .asm()
        .expect("stated ASM record")
        .to_raw();

    let ExactSpline::Revision { intervals, .. } = &asm else {
        panic!("expected revision exact-spline layout")
    };
    assert_eq!(
        *intervals,
        [
            [Some(0.0), Some(std::f64::consts::FRAC_PI_2)],
            [Some(0.5), Some(2.0)],
        ]
    );
    assert_revision_surface_round_trip(smbh, "exact");
}

#[test]
fn generated_revision_loft_surface_carries_one_nonempty_wrap_interval() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::{LoftClosure, LoftLayout};

    // The record stores V, then U: V wraps over [0, 1], and the reversed pair
    // [1, 0] is the empty interval of the open U direction.
    let smbh = synthetic_revision_surface_smbh("loft_spl_sur", |surface| {
        t_long(surface, 1);
        t_dbl(surface, 0.0);
        t_long(surface, 1);
        t_long(surface, 1);
        surface.extend_from_slice(&generated_curve_block());
        surface.extend_from_slice(&[0x0b, 0x0b]);
        t_ident(surface, "null_surface");
        t_ident(surface, "nullbs");
        surface.push(0x0b);
        t_long(surface, -1);
        t_long(surface, 213);
        t_long(surface, 1);
        t_long(surface, 1);
        for value in [0.0, 1.0, 0.25, 0.75, 0.5, 1.5] {
            t_dbl(surface, value);
        }
        surface.push(0x0b);
        t_ident(surface, "null_curve");
        t_long(surface, 0);
        t_long(surface, -1);
        t_long(surface, 0);
        for value in [0.0, 1.0, 1.0, 0.0] {
            surface.push(0x0a);
            t_dbl(surface, value);
        }
        surface.extend_from_slice(&[0x0b; 4]);
        t_long(surface, 0);
        t_long(surface, 0);
        push_revision_surface_tail(surface);
    });
    let result = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("revision loft decode");
    let procedural = result.ir().geometry.procedural_surfaces.first().unwrap();
    let ProceduralSurfaceDefinition::Loft(definition_payload) = procedural.definition() else {
        panic!("expected loft definition");
    };
    let LoftLayout::Revision { closures, .. } = definition_payload.layout().to_raw() else {
        panic!("expected revision loft layout");
    };
    assert_eq!(
        closures,
        [
            LoftClosure::Open {},
            LoftClosure::Closed {
                interval: Some([Some(0.0), Some(1.0)])
            },
        ]
    );
    assert_revision_surface_round_trip(smbh, "loft");
}

#[test]
fn generated_revision_sum_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("sum_spl_sur", |surface| {
        for (lower, upper) in [(0.0, 1.0), (-2.0, 2.0)] {
            surface.extend_from_slice(&generated_curve_block());
            surface.push(0x0a);
            t_dbl(surface, lower);
            surface.push(0x0a);
            t_dbl(surface, upper);
        }
        t_pos(surface, [1.0, 2.0, 3.0]);
        push_revision_surface_tail(surface);
    });
    assert_revision_surface_round_trip(smbh, "sum");
}

#[test]
fn generated_revision_rot_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("rot_spl_sur", |surface| {
        surface.extend_from_slice(&generated_curve_block());
        surface.push(0x0a);
        t_dbl(surface, 0.0);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
        t_pos(surface, [0.0, 0.0, 0.0]);
        t_vec(surface, [0.0, 0.0, 1.0]);
        push_revision_surface_tail(surface);
    });
    assert_revision_surface_round_trip(smbh, "revolution");
}

#[test]
fn generated_revision_t_spline_surface_round_trips() {
    let smbh = synthetic_revision_surface_smbh("t_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        for value in [0.0, 1.0, 0.0, 1.0] {
            surface.push(0x0a);
            t_dbl(surface, value);
        }
        push_tagged_i64(surface, 0x15, 0);
        surface.push(0x0f);
        t_ident(surface, "t_spl_subtrans_object");
        t_u16_string(
            surface,
            "degree 3\nunits mm\nv 1 0 0 0\nv 2 1 0 0\ne 1 1 2\n",
        );
        surface.push(0x0b);
        t_u16_string(surface, "100verts 1 2\n");
        surface.push(0x10);
        t_long(surface, 2);
    });
    assert_revision_surface_round_trip(smbh, "t_spline");
}

#[test]
fn generated_revision_g2_blend_round_trips() {
    let smbh = synthetic_revision_surface_smbh("g2_blend_spl_sur", |surface| {
        t_dbl(surface, 1.0);
        t_dbl(surface, 1.0);
        append_generated_blend_side(surface, "blend_support_surface", 1.0, 0);
        append_generated_blend_side(surface, "blendsupcur", 4.0, 5);
        surface.extend_from_slice(&generated_curve_block());
        surface.push(0x0a);
        t_dbl(surface, -1.5);
        surface.push(0x0a);
        t_dbl(surface, 2.5);
        t_dbl(surface, 0.125);
        t_dbl(surface, 0.125);
        push_tagged_i64(surface, 0x15, -1);
        surface.extend_from_slice(&[0x0b; 4]);
        t_long(surface, 1);
        t_dbl(surface, 0.001);
        t_dbl(surface, 0.0001);
        t_long(surface, 1);
        push_revision_surface_tail(surface);
        for value in [0, 0, 0] {
            t_long(surface, value);
        }
    });
    assert_revision_surface_round_trip(smbh, "revision_g2_blend");
}

#[test]
fn generated_parameterized_revision_g2_blend_round_trips() {
    let smbh = synthetic_revision_surface_smbh("g2_blend_spl_sur", |surface| {
        t_dbl(surface, 1.0);
        t_dbl(surface, 1.0);
        append_generated_blend_side(surface, "blend_support_surface", 1.0, 0);
        append_generated_blend_side(surface, "blendsupcur", 4.0, 5);
        surface.extend_from_slice(&generated_curve_block());
        surface.push(0x0a);
        t_dbl(surface, -1.5);
        surface.push(0x0a);
        t_dbl(surface, 2.5);
        t_dbl(surface, 0.125);
        t_dbl(surface, 0.125);
        push_tagged_i64(surface, 0x15, -1);
        surface.extend_from_slice(&[0x0b; 4]);
        t_long(surface, 1);
        t_dbl(surface, 0.001);
        t_dbl(surface, 0.0001);
        t_long(surface, 1);
        push_parameterized_revision_surface_tail(surface);
        for value in [0, 0, 0] {
            t_long(surface, value);
        }
    });
    assert_revision_surface_round_trip(smbh.clone(), "revision_g2_blend");

    let result = decode_smbh(&smbh, "parameterized revision g2 blend decode");
    let procedural = &result.ir().geometry.procedural_surfaces[0];
    assert_eq!(procedural.cache_fit_tolerance(), None);
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RevisionG2Blend {
        construction,
    } = procedural.definition()
    else {
        panic!("expected a revision g2 blend construction")
    };
    assert_parameterized_tail(&construction.cache().to_raw());
}

#[test]
fn generated_revision_vertex_blend_round_trips() {
    let smbh = synthetic_revision_surface_smbh("VBL_SURF", |surface| {
        t_long(surface, 2);

        t_ident(surface, "circle");
        surface.push(0x0a);
        t_vec(surface, [0.0, 0.0, 0.0]);
        surface.push(0x0b);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
        surface.extend_from_slice(&generated_curve_block());
        surface.push(0x0a);
        t_dbl(surface, 0.1);
        surface.push(0x0a);
        t_dbl(surface, 0.9);
        push_tagged_i64(surface, 0x15, 3);
        t_vec(surface, [0.0, 0.0, 0.5]);
        t_vec(surface, [0.5, 0.0, 0.0]);
        t_dbl(surface, 0.1);
        t_dbl(surface, 0.9);
        surface.push(0x0b);

        t_ident(surface, "pcurve");
        surface.push(0x0b);
        t_vec(surface, [0.0, 0.0, 0.0]);
        surface.push(0x0a);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
        t_ident(surface, "plane");
        t_pos(surface, [0.0, 0.0, 0.0]);
        t_vec(surface, [0.0, 0.0, 1.0]);
        t_vec(surface, [1.0, 0.0, 0.0]);
        surface.push(0x0b);
        surface.extend_from_slice(&[0x0b; 4]);
        surface.extend_from_slice(&generated_pcurve_block());
        surface.push(0x0a);
        t_dbl(surface, 0.002);

        t_long(surface, 9);
        t_dbl(surface, 0.003);
    });
    assert_revision_surface_round_trip(smbh, "vertex_blend");
}

#[test]
fn generated_revision_offset_with_inline_untyped_support_decodes() {
    let smbh = synthetic_revision_surface_smbh("off_spl_sur", |surface| {
        t_ident(surface, "spline");
        surface.push(0x0b);
        surface.push(0x0f);
        t_ident(surface, "mystery_spl_sur");
        t_long(surface, 23100);
        surface.extend_from_slice(&generated_surface_block());
        surface.push(0x10);
        surface.extend_from_slice(&[0x0b; 4]);
        t_dbl(surface, 0.3);
        surface.extend_from_slice(&[0x0b; 4]);
        push_revision_surface_tail(surface);
    });
    assert_revision_surface_round_trip(smbh, "offset");
}

#[test]
fn generated_single_radius_variable_blend_decodes_explicit_circular_cross_section() {
    let decoded = decode_smbh(
        &synthetic_variable_blend_smbh_with_selector(
            "srf_srf_v_bl_spl_sur",
            false,
            Some(0),
            [None, None],
        ),
        "single-radius selector-zero decode",
    );
    let construction = &variable_blend_construction(decoded.ir());

    assert!(matches!(
        &construction.cross_section,
        Some(cadmpeg_ir::geometry::variable_blends::VariableBlendCrossSection::Circular {})
    ));
    let expected = construction.clone();
    let source_less = into_source_less(decoded);
    let round_trip = write_and_decode(
        &source_less,
        "selector-zero source-less encode",
        "selector-zero round trip",
    );
    assert_eq!(variable_blend_construction(round_trip.ir()), expected);
}

#[test]
fn generated_variable_blend_round_trips_parameterized_cross_sections() {
    use cadmpeg_ir::geometry::variable_blends::VariableBlendCrossSection;

    for (selector, expected_cross_section) in [
        (
            1,
            VariableBlendCrossSection::Thumbweights {
                parameters: [2.0, 2.0],
            },
        ),
        (
            7,
            VariableBlendCrossSection::G2Round {
                parameters: [2.0, 2.0],
            },
        ),
    ] {
        let decoded = decode_smbh(
            &synthetic_variable_blend_smbh_with_selector(
                "srf_srf_v_bl_spl_sur",
                false,
                Some(selector),
                [None, None],
            ),
            "parameterized cross-section decode",
        );
        let construction = &variable_blend_construction(decoded.ir());

        assert_eq!(
            construction.cross_section.as_ref(),
            Some(&expected_cross_section)
        );

        let expected = construction.clone();
        let source_less = into_source_less(decoded);
        let round_trip = write_and_decode(
            &source_less,
            "parameterized cross-section source-less encode",
            "parameterized cross-section round trip",
        );
        assert_eq!(variable_blend_construction(round_trip.ir()), expected);
    }
}

#[test]
fn generated_variable_blend_round_trips_unclassified_bare_cross_sections() {
    use cadmpeg_ir::geometry::variable_blends::{
        VariableBlendBareCrossSection, VariableBlendCrossSection,
    };

    for (selector, expected) in [
        (2, VariableBlendBareCrossSection::Selector2),
        (4, VariableBlendBareCrossSection::Selector4),
        (5, VariableBlendBareCrossSection::Selector5),
        (6, VariableBlendBareCrossSection::Selector6),
    ] {
        let decoded = decode_smbh(
            &synthetic_variable_blend_smbh_with_selector(
                "srf_srf_v_bl_spl_sur",
                false,
                Some(selector),
                [None, None],
            ),
            "bare cross-section decode",
        );
        let construction = &variable_blend_construction(decoded.ir());

        assert_eq!(
            construction.cross_section,
            Some(VariableBlendCrossSection::UnclassifiedBare { selector: expected })
        );

        let expected_construction = construction.clone();
        let source_less = into_source_less(decoded);
        let round_trip = write_and_decode(
            &source_less,
            "bare cross-section source-less encode",
            "bare cross-section round trip",
        );
        assert_eq!(
            variable_blend_construction(round_trip.ir()),
            expected_construction
        );
    }
}

#[test]
fn generated_revision_compound_loft_round_trips() {
    let smbh = synthetic_revision_surface_smbh("cl_loft_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        push_revision_cl_scale(surface, true);
        t_long(surface, 2);
        push_revision_cl_scale(surface, false);
        t_dbl(surface, 0.0);
        push_revision_cl_scale(surface, false);
        t_dbl(surface, 1.0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        t_vec(surface, [0.0, 0.0, 1.0]);
        surface.push(0x0b);
        surface.push(0x0b);
    });
    assert_revision_surface_round_trip(smbh, "revision_compound_loft");
}

#[test]
fn generated_parameterized_revision_compound_loft_round_trips() {
    let smbh = synthetic_revision_surface_smbh("cl_loft_spl_sur", |surface| {
        push_parameterized_revision_surface_tail(surface);
        push_revision_cl_scale(surface, true);
        t_long(surface, 2);
        push_revision_cl_scale(surface, false);
        t_dbl(surface, 0.0);
        push_revision_cl_scale(surface, false);
        t_dbl(surface, 1.0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        t_vec(surface, [0.0, 0.0, 1.0]);
        surface.push(0x0b);
        surface.push(0x0b);
    });
    assert_revision_surface_round_trip(smbh.clone(), "revision_compound_loft");

    let result = decode_smbh(&smbh, "parameterized revision compound loft decode");
    let procedural = &result.ir().geometry.procedural_surfaces[0];
    assert_eq!(procedural.cache_fit_tolerance(), None);
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::RevisionCompoundLoft { construction } =
        procedural.definition()
    else {
        panic!("expected a revision compound loft construction")
    };
    assert_parameterized_tail(&construction.cache().to_raw());
}

#[test]
fn generated_revision_compound_loft_trailing_curve_round_trips() {
    let smbh = synthetic_revision_surface_smbh("cl_loft_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        push_revision_cl_scale(surface, false);
        t_long(surface, 1);
        push_revision_cl_scale(surface, false);
        t_dbl(surface, 1.0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        t_vec(surface, [0.0, 0.0, 1.0]);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
        surface.push(0x0a);
        t_dbl(surface, 0.0);
        surface.extend_from_slice(&generated_curve_block());
    });
    assert_revision_surface_round_trip(smbh, "revision_compound_loft");
}

#[test]
fn generated_revision_compound_loft_rejects_present_parameters_without_a_curve() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    // The trailing curve is present exactly when both parameter values are
    // present, so a payload carrying two present values and closing straight
    // away is not a legal record. The decoder reads the curve on the parameter
    // pair alone; it does not look ahead for the subtype-close byte.
    let smbh = synthetic_revision_surface_smbh("cl_loft_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        push_revision_cl_scale(surface, false);
        t_long(surface, 1);
        push_revision_cl_scale(surface, false);
        t_dbl(surface, 1.0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        surface.push(0x0b);
        surface.push(0x0b);
        t_long(surface, 0);
        t_vec(surface, [0.0, 0.0, 1.0]);
        surface.push(0x0a);
        t_dbl(surface, 1.0);
        surface.push(0x0a);
        t_dbl(surface, 0.0);
    });
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("decode retains the record as a native unknown");
    assert!(!decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| matches!(
            surface.definition(),
            ProceduralSurfaceDefinition::RevisionCompoundLoft { .. }
        )));

    let legal = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&synthetic_revision_surface_smbh(
                "cl_loft_spl_sur",
                |surface| {
                    push_revision_surface_tail(surface);
                    push_revision_cl_scale(surface, false);
                    t_long(surface, 1);
                    push_revision_cl_scale(surface, false);
                    t_dbl(surface, 1.0);
                    surface.push(0x0b);
                    surface.push(0x0b);
                    t_long(surface, 0);
                    surface.push(0x0b);
                    surface.push(0x0b);
                    t_long(surface, 0);
                    t_vec(surface, [0.0, 0.0, 1.0]);
                    surface.push(0x0a);
                    t_dbl(surface, 1.0);
                    surface.push(0x0a);
                    t_dbl(surface, 0.0);
                    surface.extend_from_slice(&generated_curve_block());
                },
            ))),
            &DecodeOptions::default(),
        )
        .expect("legal revision compound loft decode")
        .into_parts()
        .0;
    let mut wire = json::to_value(&legal.geometry.procedural_surfaces[0]).unwrap();
    assert_eq!(wire["definition"]["construction"]["tail"]["kind"], "curve");
    wire["definition"]["construction"]["tail"]
        .as_object_mut()
        .unwrap()
        .remove("curve");
    let error = json::from_value::<cadmpeg_ir::geometry::ProceduralSurface>(wire).unwrap_err();
    assert!(error.to_string().contains("curve"), "{error}");
}

#[test]
fn decode_carries_the_document_modeling_length_unit_into_source_metadata() {
    let design = crate::design::decode::units::tests::stream([
        "centimeter",
        "millimeter",
        "meter",
        "inch",
        "foot",
        "inch",
    ]);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Breps.BlobParts/Body1.smbh", stored)
        .unwrap();
    zip.write_all(&synthetic_geometry_smbh()).unwrap();
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&design).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let result = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .expect("decode with a unit-systems design stream");
    assert_eq!(
        result
            .ir()
            .source
            .as_ref()
            .and_then(|source| source.attributes.get("modeling_length_unit"))
            .map(String::as_str),
        Some("inch")
    );
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.units.is_some())
        .expect("root units");
    let units = root.units.as_ref().unwrap();
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::In);
    assert_eq!(units.angle, None);
}

#[test]
fn record_level_surface_bounds_round_trip() {
    let smbh = synthetic_revision_surface_smbh("exact_spl_sur", |surface| {
        push_revision_surface_tail(surface);
        push_optional_value_quartet(surface);
        push_tagged_i64(surface, 0x15, 0);
    });
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("exact revision decode");
    let (mut source_less, _, _) = decoded.into_parts();
    assert_eq!(
        source_less.geometry.procedural_surfaces[0]
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        None
    );
    {
        let replacement = Some([Some(0.1), None, Some(0.2), None]);
        edit::replace(
            &mut source_less.geometry.procedural_surfaces[0],
            |previous| {
                replacement
                    .map(cadmpeg_ir::geometry::RecordBounds::try_from)
                    .transpose()
                    .map(|bounds| {
                        cadmpeg_ir::geometry::ProceduralSurface::new(
                            previous.id.clone(),
                            previous.definition().clone(),
                            bounds,
                        )
                    })
            },
        )
    }
    .expect("finite record bounds");
    source_less.source = None;
    source_less
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    let mut encoded = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("record-bounds encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("record-bounds round trip");
    assert_eq!(
        round_trip.ir().geometry.procedural_surfaces[0]
            .record_bounds()
            .map(cadmpeg_ir::geometry::RecordBounds::get),
        Some([Some(0.1), None, Some(0.2), None])
    );
}

#[test]
fn generated_vertex_blends_decode_all_boundary_variants() {
    use cadmpeg_ir::geometry::blends::VertexBlendBoundaryGeometry;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::SurfaceGeometry;

    for name in ["VBL_SURF", "vertexblendsur"] {
        let result = F3dCodec
            .decode(
                &mut Cursor::new(f3d_with_smbh(&synthetic_vertex_blend_smbh(name))),
                &DecodeOptions::default(),
            )
            .expect("vertex-blend decode");
        let ProceduralSurfaceDefinition::VertexBlend(definition_payload) =
            &result.ir().geometry.procedural_surfaces[0].definition()
        else {
            panic!("expected vertex blend")
        };
        let construction = &definition_payload.construction().to_raw();

        let owner = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                result
                    .ir()
                    .geometry
                    .procedural_surface_owner(&result.ir().geometry.procedural_surfaces[0].id)
                    == Some(&surface.id)
            })
            .expect("vertex-blend owner");
        assert!(
            matches!(
                owner.geometry,
                SurfaceGeometry::Procedural { ref construction, .. }
                    if *construction == result.ir().geometry.procedural_surfaces[0].id
            ),
            "unexpected vertex-blend carrier: {:?}",
            owner.geometry
        );
        assert_eq!(construction.boundaries.len(), 4);
        assert_eq!(construction.grid_size, 17);
        assert_eq!(construction.fit_tolerance.get(), 0.03);
        let VertexBlendBoundaryGeometry::Circle {
            twists,
            parameters,
            sense,
            ..
        } = &construction.boundaries[0].geometry
        else {
            panic!("expected circle boundary")
        };
        assert_eq!(twists.form(), 1);
        assert_eq!(
            twists.entries(),
            &[cadmpeg_ir::math::Point3::new(20.0, 30.0, 40.0)]
        );
        assert_eq!(*parameters, [0.1, 0.9]);
        assert!(!*sense);
        assert!(matches!(
            construction.boundaries[1].geometry,
            VertexBlendBoundaryGeometry::Degenerate { .. }
        ));
        assert!(matches!(
            construction.boundaries[2].geometry,
            VertexBlendBoundaryGeometry::Pcurve {
                pcurve: Some(_),
                ..
            }
        ));
        assert!(matches!(
            construction.boundaries[3].geometry,
            VertexBlendBoundaryGeometry::Plane { .. }
        ));
        let bounded_curves =
            [0usize, 3].map(|ordinal| match &construction.boundaries[ordinal].geometry {
                VertexBlendBoundaryGeometry::Circle {
                    curve, parameters, ..
                }
                | VertexBlendBoundaryGeometry::Plane {
                    curve, parameters, ..
                } => (curve.clone(), *parameters),
                _ => panic!("unexpected branch"),
            });

        let expected = construction.clone();
        let (mut source_less, _, _) = result.into_parts();
        source_less.source = None;
        source_less
            .set_native_unknowns(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                "f3d",
                &[],
            )
            .unwrap();
        for (ordinal, (curve, _)) in bounded_curves.iter().enumerate() {
            source_less
                .geometry
                .curves
                .iter_mut()
                .find(|candidate| candidate.id == *curve)
                .expect("vertex-blend boundary curve")
                .geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    cadmpeg_ir::math::Point3::new(
                        f64_from_index(ordinal).expect("fixture index is exact in f64"),
                        2.0,
                        -3.0,
                    ),
                    cadmpeg_ir::math::Vector3::new(2.0, -1.0, 4.0)
                        .unit()
                        .unwrap(),
                )
                .unwrap(),
            ));
        }
        let mut encoded = Vec::new();
        F3dCodec
            .plan(EncodeInput::new(&source_less, None))
            .and_then(|plan| plan.write_to(&mut encoded))
            .expect("source-less vertex-blend encode");
        let round_trip = F3dCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .expect("source-less vertex-blend round trip");
        let ProceduralSurfaceDefinition::VertexBlend(definition_payload) =
            &round_trip.ir().geometry.procedural_surfaces[0].definition()
        else {
            panic!("expected round-trip vertex blend")
        };
        let actual = &definition_payload.construction().to_raw();

        assert_eq!(actual, &expected);
        for (curve, range) in bounded_curves {
            assert!(matches!(
                round_trip
                    .ir()
                    .geometry
                    .curves
                    .iter()
                    .find(|candidate| candidate.id == curve)
                    .map(|curve| &curve.geometry),
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)))
                    if curve.degree() == 1
                        && curve.knots().as_slice() == [range[0], range[0], range[1], range[1]]
            ));
        }
    }
}

#[test]
fn decode_retains_generated_translational_extrusion_and_fit_contract() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let f3d = f3d_with_smbh(&synthetic_cyl_spl_sur_smbh());
    let result = F3dCodec
        .decode(&mut Cursor::new(f3d), &DecodeOptions::default())
        .unwrap();

    let procedural = result.ir().geometry.procedural_surfaces.first().unwrap();
    assert_eq!(
        procedural
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.02)
    );
    let ProceduralSurfaceDefinition::Extrusion(definition_payload) = procedural.definition() else {
        panic!("expected extrusion")
    };
    let direction = definition_payload.direction();
    let directrix = definition_payload.directrix();
    let parameter_interval = definition_payload.parameter_interval();
    let native_position = definition_payload.native_position();
    let None = definition_payload.revision_form() else {
        panic!("expected extrusion")
    };
    assert_eq!(*direction, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 20.0));
    assert_eq!(
        parameter_interval.map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.25, 0.75])
    );
    assert_eq!(
        native_position.map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(40.0, 50.0, 60.0))
    );
    let directrix = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *directrix)
        .expect("extrusion directrix carrier");
    let Some(SolvedCurveGeometry::Nurbs(directrix)) = directrix.geometry.solved() else {
        panic!("expected NURBS directrix")
    };
    assert_eq!(directrix.control_points().len(), 3);
}

#[test]
fn decode_retains_versioned_nested_translational_extrusion() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let result = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&synthetic_versioned_cyl_spl_sur_smbh())),
            &DecodeOptions::default(),
        )
        .expect("versioned extrusion decode");
    let procedural = result.ir().geometry.procedural_surfaces.first().unwrap();
    assert_eq!(
        procedural
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.02)
    );
    let ProceduralSurfaceDefinition::Extrusion(definition_payload) = procedural.definition() else {
        panic!("expected versioned extrusion")
    };
    let direction = definition_payload.direction();
    let parameter_interval = definition_payload.parameter_interval();
    let native_position = definition_payload.native_position();
    assert_eq!(
        parameter_interval.map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.25, 0.75])
    );
    assert_eq!(*direction, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 20.0));
    assert_eq!(
        native_position.map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(40.0, 50.0, 60.0))
    );
}

#[test]
fn revision_cylinder_rejects_tokens_after_its_terminal_surface_tail() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let result = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(
                &synthetic_versioned_cyl_spl_sur_with_trailing_token_smbh(),
            )),
            &DecodeOptions::default(),
        )
        .expect("opaque revision-cylinder decode");

    assert!(result
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|surface| matches!(
            surface.definition(),
            ProceduralSurfaceDefinition::Unknown { .. }
        )));
}

#[test]
fn generated_f3d_rewrites_translational_extrusion_header() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let source = f3d_with_smbh(&synthetic_cyl_spl_sur_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .expect("generated extrusion decode");
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.procedural_surfaces[0].edit_definition(|definition| {
        let ProceduralSurfaceDefinition::Extrusion(definition_payload) = definition else {
            panic!("expected extrusion")
        };
        let mut parameter_interval_value = definition_payload
            .parameter_interval()
            .map(cadmpeg_ir::units::FiniteVector::get);
        let parameter_interval = &mut parameter_interval_value;
        let mut direction_value = definition_payload.direction().get();
        let direction = &mut direction_value;
        let mut native_position_value = definition_payload
            .native_position()
            .map(cadmpeg_ir::units::FinitePoint3::get);
        let native_position = &mut native_position_value;
        {
            *parameter_interval = Some([-0.5, 1.25]);
            *direction = cadmpeg_ir::math::Vector3::new(5.0, -10.0, 30.0);
            *native_position = Some(cadmpeg_ir::math::Point3::new(-20.0, 70.0, 15.0));
        };
        let restored_cache = definition_payload.legacy_cache();
        *definition_payload =
            cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                definition_payload.directrix().clone(),
                parameter_interval_value,
                direction_value,
                native_position_value,
                cadmpeg_ir::geometry::legacy_cache::CacheContract::from_form(
                    definition_payload
                        .revision_form()
                        .map(cadmpeg_ir::geometry::revision_forms::RevisionSurfaceForm::to_raw),
                ),
            )
            .unwrap();
        definition
            .set_legacy_cache(restored_cache)
            .expect("the rebuilt construction states the same legacy cache slot");
    });

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("extrusion-direction regeneration");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(regenerated), &DecodeOptions::default())
        .expect("regenerated extrusion decode");
    let ProceduralSurfaceDefinition::Extrusion(definition_payload) =
        &round_trip.ir().geometry.procedural_surfaces[0].definition()
    else {
        panic!("expected round-trip extrusion")
    };
    let parameter_interval = definition_payload.parameter_interval();
    let direction = definition_payload.direction();
    let native_position = definition_payload.native_position();
    assert_eq!(
        parameter_interval.map(cadmpeg_ir::units::FiniteVector::get),
        Some([-0.5, 1.25])
    );
    assert_eq!(*direction, cadmpeg_ir::math::Vector3::new(5.0, -10.0, 30.0));
    assert_eq!(
        native_position.map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(-20.0, 70.0, 15.0))
    );
}

#[test]
fn generated_f3d_rewrites_procedural_surface_fit_tolerance() {
    let decoded = decode_smbh(
        &synthetic_cyl_spl_sur_smbh(),
        "generated procedural-surface decode",
    );
    let (mut edited, _, fidelity) = decoded.into_parts();
    edited.geometry.procedural_surfaces[0]
        .set_cache_fit_tolerance(Some(0.075))
        .unwrap();

    let round_trip = rewrite_and_decode(
        &edited,
        &fidelity,
        "procedural-surface fit regeneration",
        "regenerated procedural-surface decode",
    );
    assert_eq!(
        round_trip.ir().geometry.procedural_surfaces[0]
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.075)
    );
}

#[test]
fn generated_f3d_rewrites_nurbs_surface_control_grid() {
    let source = f3d_with_smbh(&synthetic_cyl_spl_sur_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .expect("generated NURBS surface decode");
    let (mut edited, _, fidelity) = decoded.into_parts();
    let surface = edited
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| {
            matches!(
                surface.geometry.solved_cache(),
                Some(SolvedSurfaceGeometry::Nurbs(_))
            )
        })
        .expect("generated NURBS surface");
    let cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
        cache: Some(cache), ..
    } = &mut surface.geometry
    else {
        panic!("procedural carrier with a solved cache")
    };
    let SolvedSurfaceGeometry::Nurbs(mut nurbs) = cache.clone() else {
        panic!("unexpected branch")
    };
    let target = nurbs.v_count();
    nurbs
        .try_map_control_points(|index, pole| {
            let mut pole = pole.get();
            if index == target {
                pole.x = 17.5;
                pole.z = -3.25;
            }
            cadmpeg_ir::units::FinitePoint3::new(pole).ok_or_else(|| {
                cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                    "control_points contains a non-finite point".into(),
                )
            })
        })
        .expect("pole edit admission");
    edit::replace(&mut nurbs, |previous| {
        let mut knots = previous.u_knots().to_vec();
        {
            let knots: &mut [f64] = &mut knots;
            knots.copy_from_slice(&[-1.0, -1.0, 2.0, 2.0]);
        };
        cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.u_degree(),
                knots,
                previous.u_periodic(),
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.v_degree(),
                previous.v_knots().to_vec(),
                previous.v_periodic(),
            ),
            previous.pole_grid().clone(),
            previous.normal_reversed(),
        )
    })
    .unwrap();
    edit::replace(&mut nurbs, |previous| {
        let mut knots = previous.v_knots().to_vec();
        {
            let knots: &mut [f64] = &mut knots;
            knots.copy_from_slice(&[-0.5, -0.5, 1.5, 1.5]);
        };
        cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.u_degree(),
                previous.u_knots().to_vec(),
                previous.u_periodic(),
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                previous.v_degree(),
                knots,
                previous.v_periodic(),
            ),
            previous.pole_grid().clone(),
            previous.normal_reversed(),
        )
    })
    .unwrap();
    {
        let replacement = true;
        edit::replace(&mut nurbs, |previous| {
            cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.u_degree(),
                    previous.u_knots().to_vec(),
                    replacement,
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.v_degree(),
                    previous.v_knots().to_vec(),
                    previous.v_periodic(),
                ),
                previous.pole_grid().clone(),
                previous.normal_reversed(),
            )
        })
        .unwrap()
    };
    *cache = SolvedSurfaceGeometry::Nurbs(nurbs.clone());
    let expected = nurbs.clone();
    let surface_id = surface.id.clone();

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("NURBS surface regeneration");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(regenerated), &DecodeOptions::default())
        .expect("regenerated NURBS surface decode");
    let surface = round_trip
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == surface_id)
        .expect("round-trip NURBS surface");
    assert_eq!(
        *surface.geometry.solved_cache().expect("solved NURBS cache"),
        SolvedSurfaceGeometry::Nurbs(expected)
    );
}

#[test]
fn generated_f3d_rewrites_rational_nurbs_surface_weights() {
    let source = f3d_with_smbh(&synthetic_rational_cyl_spl_sur_smbh());
    let decoded = F3dCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .expect("generated rational surface decode");
    let (mut edited, _, fidelity) = decoded.into_parts();
    let surface = edited
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| {
            matches!(
                surface.geometry.solved_cache(),
                Some(SolvedSurfaceGeometry::Nurbs(nurbs))
                    if nurbs.weights().is_some()
            )
        })
        .expect("generated rational surface");
    let cadmpeg_ir::geometry::SurfaceGeometry::Procedural {
        cache: Some(cache), ..
    } = &mut surface.geometry
    else {
        panic!("procedural carrier with a solved cache")
    };
    let SolvedSurfaceGeometry::Nurbs(mut nurbs) = cache.clone() else {
        panic!("unexpected branch")
    };
    let mut weight_rows = nurbs.pole_grid().weights();
    if let Some(rows) = &mut weight_rows {
        rows[0][1] = 0.65;
    }
    let poles = cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::from_lanes(
        nurbs.pole_grid().raw_points(),
        weight_rows,
    );
    {
        let replacement = poles.unwrap();
        edit::replace(&mut nurbs, |previous| {
            cadmpeg_ir::geometry::nurbs::NurbsSurface::new(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.u_degree(),
                    previous.u_knots().to_vec(),
                    previous.u_periodic(),
                ),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                    previous.v_degree(),
                    previous.v_knots().to_vec(),
                    previous.v_periodic(),
                ),
                replacement,
                previous.normal_reversed(),
            )
        })
    }
    .unwrap();
    *cache = SolvedSurfaceGeometry::Nurbs(nurbs.clone());
    let expected = nurbs.clone();
    let surface_id = surface.id.clone();

    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut regenerated)
        .expect("rational-weight regeneration");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(regenerated), &DecodeOptions::default())
        .expect("regenerated rational surface decode");
    let surface = round_trip
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == surface_id)
        .expect("round-trip rational surface");
    assert_eq!(
        *surface.geometry.solved_cache().expect("solved NURBS cache"),
        SolvedSurfaceGeometry::Nurbs(expected)
    );
}

#[test]
fn generated_f3d_rewrites_extrusion_directrix_control_points() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let decoded = decode_smbh(&synthetic_cyl_spl_sur_smbh(), "generated extrusion decode");
    let (mut edited, _, fidelity) = decoded.into_parts();
    let ProceduralSurfaceDefinition::Extrusion(definition_payload) =
        edited.geometry.procedural_surfaces[0].definition()
    else {
        panic!("expected extrusion")
    };
    let directrix = definition_payload.directrix();
    let directrix_id = directrix.clone();
    let curve = edited
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == directrix_id)
        .expect("extrusion directrix");
    let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) =
        &mut curve.geometry
    else {
        panic!("expected NURBS directrix")
    };
    let mut control_points = nurbs.pole_rows().raw_points();
    control_points[1].y = 12.5;
    control_points[1].z = -2.0;
    *nurbs = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![-2.0, -2.0, 3.0, 3.0, 3.0],
        control_points,
        nurbs.pole_rows().weights(),
        true,
    )
    .unwrap();
    let expected = nurbs.clone();

    let round_trip = rewrite_and_decode(
        &edited,
        &fidelity,
        "extrusion-directrix regeneration",
        "regenerated extrusion decode",
    );
    let curve = round_trip
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == directrix_id)
        .expect("round-trip directrix");
    assert_eq!(
        curve.geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(expected))
    );
}

#[test]
fn decode_resolves_generated_ref_translational_extrusion() {
    let f3d = f3d_with_smbh(&synthetic_ref_cyl_spl_sur_smbh());
    let result = F3dCodec
        .decode(&mut Cursor::new(f3d), &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert_eq!(
        result.ir().geometry.procedural_surfaces[0]
            .cache_fit_tolerance()
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
        Some(0.02)
    );
}

#[test]
fn decode_resolves_revision_extrusion_implicit_directrix_reference() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let f3d = f3d_with_smbh(&synthetic_revision_ref_directrix_cyl_spl_sur_smbh());
    let result = F3dCodec
        .decode(&mut Cursor::new(f3d), &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
    assert!(matches!(
        result.ir().geometry.procedural_surfaces[0].definition(),
        ProceduralSurfaceDefinition::Extrusion(_)
    ));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == F3dLossCode::SurfaceShapeNotDecoded.kind() }));
}

#[test]
fn subtype_reference_resolves_surface_cache() {
    let mut target = Vec::new();
    target.extend_from_slice(b"\x0f\x0d\x07surface");
    // A payload byte equal to SUBTYPE_CLOSE must not terminate the span.
    target.push(0x06);
    target.extend_from_slice(&[0x10, 0, 0, 0, 0, 0, 0, 0]);
    target.extend_from_slice(&generated_surface_block());
    target.push(0x10);

    let mut source = Vec::new();
    source.extend_from_slice(b"\x0f\x0d\x03ref\x04");
    source.extend_from_slice(&0i64.to_le_bytes());
    source.push(0x10);

    let mut active = target;
    active.extend_from_slice(&source);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");
    let decoded = cadmpeg_asm::nurbs::core::surface_cache_resolving_refs(
        &ctx,
        &cadmpeg_asm::nurbs::toks::lex_test_span(
            &source,
            cadmpeg_asm::kernel_header::RefWidth::Eight,
        )
        .expect("valid single-record byte fixture"),
        &cadmpeg_asm::nurbs::toks::test_table(&active, cadmpeg_asm::kernel_header::RefWidth::Eight)
            .expect("valid single-record byte fixture"),
    )
    .transpose()
    .expect("resource allocation")
    .expect("subtype-table reference resolves to its surface cache");
    assert_eq!((decoded.u_count(), decoded.v_count()), (2, 2));
}

#[test]
fn a_nested_construction_does_not_claim_its_enclosing_record() {
    use cadmpeg_asm::nurbs::proc_surface::{
        procedural_surface_resolving_refs, DecodedProceduralSurfaceDefinition,
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("test decode context");

    let bytes = synthetic_cyl_spl_sur_smbh();
    let start = asm_header::record_stream_start(&bytes).unwrap();
    let limit = asm_header::solved_record_limit(&bytes).unwrap();
    let records = cadmpeg_asm::test_support::sab::frame(
        &bytes,
        start,
        limit,
        cadmpeg_asm::kernel_header::RefWidth::Eight,
    )
    .unwrap();
    let record = &records[9];
    let owned = bytes[record.offset..record.offset + record.len].to_vec();
    let decoded = procedural_surface_resolving_refs(
        &ctx,
        &record.tokens,
        &cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(std::slice::from_ref(record)),
    )
    .transpose()
    .expect("resolve the procedural surface references")
    .expect("the record owns its extrusion");
    assert!(matches!(
        decoded.definition(),
        DecodedProceduralSurfaceDefinition::Extrusion { .. }
    ));

    // The same extrusion nested inside a variable-blend scope is that blend's
    // support surface, not the record's own surface.
    let marker = b"\x0f\x0d\x0bcyl_spl_sur";
    let at = owned
        .windows(marker.len())
        .position(|window| window == marker)
        .unwrap();
    let mut nested = owned.clone();
    nested.splice(at..at, *b"\x0f\x0d\x14srf_srf_v_bl_spl_sur");
    let terminator = nested.len() - 1;
    nested.insert(terminator, 0x10);
    let nested_records = cadmpeg_asm::test_support::sab::frame(
        &nested,
        0,
        nested.len(),
        cadmpeg_asm::kernel_header::RefWidth::Eight,
    )
    .unwrap();
    assert!(procedural_surface_resolving_refs(
        &ctx,
        &nested_records[0].tokens,
        &cadmpeg_asm::nurbs::toks::SubtypeTable::from_records(&nested_records),
    )
    .transpose()
    .expect("resolve the procedural surface references")
    .is_none());
}

/// A revision-gated `off_spl_sur` over an inline uncached helix surface, at
/// distance `0.02` cm. `settled` gives a circular profile the stored values of
/// a settled chart.
fn offset_over_helix_smbh(name: &str, reversed: bool, first_flag: bool, settled: bool) -> Vec<u8> {
    offset_over_helix_with_tail_smbh(
        name,
        reversed,
        first_flag,
        settled,
        push_revision_surface_tail,
    )
}

fn offset_over_helix_with_tail_smbh(
    name: &str,
    reversed: bool,
    first_flag: bool,
    settled: bool,
    tail: impl FnOnce(&mut Vec<u8>),
) -> Vec<u8> {
    let logical = |value| if value { 0x0a } else { 0x0b };
    synthetic_revision_surface_smbh("off_spl_sur", |surface| {
        t_ident(surface, "spline");
        surface.push(logical(reversed));
        surface.push(0x0f);
        t_ident(surface, name);
        let start = if settled { 0.0 } else { -2.0 };
        for value in [-0.5, 0.5, start, 3.0] {
            t_dbl(surface, value);
        }
        if name == "helix_spl_circ" {
            t_dbl(surface, if settled { 0.0 } else { 1.25 });
        }
        t_dbl(surface, 0.0);
        t_dbl(surface, std::f64::consts::TAU);
        t_pos(surface, [1.0, 2.0, 3.0]);
        t_pos(surface, [2.0, 0.0, 0.0]);
        t_pos(surface, [0.0, 2.0, 0.0]);
        t_pos(surface, [0.0, 0.0, 4.0]);
        t_dbl(surface, 0.0);
        t_vec(surface, [0.0, 0.0, 1.0]);
        for sentinel in ["null_surface", "null_surface", "nullbs", "nullbs"] {
            t_ident(surface, sentinel);
        }
        if name == "helix_spl_circ" {
            t_dbl(surface, 0.75);
        } else {
            t_pos(surface, [0.3, 0.0, 0.8]);
        }
        surface.push(0x10);
        surface.extend_from_slice(&[0x0b; 4]);
        t_dbl(surface, 0.02);
        surface.extend_from_slice(&[logical(first_flag), 0x0b, 0x0b, 0x0b]);
        tail(surface);
    })
}

/// The offset distance and the helix its support surface states.
fn offset_over_helix(
    ir: &cadmpeg_ir::CadIr,
) -> (f64, cadmpeg_ir::geometry::helix::HelixSurfaceConstruction) {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let offset = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Offset(offset) => Some((procedural, offset)),
            _ => None,
        })
        .expect("offset construction");
    let carrier = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.geometry.procedural_construction() == Some(&offset.0.id))
        .expect("offset carrier");
    assert!(matches!(
        carrier.geometry.solved_cache(),
        Some(SolvedSurfaceGeometry::Nurbs(_))
    ));
    let support = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == *offset.1.support())
        .expect("offset support");
    let construction = support
        .geometry
        .procedural_construction()
        .expect("uncached support construction");
    let helix = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
        .expect("support procedural surface");
    let ProceduralSurfaceDefinition::Helix { construction } = helix.definition() else {
        panic!("expected a helix support");
    };
    (offset.1.distance().get(), **construction)
}

/// The difference within which a decoded offset distance equals the stored one
/// after the length-unit scale.
const EPS_SAME_DISTANCE: f64 = 1e-12;

#[test]
fn generated_revision_offset_over_an_uncached_helix_surface_round_trips() {
    let smbh = offset_over_helix_smbh("helix_spl_line", false, false, false);
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("offset surface decode");
    let (distance, helix) = offset_over_helix(decoded.ir());
    assert!((distance - 0.2).abs() < EPS_SAME_DISTANCE);
    assert_eq!(helix.angle_range().get(), [-0.5, 0.5]);
    let validation = cadmpeg_ir::validate_neutral(decoded.ir()).unwrap();
    assert!(
        !validation.findings.iter().any(|finding| finding
            .entity
            .as_deref()
            .is_some_and(|entity| entity.contains(":support"))),
        "{:#?}",
        validation.findings
    );

    let (mut source_less, _, _) = decoded.into_parts();
    source_less.source = None;
    source_less
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    let mut encoded = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("source-less offset surface encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("source-less offset surface round trip");
    assert_eq!(offset_over_helix(round_trip.ir()), (distance, helix));
}

#[test]
fn source_less_offset_over_a_helix_surface_reduces_a_negated_normal() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;

    let smbh = offset_over_helix_smbh("helix_spl_line", false, false, false);
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("offset surface decode");
    let (mut source_less, _, _) = decoded.into_parts();
    source_less.source = None;
    source_less
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    for procedural in &mut source_less.geometry.procedural_surfaces {
        procedural.edit_definition(|definition| {
            let ProceduralSurfaceDefinition::Offset(payload) = definition else {
                return;
            };
            let mut asm = payload.asm().expect("stated ASM form").to_raw();
            let cadmpeg_ir::geometry::OffsetAsm::Revision { form } = &mut asm else {
                panic!("expected revision form")
            };
            form.flags[0] = true;
            *payload = OffsetSurfaceConstruction::try_new(
                payload.support().clone(),
                payload.distance().get(),
                asm,
            )
            .expect("negated offset construction");
        });
    }

    crate::test_support::assert_written_with_loss(
        &source_less,
        None,
        &crate::loss::F3dLossCode::WriterProceduralReduced
            .kind()
            .to_string(),
        "false first boolean",
    );
}

#[test]
fn source_less_offset_over_a_circular_helix_surface_is_reduced() {
    use cadmpeg_ir::geometry::helix::{
        HelixCircleProfile, HelixSurfaceConstruction, HelixSurfaceProfile,
    };
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let smbh = offset_over_helix_smbh("helix_spl_line", false, false, false);
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("offset surface decode");
    let (mut source_less, _, _) = decoded.into_parts();
    source_less.source = None;
    source_less
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    let (_, line) = offset_over_helix(&source_less);
    // A settled chart, which only the curve context holds.
    let circular = HelixSurfaceConstruction::try_new(
        line.angle_range().get(),
        [0.0, 1.0],
        *line.path(),
        HelixSurfaceProfile::Circle(HelixCircleProfile::try_new(0.0, 0.5).unwrap()),
    )
    .unwrap();
    for procedural in &mut source_less.geometry.procedural_surfaces {
        procedural.edit_definition(|definition| {
            if let ProceduralSurfaceDefinition::Helix { construction } = definition {
                **construction = circular;
            }
        });
    }

    crate::test_support::assert_written_with_loss(
        &source_less,
        None,
        &crate::loss::F3dLossCode::WriterProceduralReduced
            .kind()
            .to_string(),
        "embeddable analytic or spline support",
    );
}

#[test]
fn revision_offset_refuses_a_helix_support_of_unstated_orientation() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    for (name, reversed, first_flag, settled) in [
        ("helix_spl_line", true, false, false),
        ("helix_spl_line", false, true, false),
        ("helix_spl_circ", false, false, false),
        ("helix_spl_circ", false, false, true),
    ] {
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(f3d_with_smbh(&offset_over_helix_smbh(
                    name, reversed, first_flag, settled,
                ))),
                &DecodeOptions::default(),
            )
            .expect("offset surface decode");
        let procedurals = &decoded.ir().geometry.procedural_surfaces;
        assert_eq!(procedurals.len(), 1, "{name}");
        assert!(
            matches!(
                procedurals[0].definition(),
                ProceduralSurfaceDefinition::Unknown { .. }
            ),
            "{name}"
        );
    }
}

/// Fit tolerance of the solved offset surface, in ASM length units.
const OFFSET_FIT_TOLERANCE: f64 = 0.002;
/// Profile interval of the solved offset surface.
const OFFSET_U: [f64; 2] = [-0.5, 0.5];
/// Path-angle interval of the solved offset surface.
const OFFSET_T: [f64; 2] = [0.5, 0.7];

/// The point, in ASM length units, of the offset surface
/// [`offset_over_helix_smbh`] states, from `asm.md`: `S + d n` with
/// `S(u, t) = (1, 2, 3) + (2 cos t, 2 sin t, 4 t / 2 pi) + u (0.6 cos t,
/// 0.6 sin t, 0.8)`, `d = 0.02`, and `n` the unit vector of `dS/du x dS/dt`.
fn expected_offset_point(u: f64, t: f64) -> [f64; 3] {
    let (sine, cosine) = t.sin_cos();
    let radius = 2.0 + 0.6 * u;
    let rise = 4.0 / std::f64::consts::TAU;
    let point = [
        1.0 + radius * cosine,
        2.0 + radius * sine,
        3.0 + rise * t + 0.8 * u,
    ];
    let normal = [
        0.6 * rise * sine - 0.8 * radius * cosine,
        -0.8 * radius * sine - 0.6 * rise * cosine,
        0.6 * radius,
    ];
    let length = radius.hypot(0.6 * rise);
    std::array::from_fn(|axis| point[axis] + 0.02 * normal[axis] / length)
}

/// The Bezier controls of the cubic through `values` at the parameters `0`,
/// `1/3`, `2/3`, and `1`.
fn cubic_controls([a, b, c, d]: [f64; 4]) -> [f64; 4] {
    [
        a,
        (-5.0 * a + 18.0 * b - 9.0 * c + 2.0 * d) / 6.0,
        (2.0 * a - 9.0 * b + 18.0 * c - 5.0 * d) / 6.0,
        d,
    ]
}

/// A bicubic surface block that interpolates [`expected_offset_point`] over
/// [`OFFSET_U`] and [`OFFSET_T`].
fn solved_offset_block() -> Vec<u8> {
    let at = |[start, end]: [f64; 2], step: usize| {
        start + (end - start) * f64_from_index(step).expect("small step") / 3.0
    };
    // Controls along `u` for each sampled `t`, then along `t`.
    let along_u: [[[f64; 4]; 3]; 4] = std::array::from_fn(|j| {
        std::array::from_fn(|axis| {
            cubic_controls(std::array::from_fn(|i| {
                expected_offset_point(at(OFFSET_U, i), at(OFFSET_T, j))[axis]
            }))
        })
    });
    let poles: [[[f64; 4]; 3]; 4] = std::array::from_fn(|i| {
        std::array::from_fn(|axis| cubic_controls(std::array::from_fn(|j| along_u[j][axis][i])))
    });

    let mut block = Vec::new();
    t_ident(&mut block, "nubs");
    t_long(&mut block, 3);
    t_long(&mut block, 3);
    for _ in 0..4 {
        push_native_enum(&mut block, 0);
    }
    t_long(&mut block, 2);
    t_long(&mut block, 2);
    for knot in OFFSET_U.into_iter().chain(OFFSET_T) {
        t_dbl(&mut block, knot);
        t_long(&mut block, 3);
    }
    // The block stores the `t` index outside the `u` index.
    for j in 0..4 {
        for u_controls in &poles {
            for axis in u_controls {
                t_dbl(&mut block, axis[j]);
            }
        }
    }
    block
}

#[test]
fn a_decoded_offset_over_a_helix_surface_evaluates_onto_its_solved_cache() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;

    let smbh = offset_over_helix_with_tail_smbh("helix_spl_line", false, false, false, |surface| {
        push_solved_revision_surface_tail(surface, &solved_offset_block(), OFFSET_FIT_TOLERANCE);
    });
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("offset surface decode");
    let ir = decoded.ir();
    let construction = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| {
            matches!(
                procedural.definition(),
                ProceduralSurfaceDefinition::Offset(_)
            )
        })
        .expect("offset construction");
    let carrier = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.geometry.procedural_construction() == Some(&construction.id))
        .expect("offset carrier");
    let validation = cadmpeg_ir::validate_neutral(ir).unwrap();
    assert!(
        !validation.findings.iter().any(|finding| {
            finding.entity.as_deref().is_some_and(|entity| {
                entity == carrier.id.as_str() || entity == construction.id.as_str()
            })
        }),
        "{:#?}",
        validation.findings
    );
    let index = cadmpeg_ir::index::ModelIndex::build(ir);
    // Millimeters.
    let fit_tolerance = OFFSET_FIT_TOLERANCE * 10.0;
    for u in [-0.5, -0.2, 0.1, 0.5] {
        for t in [0.5, 0.55, 0.64, 0.7] {
            let evaluated = cadmpeg_ir::eval::model_surface_point_by_id(
                EvaluationAdmission::Standard,
                &index,
                &carrier.id,
                u,
                t,
            )
            .expect("offset point by surface id")
            .get();
            let cached = cadmpeg_ir::eval::model_surface_point(
                EvaluationAdmission::Standard,
                &index,
                &carrier.geometry,
                u,
                t,
            )
            .expect("solved cache point")
            .get();
            let distance = cadmpeg_ir::math::Point3::distance(evaluated, cached);
            assert!(distance <= fit_tolerance, "({u}, {t}): {distance}");
        }
    }
}

mod rolling_ball;
