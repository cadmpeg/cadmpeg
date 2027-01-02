// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit tests for family metadata, parameter formulas, sketch loops,
//! analytical solid volume/bounds checks, and CADIR emission.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::design::expr::Expression;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::CadIr;

use crate::family::emit::{emit_family_doc_indexed, EmitIndex};
use crate::family::geometry::{
    analyze_extrusion, analyze_revolution, analyze_straight_sweep, ExtrusionForm, FamilyForm,
    FormVisibility, RevolutionForm, SweepForm, SweepProfileSpec,
};
use crate::family::sketch::{
    assemble_profile_loops, Curve2, Curve3, FamilyDimKind, FamilyDimRecord, FamilyDimSegment,
    PlaneFrame, RefPlaneRecord, SketchCurveRecord, SketchPlaneRecord,
};
use crate::family::types::{
    FamilyMetadata, FamilyParamDef, FamilyParamSlot, FamilyTypeRecord, FormulaAst, ParamStorageType,
};
use crate::family::{FamilyDoc, FamilyStats};
use crate::ids::DocKey;
use crate::space;

fn xy_frame(z_ft: f64, flip_z: bool) -> PlaneFrame {
    let raw_z = [0.0, 0.0, 1.0];
    let z_axis = if flip_z { [0.0, 0.0, -1.0] } else { raw_z };
    PlaneFrame {
        origin: [0.0, 0.0, z_ft],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
        z_axis,
        raw_z,
        flip_z,
    }
}

fn down_frame(z_ft: f64) -> PlaneFrame {
    PlaneFrame {
        origin: [0.0, 0.0, z_ft],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, -1.0, 0.0],
        z_axis: [0.0, 0.0, -1.0],
        raw_z: [0.0, 0.0, -1.0],
        flip_z: false,
    }
}

fn line_rec(
    id: u64,
    sketch_id: u64,
    plane_id: u64,
    from: [f64; 3],
    to: [f64; 3],
) -> SketchCurveRecord {
    SketchCurveRecord {
        id,
        sketch_id: Some(sketch_id),
        plane_id: Some(plane_id),
        curve: Curve3::Line { from, to },
        is_axis: false,
        is_old_axis: false,
        is_reference_line: false,
    }
}

fn rect_curves_3d(
    sketch_id: u64,
    plane_id: u64,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    z: f64,
) -> Vec<SketchCurveRecord> {
    let pts = [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]];
    (0..4)
        .map(|i| {
            line_rec(
                1000 + sketch_id * 10 + u64::try_from(i).unwrap_or(0),
                sketch_id,
                plane_id,
                pts[i],
                pts[(i + 1) % 4],
            )
        })
        .collect()
}

fn assert_close(got: f64, expected: f64, tol: f64, label: &str) {
    assert!(
        (got - expected).abs() <= tol,
        "{label}: got {got}, expected {expected} (tol {tol})"
    );
}

#[test]
fn extrusion_rect_hole_and_down_facing_normal() {
    let mut planes = BTreeMap::new();
    planes.insert(
        10,
        SketchPlaneRecord {
            frame: xy_frame(0.0, false),
        },
    );
    let mut curves = rect_curves_3d(1, 10, 0.0, 0.0, 2.0, 3.0, 0.0);
    curves.extend(rect_curves_3d(1, 10, 0.5, 0.5, 1.5, 1.5, 0.0));
    let refs: Vec<&SketchCurveRecord> = curves.iter().collect();
    let ext = ExtrusionForm {
        id: 200,
        sketch_id: Some(1),
        start_ft: Some(0.0),
        end_ft: Some(4.0),
        cutting: false,
        always_ref_plane_norm: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    };
    let solid = analyze_extrusion(&ext, &refs, &planes).expect("rect-with-hole extrusion");
    let expected_vol_ft3 = (2.0 * 3.0 - 1.0 * 1.0) * 4.0;
    let mm3_per_ft3 = space::FEET_TO_MM.powi(3);
    assert_close(
        solid.volume_mm3,
        expected_vol_ft3 * mm3_per_ft3,
        1.0,
        "volume",
    );
    assert!(solid.bbox_agrees_ft([0.0, 0.0, 0.0], [2.0, 3.0, 4.0], 1.0e-6));
    assert!(!solid.reversed_normal);

    planes.insert(
        11,
        SketchPlaneRecord {
            frame: down_frame(1.0),
        },
    );
    let dcurves = rect_curves_3d(2, 11, 0.0, 0.0, 1.0, 2.0, 1.0);
    let drefs: Vec<&SketchCurveRecord> = dcurves.iter().collect();
    let dext = ExtrusionForm {
        id: 201,
        sketch_id: Some(2),
        start_ft: Some(0.0),
        end_ft: Some(3.0),
        cutting: false,
        always_ref_plane_norm: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    };
    let dsolid = analyze_extrusion(&dext, &drefs, &planes).expect("down-facing extrusion");
    assert!(dsolid.reversed_normal);
    assert!(dsolid.bbox_agrees_ft([0.0, 0.0, 1.0], [1.0, 2.0, 4.0], 1.0e-6));

    // Horizontal plane with raw_z = +Z and m_flipZ = true also extrudes along +Z when unreferenced.
    planes.insert(
        12,
        SketchPlaneRecord {
            frame: xy_frame(2.0, true),
        },
    );
    let fcurves = rect_curves_3d(3, 12, 0.0, 0.0, 1.0, 1.0, 2.0);
    let frefs: Vec<&SketchCurveRecord> = fcurves.iter().collect();
    let fext = ExtrusionForm {
        id: 202,
        sketch_id: Some(3),
        start_ft: Some(0.0),
        end_ft: Some(1.5),
        cutting: false,
        always_ref_plane_norm: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    };
    let fsolid = analyze_extrusion(&fext, &frefs, &planes).expect("flipped horizontal extrusion");
    assert!(fsolid.reversed_normal);
    assert!(fsolid.bbox_agrees_ft([0.0, 0.0, 2.0], [1.0, 1.0, 3.5], 1.0e-6));
}

#[test]
fn extrusion_circle_and_ellipse_match_analytic_area() {
    let mut planes = BTreeMap::new();
    planes.insert(
        1,
        SketchPlaneRecord {
            frame: xy_frame(0.0, false),
        },
    );
    let mm3_per_ft3 = space::FEET_TO_MM.powi(3);

    let circle = SketchCurveRecord {
        id: 10,
        sketch_id: Some(1),
        plane_id: Some(1),
        curve: Curve3::Arc {
            center: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
            radius: 2.0,
            start: 0.0,
            end: TAU,
            is_full_circle: true,
        },
        is_axis: false,
        is_old_axis: false,
        is_reference_line: false,
    };
    let cext = ExtrusionForm {
        id: 20,
        sketch_id: Some(1),
        start_ft: Some(0.0),
        end_ft: Some(5.0),
        cutting: false,
        always_ref_plane_norm: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    };
    let csolid = analyze_extrusion(&cext, &[&circle], &planes).expect("cylinder");
    assert_close(
        csolid.volume_mm3,
        PI * 4.0 * 5.0 * mm3_per_ft3,
        10.0,
        "cylinder volume",
    );

    let ellipse = SketchCurveRecord {
        id: 11,
        sketch_id: Some(2),
        plane_id: Some(1),
        curve: Curve3::Ellipse {
            center: [0.0, 0.0, 0.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
            x_len: 3.0,
            y_len: 1.5,
            start: 0.0,
            end: TAU,
            is_full_ellipse: true,
        },
        is_axis: false,
        is_old_axis: false,
        is_reference_line: false,
    };
    let eext = ExtrusionForm {
        id: 21,
        sketch_id: Some(2),
        start_ft: Some(-1.0),
        end_ft: Some(2.0),
        cutting: false,
        always_ref_plane_norm: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    };
    let esolid = analyze_extrusion(&eext, &[&ellipse], &planes).expect("elliptical prism");
    assert_close(
        esolid.volume_mm3,
        PI * 3.0 * 1.5 * 3.0 * mm3_per_ft3,
        10.0,
        "ellipse volume",
    );
    assert!(esolid.bbox_agrees_ft([-3.0, -1.5, -1.0], [3.0, 1.5, 2.0], 1.0e-5));
}

#[test]
fn revolution_full_and_partial_match_pappus_volume() {
    let mut curves = vec![SketchCurveRecord {
        is_axis: true,
        is_old_axis: true,
        ..line_rec(1, 5, 1, [0.0, 0.0, 0.0], [0.0, 0.0, 2.0])
    }];
    let rect = [
        [1.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 0.0, 2.0],
        [1.0, 0.0, 2.0],
    ];
    for i in 0..4 {
        curves.push(line_rec(
            2 + u64::try_from(i).unwrap_or(0),
            5,
            1,
            rect[i],
            rect[(i + 1) % 4],
        ));
    }
    let refs: Vec<&SketchCurveRecord> = curves.iter().collect();
    let mm3_per_ft3 = space::FEET_TO_MM.powi(3);
    let full = RevolutionForm {
        id: 50,
        sketch_id: Some(5),
        start_angle_rad: Some(0.0),
        end_angle_rad: Some(TAU),
        cutting: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    };
    let (fsolid, old_axis) = analyze_revolution(&full, &refs).expect("full revolution");
    assert!(old_axis);
    assert_close(
        fsolid.volume_mm3,
        6.0 * PI * mm3_per_ft3,
        50.0,
        "full rev volume",
    );
    assert!(fsolid.bbox_agrees_ft([-2.0, -2.0, 0.0], [2.0, 2.0, 2.0], 1.0e-3));

    let half = RevolutionForm {
        end_angle_rad: Some(PI),
        ..full
    };
    let (hsolid, _) = analyze_revolution(&half, &refs).expect("partial revolution");
    assert_close(
        hsolid.volume_mm3,
        3.0 * PI * mm3_per_ft3,
        50.0,
        "half rev volume",
    );
}

#[test]
fn straight_sweep_matches_prism_volume_and_bbox() {
    let path = vec![Curve3::Line {
        from: [0.0, 0.0, 0.0],
        to: [0.0, 0.0, 5.0],
    }];
    let profile = vec![
        Curve3::Line {
            from: [0.0, 0.0, 0.0],
            to: [1.0, 0.0, 0.0],
        },
        Curve3::Line {
            from: [1.0, 0.0, 0.0],
            to: [1.0, 2.0, 0.0],
        },
        Curve3::Line {
            from: [1.0, 2.0, 0.0],
            to: [0.0, 2.0, 0.0],
        },
        Curve3::Line {
            from: [0.0, 2.0, 0.0],
            to: [0.0, 0.0, 0.0],
        },
    ];
    let solid =
        analyze_straight_sweep(&path, &profile, None, &BTreeMap::new()).expect("straight sweep");
    let mm3_per_ft3 = space::FEET_TO_MM.powi(3);
    assert_close(solid.volume_mm3, 10.0 * mm3_per_ft3, 1.0, "sweep volume");
    assert!(solid.bbox_agrees_ft([0.0, 0.0, 0.0], [1.0, 2.0, 5.0], 1.0e-5));
}

#[test]
fn formula_ast_maps_verified_comparison_opcodes_and_size_lookup() {
    let doc = DocKey::Main;
    // Verified on real files: BinaryOperatorExpression 6='=', 7='>', 8='<'.
    let eq_ast = FormulaAst::Function {
        code: 10,
        args: vec![
            FormulaAst::Binary {
                op: 6,
                left: Box::new(FormulaAst::Param(1)),
                right: Box::new(FormulaAst::Number {
                    value: 1.0,
                    spec_type_id: None,
                }),
            },
            FormulaAst::Number {
                value: 2.0,
                spec_type_id: None,
            },
            FormulaAst::Binary {
                op: 8,
                left: Box::new(FormulaAst::Param(1)),
                right: Box::new(FormulaAst::Number {
                    value: 5.0,
                    spec_type_id: None,
                }),
            },
        ],
    };
    let mut unsupported = false;
    let neutral = eq_ast.to_cadir_expression(doc, &mut unsupported);
    assert!(!unsupported);
    match neutral {
        Expression::Neutral(inner) => match &inner.0 {
            cadmpeg_ir::design::expr::Node::If { cases, otherwise } => {
                assert_eq!(cases.len(), 1);
                assert!(matches!(
                    &cases[0].0,
                    cadmpeg_ir::design::expr::Node::Binary {
                        op: cadmpeg_ir::design::expr::BinaryOp::Equal,
                        ..
                    }
                ));
                assert!(matches!(
                    otherwise.as_ref(),
                    cadmpeg_ir::design::expr::Node::Binary {
                        op: cadmpeg_ir::design::expr::BinaryOp::Less,
                        ..
                    }
                ));
            }
            other => panic!("expected conditional node, got {other:?}"),
        },
        Expression::Source { .. } => panic!("expected neutral expression"),
    }

    let src_text = FormulaAst::Binary {
        op: 6,
        left: Box::new(FormulaAst::Param(1)),
        right: Box::new(FormulaAst::Param(2)),
    }
    .to_source_text();
    assert_eq!(src_text, "(p(1) = p(2))");

    let lookup_ast = FormulaAst::Function {
        code: 21,
        args: vec![FormulaAst::Text("table".to_owned())],
    };
    let mut lookup_unsupported = false;
    let lookup_expr = lookup_ast.to_cadir_expression(doc, &mut lookup_unsupported);
    assert!(lookup_unsupported);
    assert!(matches!(lookup_expr, Expression::Source { .. }));
}

#[test]
fn sketch_loop_assembly_orders_outer_and_hole() {
    let curves = vec![
        Curve2::Line {
            from: [0.0, 0.0],
            to: [4.0, 0.0],
        },
        Curve2::Line {
            from: [4.0, 0.0],
            to: [4.0, 4.0],
        },
        Curve2::Line {
            from: [4.0, 4.0],
            to: [0.0, 4.0],
        },
        Curve2::Line {
            from: [0.0, 4.0],
            to: [0.0, 0.0],
        },
        Curve2::Line {
            from: [1.0, 1.0],
            to: [1.0, 2.0],
        },
        Curve2::Line {
            from: [1.0, 2.0],
            to: [2.0, 2.0],
        },
        Curve2::Line {
            from: [2.0, 2.0],
            to: [2.0, 1.0],
        },
        Curve2::Line {
            from: [2.0, 1.0],
            to: [1.0, 1.0],
        },
    ];
    let loops = assemble_profile_loops(&curves).expect("two closed loops");
    assert_eq!(loops.len(), 2);
    assert_close(loops[0].signed_area, 16.0, 1.0e-6, "outer area");
    assert_close(loops[1].signed_area.abs(), 1.0, 1.0e-6, "hole area");
}

#[test]
fn a_sketch_loop_that_crosses_itself_is_refused() {
    let corners = [[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 3.0]];
    let curves: Vec<Curve2> = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&from, &to)| Curve2::Line { from, to })
        .collect();
    assert_eq!(
        assemble_profile_loops(&curves).err(),
        Some("sketch loops cross".to_owned())
    );
}

#[test]
fn emit_family_doc_produces_valid_root_and_embedded_cadir() {
    let mut fdoc = FamilyDoc::new(DocKey::Main);
    fdoc.metadata = Some(FamilyMetadata {
        element_id: 17,
        name: Some("SyntheticTable".to_owned()),
        omni_class_code: Some("23.40.20.00".to_owned()),
        is_shared: true,
        types: vec![
            FamilyTypeRecord {
                name: Some("Small".to_owned()),
                is_current: true,
                slots: vec![FamilyParamSlot {
                    param_id: 100,
                    raw_double: Some(2.0),
                    raw_int: None,
                    raw_str: None,
                    raw_elem_id: None,
                    is_instance: false,
                    is_reporting: false,
                    formula: None,
                }],
            },
            FamilyTypeRecord {
                name: Some("Large".to_owned()),
                is_current: false,
                slots: vec![FamilyParamSlot {
                    param_id: 100,
                    raw_double: Some(4.0),
                    raw_int: None,
                    raw_str: None,
                    raw_elem_id: None,
                    is_instance: false,
                    is_reporting: true,
                    formula: None,
                }],
            },
        ],
        ..FamilyMetadata::default()
    });
    fdoc.param_defs.insert(
        100,
        FamilyParamDef {
            id: 100,
            caption: Some("Width".to_owned()),
            def_class: "ParamDefValue".to_owned(),
            spec_type_id: Some("autodesk.spec.aec:length-2.0.0".to_owned()),
            storage_type: ParamStorageType::Double,
            ..FamilyParamDef::default()
        },
    );
    fdoc.ref_planes.insert(
        5,
        RefPlaneRecord {
            id: 5,
            name: Some("Center".to_owned()),
            free_end: [1.0, 0.0, 0.0],
            bubble_end: [0.0, 0.0, 0.0],
            cut_vec: [0.0, 1.0, 0.0],
            ref_name_code: Some(0),
            defines_origin: true,
            defines_wall_closure: false,
        },
    );
    fdoc.sketch_planes.insert(
        10,
        SketchPlaneRecord {
            frame: xy_frame(0.0, false),
        },
    );
    for crv in rect_curves_3d(1, 10, 0.0, 0.0, 2.0, 1.0, 0.0) {
        fdoc.curves.insert(crv.id, crv);
    }
    fdoc.dims.push(FamilyDimRecord {
        id: 50,
        kind: FamilyDimKind::Linear,
        sketch_id: Some(1),
        segments: vec![FamilyDimSegment {
            label_param_id: Some(100),
        }],
        use_equality_formula: false,
    });
    fdoc.forms.push(FamilyForm::Extrusion(ExtrusionForm {
        id: 200,
        sketch_id: Some(1),
        start_ft: Some(0.0),
        end_ft: Some(FRAC_PI_2),
        cutting: false,
        always_ref_plane_norm: false,
        material_id: None,
        visibility: FormVisibility::from_raw_flags(Some(0xe03e)),
        bindings: Vec::new(),
    }));
    fdoc.forms.push(FamilyForm::Sweep(SweepForm {
        id: 201,
        path_sketch_id: None,
        path_3d_id: Some(300),
        profile: Some(SweepProfileSpec {
            sketch_id: Some(1),
            family_symbol_id: None,
            profile_ref_plane_id: None,
            angle_rad: 0.0,
            x_offset_ft: 0.0,
            y_offset_ft: 0.0,
            flipped_x: false,
        }),
        is_segmented: false,
        cutting: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    }));

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let mut stats = FamilyStats::default();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::default())
            .expect("decode context");
    let idx = EmitIndex::build(&ir);
    emit_family_doc_indexed(&ctx, &fdoc, true, &mut ir, &mut losses, &mut stats, &idx)
        .expect("emit root family");
    assert_eq!(stats.parameters, 1);
    assert_eq!(stats.configurations, 2);
    assert_eq!(stats.labeled_dims, 1);
    assert_eq!(stats.extrusions_rebuilt, 1);
    assert_eq!(ir.design.configurations.len(), 2);
    assert_eq!(ir.design.scopes.len(), 1);
    assert!(ir.design.features.iter().any(|f| {
        if let FeatureOperation::Extrude(ext) = &f.definition.operation {
            matches!(
                ext.native_options
                    .get(&cadmpeg_ir::codec_name!("rvt:detail_coarse")),
                Some(NativeOption::Bool(_))
            )
        } else {
            false
        }
    }));

    let mut embedded = FamilyDoc::new(DocKey::Family([0xab; 16]));
    embedded.metadata = Some(FamilyMetadata {
        element_id: 17,
        name: Some("NestedPart".to_owned()),
        ..FamilyMetadata::default()
    });
    let mut estats = FamilyStats::default();
    let eidx = EmitIndex::build(&ir);
    emit_family_doc_indexed(
        &ctx,
        &embedded,
        false,
        &mut ir,
        &mut losses,
        &mut estats,
        &eidx,
    )
    .expect("emit embedded family");
    assert_eq!(ir.model.product_definitions.len(), 2);
    assert!(ir
        .design
        .parameters
        .iter()
        .all(|p| p.definition != ParameterDefinition::Driven));
}

#[test]
fn raw_bytes_family_dispatch_skips_elem_minus_one_and_separates_profile_ids() {
    use crate::dispatch::{DispatchTable, ElementSink};
    use crate::ids;
    use crate::reader::{decode_graph, GraphLimits};
    use crate::schema;
    use crate::test_support::SchemaBuilder;

    for id_base in [4_u32, 11] {
        let mut sb = SchemaBuilder::new(true);
        let id_field = if id_base == 4 { "m_id" } else { "m_id64" };
        let elem_id_cls = sb.add_class("ElementId", 0, &[(id_field, id_base, None)]);
        let slot_cls = sb.add_class(
            "FamilyParamSlot",
            0,
            &[
                ("m_paramId", 14, Some(elem_id_cls)),
                ("m_elemId", 14, Some(elem_id_cls)),
            ],
        );
        let fparams_cls = sb.add_class("FamilyParams", 0, &[("m_params", 0x500e, Some(slot_cls))]);
        let fam_cls = sb.add_class(
            "Family",
            0,
            &[("m_name", 0x6008, None), ("m_pParams", 0x010e, None)],
        );
        let sch = schema::parse(None, &sb.finish()).unwrap().unwrap();
        let mut body = Vec::new();
        body.extend_from_slice(&fam_cls.to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes()); // empty m_name (owner family)
        body.extend_from_slice(&1_u32.to_le_bytes()); // ptr to FamilyParams
        body.extend_from_slice(&fparams_cls.to_le_bytes());
        body.extend_from_slice(&1_u32.to_le_bytes()); // 1 slot
        if id_base == 4 {
            body.extend_from_slice(&100_i32.to_le_bytes());
            body.extend_from_slice(&(-1_i32).to_le_bytes());
        } else {
            body.extend_from_slice(&100_i64.to_le_bytes());
            body.extend_from_slice(&(-1_i64).to_le_bytes());
        }
        let limits = GraphLimits::for_body_len(body.len());
        let graph = decode_graph(None, &body, &sch, None, &limits)
            .unwrap()
            .unwrap();
        assert!(graph.is_complete());

        let mut model = crate::model::RvtModel::default();
        let mut placement = crate::structure::PlacementData::default();
        let mut building = crate::building::BuildingModel::default();
        let mut views = crate::views::ViewsData::default();
        let mut families = crate::family::FamilyCollector::default();
        let table = DispatchTable::default_table();
        let summary = crate::model::ElementSummary {
            id: 7,
            doc: Some(DocKey::Main),
            class_name: "Family".to_owned(),
            ..crate::model::ElementSummary::default()
        };
        let mut sink = ElementSink {
            doc_key: DocKey::Main,
            model: &mut model,
            placement: &mut placement,
            building: &mut building,
            views: &mut views,
            families: &mut families,
        };
        assert!(table.dispatch(&summary, &graph, &mut sink));
        let mut ir = CadIr::empty();
        let mut attrs = BTreeMap::new();
        let mut losses = Vec::new();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .unwrap();
        families
            .emit_all(
                &ctx,
                crate::dialect::DocumentKind::Family,
                &mut ir,
                &mut attrs,
                &mut losses,
            )
            .unwrap();
        assert!(
            ir.design.parameters.iter().all(|p| {
                !matches!(&p.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Text(t)) if t == "elem:-1")
            }),
            "leaked elem:-1 sentinel for id_base={id_base}"
        );
    }

    // Profile-symbol sketch entity IDs cannot collide with curve IDs.
    let profile_id = ids::family_profile_sketch_entity_id(DocKey::Main, 10, 3);
    let curve_id = ids::family_sketch_entity_id(DocKey::Main, 10_003);
    assert_ne!(profile_id.as_str(), curve_id.as_str());

    // HermiteSpline converts to NURBS spatial curve and failed sweep emits FormRebuildSkipped.
    let mut fdoc = FamilyDoc::new(DocKey::Main);
    fdoc.metadata = Some(FamilyMetadata {
        element_id: 1,
        ..FamilyMetadata::default()
    });
    fdoc.paths_3d.insert(
        50,
        crate::family::sketch::Path3dRecord {
            id: 50,
            curves: vec![Curve3::HermiteSpline {
                points: vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
                tangents: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                params: vec![0.0, 1.0],
            }],
        },
    );
    fdoc.profile_symbol_loops.insert(
        60,
        vec![Curve3::Line {
            from: [0.0, 0.0, 0.0],
            to: [1.0, 0.0, 0.0],
        }],
    );
    fdoc.forms.push(FamilyForm::Sweep(SweepForm {
        id: 70,
        path_sketch_id: None,
        path_3d_id: Some(50),
        profile: Some(SweepProfileSpec {
            sketch_id: None,
            family_symbol_id: Some(60),
            profile_ref_plane_id: None,
            angle_rad: 0.0,
            x_offset_ft: 0.0,
            y_offset_ft: 0.0,
            flipped_x: false,
        }),
        is_segmented: false,
        cutting: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    }));
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let mut stats = FamilyStats::default();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::default())
            .unwrap();
    let idx = EmitIndex::build(&ir);
    emit_family_doc_indexed(&ctx, &fdoc, true, &mut ir, &mut losses, &mut stats, &idx).unwrap();
    assert_eq!(ir.design.spatial_sketch_entities.len(), 1);
    assert!(losses
        .iter()
        .any(|n| crate::loss::RvtLossCode::FormRebuildSkipped.matches(n)));
}

#[test]
fn blend_and_swept_blend_keep_unread_section_and_refuse_when_none_reads() {
    use crate::family::geometry::{BlendForm, SweptBlendForm};
    use cadmpeg_ir::design::ops::swept::SectionForm;
    use cadmpeg_ir::design::selection::Picks;

    let mut fdoc = FamilyDoc::new(DocKey::Main);
    fdoc.sketch_planes.insert(
        1,
        SketchPlaneRecord {
            frame: xy_frame(0.0, false),
        },
    );
    fdoc.curves.insert(
        10,
        SketchCurveRecord {
            id: 10,
            sketch_id: Some(1),
            plane_id: Some(1),
            curve: Curve3::Line {
                from: [0.0, 0.0, 0.0],
                to: [1.0, 0.0, 0.0],
            },
            is_axis: false,
            is_old_axis: false,
            is_reference_line: false,
        },
    );
    fdoc.profile_symbol_loops.insert(
        60,
        vec![Curve3::Line {
            from: [0.0, 0.0, 0.0],
            to: [1.0, 0.0, 0.0],
        }],
    );
    fdoc.forms.push(FamilyForm::Blend(BlendForm {
        id: 100,
        sketch_ids: vec![1, 999],
        first_offset_ft: None,
        second_offset_ft: None,
        vertex_pairs: Vec::new(),
        cutting: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    }));
    fdoc.forms.push(FamilyForm::SweptBlend(SweptBlendForm {
        id: 101,
        path_sketch_id: None,
        profiles: vec![
            SweepProfileSpec {
                sketch_id: None,
                family_symbol_id: Some(60),
                profile_ref_plane_id: None,
                angle_rad: 0.0,
                x_offset_ft: 0.0,
                y_offset_ft: 0.0,
                flipped_x: false,
            },
            SweepProfileSpec {
                sketch_id: Some(999),
                family_symbol_id: None,
                profile_ref_plane_id: None,
                angle_rad: 0.0,
                x_offset_ft: 0.0,
                y_offset_ft: 0.0,
                flipped_x: false,
            },
        ],
        vertex_pairs: Vec::new(),
        cutting: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    }));
    fdoc.forms.push(FamilyForm::Blend(BlendForm {
        id: 102,
        sketch_ids: vec![998, 999],
        first_offset_ft: None,
        second_offset_ft: None,
        vertex_pairs: Vec::new(),
        cutting: false,
        material_id: None,
        visibility: FormVisibility::default(),
        bindings: Vec::new(),
    }));

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let mut stats = FamilyStats::default();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::default())
            .unwrap();
    let idx = EmitIndex::build(&ir);
    emit_family_doc_indexed(&ctx, &fdoc, true, &mut ir, &mut losses, &mut stats, &idx).unwrap();
    let forms: Vec<_> = ir
        .design
        .features
        .iter()
        .filter(|f| !matches!(f.definition.operation, FeatureOperation::Sketch(_)))
        .collect();
    assert_eq!(forms.len(), 3);
    for idx in [0, 1] {
        let FeatureOperation::Loft(loft) = &forms[idx].definition.operation else {
            panic!("expected loft at {idx}");
        };
        assert_eq!(loft.sections.len(), 2);
        let SectionForm::Profile(second) = &loft.sections[1].form else {
            panic!("expected profile section");
        };
        assert_eq!(second.picks, Picks::Unread);
    }
    assert!(matches!(
        forms[2].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert!(losses
        .iter()
        .any(|n| crate::loss::RvtLossCode::FormUnreadable.matches(n)
            && n.message.contains("has no readable sketch section")));
}

#[test]
fn a_loose_line_at_a_corner_keeps_the_profile_loop() {
    let line = |from, to| Curve2::Line { from, to };
    let curves = vec![
        line([0.0, 0.0], [4.0, 0.0]),
        line([4.0, 0.0], [4.0, 4.0]),
        line([4.0, 4.0], [0.0, 4.0]),
        line([0.0, 4.0], [0.0, 0.0]),
        line([4.0, 4.0], [6.0, 6.0]),
    ];
    let loops = assemble_profile_loops(&curves).expect("the closed loop");
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].members.len(), 4);
}

#[test]
fn an_outline_with_a_gap_is_not_left_out_of_the_profile() {
    let line = |from, to| Curve2::Line { from, to };
    let curves = vec![
        line([0.0, 0.0], [4.0, 0.0]),
        line([4.0, 0.0], [4.0, 4.0]),
        line([4.0, 4.0], [0.0, 4.0]),
        line([0.0, 4.0], [0.0, 1.0]),
        Curve2::Arc {
            center: [2.0, 2.0],
            x_axis: [1.0, 0.0],
            y_axis: [0.0, 1.0],
            radius: 1.0,
            start: 0.0,
            end: std::f64::consts::TAU,
            is_full_circle: true,
        },
    ];
    let Err(reason) = assemble_profile_loops(&curves) else {
        panic!("the outline with a gap must not give a profile");
    };
    assert_eq!(reason, "sketch loop failed to close");
}
