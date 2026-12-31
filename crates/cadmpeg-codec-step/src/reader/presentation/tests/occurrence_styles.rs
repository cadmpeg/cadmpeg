// SPDX-License-Identifier: Apache-2.0
//! Occurrence-scoped `PRESENTATION_STYLE_BY_CONTEXT` and override suppression.

use super::super::context::path_covers;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::test_support::exchange::decode_source;
use crate::test_support::{assert_retains, assert_valid, has_loss, retains_record};

const GREY: (f64, f64, f64) = (0.5, 0.5, 0.5);
const RED: (f64, f64, f64) = (1.0, 0.0, 0.0);
const GREEN: (f64, f64, f64) = (0.0, 1.0, 0.0);
const BLUE: (f64, f64, f64) = (0.0, 0.0, 1.0);

/// Minimal two-face shell body (`#31`) with faces `#29` and `#38` in a part
/// definition (`#105`), placed twice (`#201`, `#202`) in assembly `#102`.
///
/// `#205` is the `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` of occurrence `#201`,
/// and `#210` is that of occurrence `#202`.
fn flat_assembly(extra_records: &str) -> String {
    format!(
        "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('occurrence style fixture'),'2;1');
FILE_NAME('occ-styles','2026-12-25T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 1 1 4 }}'));
ENDSEC;
DATA;
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());
#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('model','3D'));
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(10.,0.,0.));
#12=CARTESIAN_POINT('',(0.,10.,0.));
#13=CARTESIAN_POINT('',(10.,10.,0.));
#14=VERTEX_POINT('',#10);
#15=VERTEX_POINT('',#11);
#16=VERTEX_POINT('',#12);
#17=VERTEX_POINT('',#13);
#18=DIRECTION('',(0.,0.,1.));
#19=DIRECTION('',(1.,0.,0.));
#20=DIRECTION('',(-1.,1.,0.));
#21=DIRECTION('',(0.,-1.,0.));
#22=DIRECTION('',(0.,1.,0.));
#23=VECTOR('',#19,10.);
#24=VECTOR('',#20,14.142135623730951);
#25=VECTOR('',#21,10.);
#26=VECTOR('',#22,10.);
#27=LINE('',#10,#23);
#28=LINE('',#11,#24);
#39=LINE('',#12,#25);
#40=LINE('',#11,#26);
#41=LINE('',#13,#23);
#42=EDGE_CURVE('',#14,#15,#27,.T.);
#43=EDGE_CURVE('',#15,#16,#28,.T.);
#44=EDGE_CURVE('',#16,#14,#39,.T.);
#45=EDGE_CURVE('',#15,#17,#40,.T.);
#46=EDGE_CURVE('',#17,#16,#41,.F.);
#47=ORIENTED_EDGE('',*,*,#42,.T.);
#48=ORIENTED_EDGE('',*,*,#43,.T.);
#49=ORIENTED_EDGE('',*,*,#44,.T.);
#50=EDGE_LOOP('',(#47,#48,#49));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=AXIS2_PLACEMENT_3D('',#10,#18,#19);
#53=PLANE('',#52);
#29=ADVANCED_FACE('first face',(#51),#53,.T.);
#54=ORIENTED_EDGE('',*,*,#45,.T.);
#55=ORIENTED_EDGE('',*,*,#46,.T.);
#56=ORIENTED_EDGE('',*,*,#43,.F.);
#57=EDGE_LOOP('',(#54,#55,#56));
#58=FACE_OUTER_BOUND('',#57,.T.);
#38=ADVANCED_FACE('second face',(#58),#53,.T.);
#30=OPEN_SHELL('',(#29,#38));
#31=SHELL_BASED_SURFACE_MODEL('part body',(#30));
#32=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('part',(#31,#52),#4);
#90=APPLICATION_CONTEXT('managed model based 3d engineering');
#91=PRODUCT_CONTEXT('',#90,'mechanical');
#92=PRODUCT_DEFINITION_CONTEXT('part definition',#90,'design');
#100=PRODUCT('asm','Assembly','',(#91));
#101=PRODUCT_DEFINITION_FORMATION('','',#100);
#102=PRODUCT_DEFINITION('asm','',#101,#92);
#103=PRODUCT('part','Part','',(#91));
#104=PRODUCT_DEFINITION_FORMATION('','',#103);
#105=PRODUCT_DEFINITION('part','',#104,#92);
#106=SHAPE_REPRESENTATION('asm',(#52),#4);
#107=PRODUCT_DEFINITION_SHAPE('','',#102);
#108=SHAPE_DEFINITION_REPRESENTATION(#107,#106);
#109=PRODUCT_DEFINITION_SHAPE('','',#105);
#110=SHAPE_DEFINITION_REPRESENTATION(#109,#32);
#201=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-1','First copy','',#102,#105,$);
#202=NEXT_ASSEMBLY_USAGE_OCCURRENCE('occ-2','Second copy','',#102,#105,$);
#203=PRODUCT_DEFINITION_SHAPE('','',#201);
#204=ITEM_DEFINED_TRANSFORMATION('','',#52,#52);
#206=(REPRESENTATION_RELATIONSHIP('','',#32,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#204) SHAPE_REPRESENTATION_RELATIONSHIP());
#205=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#206,#203);
#207=CARTESIAN_POINT('',(20.,0.,0.));
#208=AXIS2_PLACEMENT_3D('',#207,#18,#19);
#209=ITEM_DEFINED_TRANSFORMATION('','',#52,#208);
#211=PRODUCT_DEFINITION_SHAPE('','',#202);
#212=(REPRESENTATION_RELATIONSHIP('','',#32,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#209) SHAPE_REPRESENTATION_RELATIONSHIP());
#210=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#212,#211);
{extra_records}
ENDSEC;
END-ISO-10303-21;
"
    )
}

/// Nested assembly: `#102` (Root) places `#112` (Sub) twice (`#221` via CDSR
/// `#225`, `#222` via CDSR `#230`), and `#112` (Sub) places `#105` (Part with
/// body `#31`) twice (`#231` via CDSR `#235`, `#232` via CDSR `#240`).
fn nested_assembly(extra_records: &str) -> String {
    format!(
        "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('nested occurrence style fixture'),'2;1');
FILE_NAME('nested-occ-styles','2026-12-25T00:00:00',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF {{ 1 0 10303 442 1 1 4 }}'));
ENDSEC;
DATA;
#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#3=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());
#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('model','3D'));
#10=CARTESIAN_POINT('',(0.,0.,0.));
#11=CARTESIAN_POINT('',(10.,0.,0.));
#12=CARTESIAN_POINT('',(0.,10.,0.));
#14=VERTEX_POINT('',#10);
#15=VERTEX_POINT('',#11);
#16=VERTEX_POINT('',#12);
#18=DIRECTION('',(0.,0.,1.));
#19=DIRECTION('',(1.,0.,0.));
#20=DIRECTION('',(-1.,1.,0.));
#21=DIRECTION('',(0.,-1.,0.));
#23=VECTOR('',#19,10.);
#24=VECTOR('',#20,14.142135623730951);
#25=VECTOR('',#21,10.);
#27=LINE('',#10,#23);
#28=LINE('',#11,#24);
#39=LINE('',#12,#25);
#42=EDGE_CURVE('',#14,#15,#27,.T.);
#43=EDGE_CURVE('',#15,#16,#28,.T.);
#44=EDGE_CURVE('',#16,#14,#39,.T.);
#47=ORIENTED_EDGE('',*,*,#42,.T.);
#48=ORIENTED_EDGE('',*,*,#43,.T.);
#49=ORIENTED_EDGE('',*,*,#44,.T.);
#50=EDGE_LOOP('',(#47,#48,#49));
#51=FACE_OUTER_BOUND('',#50,.T.);
#52=AXIS2_PLACEMENT_3D('',#10,#18,#19);
#53=PLANE('',#52);
#29=ADVANCED_FACE('part face',(#51),#53,.T.);
#30=OPEN_SHELL('',(#29));
#31=SHELL_BASED_SURFACE_MODEL('part body',(#30));
#32=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('part',(#31,#52),#4);
#90=APPLICATION_CONTEXT('managed model based 3d engineering');
#91=PRODUCT_CONTEXT('',#90,'mechanical');
#92=PRODUCT_DEFINITION_CONTEXT('part definition',#90,'design');
#100=PRODUCT('root','Root','',(#91));
#101=PRODUCT_DEFINITION_FORMATION('','',#100);
#102=PRODUCT_DEFINITION('root','',#101,#92);
#110=PRODUCT('sub','Subassembly','',(#91));
#111=PRODUCT_DEFINITION_FORMATION('','',#110);
#112=PRODUCT_DEFINITION('sub','',#111,#92);
#103=PRODUCT('part','Part','',(#91));
#104=PRODUCT_DEFINITION_FORMATION('','',#103);
#105=PRODUCT_DEFINITION('part','',#104,#92);
#106=SHAPE_REPRESENTATION('root',(#52),#4);
#107=PRODUCT_DEFINITION_SHAPE('','',#102);
#108=SHAPE_DEFINITION_REPRESENTATION(#107,#106);
#113=SHAPE_REPRESENTATION('sub',(#52),#4);
#114=PRODUCT_DEFINITION_SHAPE('','',#112);
#115=SHAPE_DEFINITION_REPRESENTATION(#114,#113);
#109=PRODUCT_DEFINITION_SHAPE('','',#105);
#116=SHAPE_DEFINITION_REPRESENTATION(#109,#32);
#204=ITEM_DEFINED_TRANSFORMATION('','',#52,#52);
#207=CARTESIAN_POINT('',(20.,0.,0.));
#208=AXIS2_PLACEMENT_3D('',#207,#18,#19);
#209=ITEM_DEFINED_TRANSFORMATION('','',#52,#208);
#221=NEXT_ASSEMBLY_USAGE_OCCURRENCE('sub-1','Sub one','',#102,#112,$);
#222=NEXT_ASSEMBLY_USAGE_OCCURRENCE('sub-2','Sub two','',#102,#112,$);
#223=PRODUCT_DEFINITION_SHAPE('','',#221);
#224=(REPRESENTATION_RELATIONSHIP('','',#113,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#204) SHAPE_REPRESENTATION_RELATIONSHIP());
#225=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#224,#223);
#228=PRODUCT_DEFINITION_SHAPE('','',#222);
#229=(REPRESENTATION_RELATIONSHIP('','',#113,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#209) SHAPE_REPRESENTATION_RELATIONSHIP());
#230=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#229,#228);
#231=NEXT_ASSEMBLY_USAGE_OCCURRENCE('part-1','Part one','',#112,#105,$);
#232=NEXT_ASSEMBLY_USAGE_OCCURRENCE('part-2','Part two','',#112,#105,$);
#233=PRODUCT_DEFINITION_SHAPE('','',#231);
#234=(REPRESENTATION_RELATIONSHIP('','',#32,#113) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#204) SHAPE_REPRESENTATION_RELATIONSHIP());
#235=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#234,#233);
#238=PRODUCT_DEFINITION_SHAPE('','',#232);
#239=(REPRESENTATION_RELATIONSHIP('','',#32,#113) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#209) SHAPE_REPRESENTATION_RELATIONSHIP());
#240=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#239,#238);
{extra_records}
ENDSEC;
END-ISO-10303-21;
"
    )
}

fn surface_style_chain(base_id: u64, name: &str, rgb: (f64, f64, f64)) -> String {
    let (red, green, blue) = rgb;
    let color_id = base_id;
    let fill_color_id = base_id + 1;
    let fill_area_id = base_id + 2;
    let style_fill_id = base_id + 3;
    let side_style_id = base_id + 4;
    let style_usage_id = base_id + 5;
    format!(
        "\
#{color_id}=COLOUR_RGB('{name}',{red},{green},{blue});
#{fill_color_id}=FILL_AREA_STYLE_COLOUR('',#{color_id});
#{fill_area_id}=FILL_AREA_STYLE('',(#{fill_color_id}));
#{style_fill_id}=SURFACE_STYLE_FILL_AREA(#{fill_area_id});
#{side_style_id}=SURFACE_SIDE_STYLE('',(#{style_fill_id}));
#{style_usage_id}=SURFACE_STYLE_USAGE(.BOTH.,#{side_style_id});"
    )
}

fn occ_path(ids: &[u64]) -> OccurrencePath {
    OccurrencePath(
        ids.iter()
            .map(|id| {
                PathStep::new(StepRef::Occurrence(
                    OccurrenceId::mint(format!("step:product:occurrence#{id}"))
                        .expect("valid occurrence id"),
                ))
            })
            .collect(),
    )
}

fn rgb_of(color: Option<Color>) -> Option<(f64, f64, f64)> {
    color.map(|c| (c.r(), c.g(), c.b()))
}

fn binding_rgb(
    ir: &CadIr,
    binding: &cadmpeg_ir::appearance::AppearanceBinding,
) -> Option<(f64, f64, f64)> {
    ir.model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .and_then(|appearance| appearance.base_color)
        .map(|c| (c.r(), c.g(), c.b()))
}

#[test]
fn occurrence_style_override_preserves_base_colour_and_styles_only_the_named_occurrence() {
    let source = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#205);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "occ red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    let body_bindings: Vec<_> = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| binding.target.entity == AppearanceTarget::Body(body_id.clone()))
        .collect();
    assert_eq!(body_bindings.len(), 2, "bindings: {body_bindings:#?}");

    let base = body_bindings
        .iter()
        .find(|binding| binding.target.path.is_none())
        .expect("base body binding");
    assert_eq!(base.precedence, None);
    assert_eq!(binding_rgb(ir, base), Some(GREY));

    let placed = body_bindings
        .iter()
        .find(|binding| binding.target.path == Some(occ_path(&[201])))
        .expect("first-occurrence body binding");
    assert_eq!(placed.precedence, Some(AppearancePrecedence::Nearest));
    assert_eq!(binding_rgb(ir, placed), Some(RED));

    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget::new(AppearanceTarget::Body(
                body_id.clone()
            )))
            .expect("base colour resolves")
        ),
        Some(GREY)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("first occurrence colour resolves")
        ),
        Some(RED)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[202])),
                state: None,
            })
            .expect("second occurrence colour resolves")
        ),
        Some(GREY)
    );
    for id in [
        "step:data:styled_item#307",
        "step:data:presentation_style_by_context#326",
        "step:data:over_riding_styled_item#327",
    ] {
        assert!(!retains_record(ir, id), "should not retain {id}");
    }
}

#[test]
fn representation_context_override_gives_up_and_keeps_base_colour() {
    let source = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#32);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "repr red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);

    let body_id = ir.geometry.bodies[0].id.clone();
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    let base = &ir.model.appearance_bindings[0];
    assert_eq!(
        base.target,
        InstanceTarget::new(AppearanceTarget::Body(body_id.clone()))
    );
    assert_eq!(binding_rgb(ir, base), Some(GREY));
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("fallback colour resolves")
        ),
        Some(GREY)
    );

    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &["#326 in #32"]
    ));
    assert_retains(
        ir,
        &[
            "step:data:over_riding_styled_item#327",
            "step:data:presentation_style_by_context#326",
        ],
    );
    assert!(!retains_record(ir, "step:data:styled_item#307"));
}

#[test]
fn non_transferring_unscoped_override_keeps_base_colour() {
    let conflict = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
{}
#336=PRESENTATION_STYLE_ASSIGNMENT((#325,#335));
#337=OVER_RIDING_STYLED_ITEM('',(#336),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "red", RED),
        surface_style_chain(330, "blue", BLUE),
    ));

    let decoded = decode_source(conflict);
    let ir = decoded.ir();
    assert_valid(ir);
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        binding_rgb(ir, &ir.model.appearance_bindings[0]),
        Some(GREY)
    );
    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &["STYLED_ITEM #337", "equal-precedence"]
    ));
}

#[test]
fn nested_assembly_shuo_occurrence_colour_has_two_step_path() {
    let source = nested_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
#310=SPECIFIED_HIGHER_USAGE_OCCURRENCE('shuo-1','Sub1 Part1','',#102,#105,$,#221,#231);
#311=PRODUCT_DEFINITION_SHAPE('','',#310);
#312=(REPRESENTATION_RELATIONSHIP('','',#32,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#204) SHAPE_REPRESENTATION_RELATIONSHIP());
#313=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#312,#311);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#313);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "nested red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    let nested = ir
        .model
        .appearance_bindings
        .iter()
        .find(|binding| binding.target.path.is_some())
        .expect("nested occurrence binding");
    assert_eq!(nested.target.path, Some(occ_path(&[221, 231])));
    assert_eq!(nested.precedence, Some(AppearancePrecedence::Nearest));
    assert_eq!(binding_rgb(ir, nested), Some(RED));

    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[221, 231])),
                state: None,
            })
            .expect("nested target resolves")
        ),
        Some(RED)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[222, 231])),
                state: None,
            })
            .expect("sibling subassembly resolves")
        ),
        Some(GREY)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[221, 232])),
                state: None,
            })
            .expect("sibling part resolves")
        ),
        Some(GREY)
    );
    for id in [
        "step:data:specified_higher_usage_occurrence#310",
        "step:data:presentation_style_by_context#326",
        "step:data:over_riding_styled_item#327",
    ] {
        assert!(!retains_record(ir, id), "should not retain {id}");
    }
}

#[test]
fn nested_assembly_subassembly_cdsr_descends_to_two_step_paths() {
    let source = nested_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#225);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "subassembly red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    let placed_paths: Vec<&OccurrencePath> = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|binding| binding.target.path.as_ref())
        .collect();
    assert_eq!(
        placed_paths,
        vec![&occ_path(&[221, 231]), &occ_path(&[221, 232])]
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[221, 231])),
                state: None,
            })
            .expect("first child in first subassembly resolves")
        ),
        Some(RED)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[222, 231])),
                state: None,
            })
            .expect("first child in second subassembly resolves")
        ),
        Some(GREY)
    );
}

#[test]
fn nested_assembly_inner_occurrence_path_starts_at_holding_subassembly() {
    let source = nested_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#235);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "inner red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);

    let body_id = ir.geometry.bodies[0].id.clone();
    let placed = ir
        .model
        .appearance_bindings
        .iter()
        .find(|binding| binding.target.path.is_some())
        .expect("inner occurrence binding");
    assert_eq!(placed.target.path, Some(occ_path(&[231])));

    // Holds in every placement of the subassembly, and nowhere on sibling part-2.
    for sub in [221, 222] {
        assert_eq!(
            rgb_of(
                ir.effective_display_color(&InstanceTarget {
                    entity: AppearanceTarget::Body(body_id.clone()),
                    path: Some(occ_path(&[sub, 231])),
                    state: None,
                })
                .expect("part-1 resolves")
            ),
            Some(RED)
        );
        assert_eq!(
            rgb_of(
                ir.effective_display_color(&InstanceTarget {
                    entity: AppearanceTarget::Body(body_id.clone()),
                    path: Some(occ_path(&[sub, 232])),
                    state: None,
                })
                .expect("part-2 resolves")
            ),
            Some(GREY)
        );
    }
}

#[test]
fn face_colour_keeps_precedence_under_occurrence_body_colour() {
    let source = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#316=PRESENTATION_STYLE_ASSIGNMENT((#315));
#317=STYLED_ITEM('',(#316),#29);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#205);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(310, "face green", GREEN),
        surface_style_chain(320, "occ red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    let colored_face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "step:data:face#29")
        .expect("colored face")
        .id
        .clone();
    let plain_face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "step:data:face#38")
        .expect("plain face")
        .id
        .clone();

    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("occ1 body")
        ),
        Some(RED)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[202])),
                state: None,
            })
            .expect("occ2 body")
        ),
        Some(GREY)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Face(colored_face.clone()),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("occ1 colored face")
        ),
        Some(GREEN)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Face(plain_face.clone()),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("occ1 plain face")
        ),
        Some(RED)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Face(colored_face),
                path: Some(occ_path(&[202])),
                state: None,
            })
            .expect("occ2 colored face")
        ),
        Some(GREEN)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Face(plain_face),
                path: Some(occ_path(&[202])),
                state: None,
            })
            .expect("occ2 plain face")
        ),
        Some(GREY)
    );
}

#[test]
fn chained_occurrence_override_suppresses_matching_scope_only() {
    let source = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#205);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);
{}
#336=PRESENTATION_STYLE_BY_CONTEXT((#335),#205);
#337=OVER_RIDING_STYLED_ITEM('',(#336),#31,#327);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "first red", RED),
        surface_style_chain(330, "final blue", BLUE),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert_eq!(ir.model.appearance_bindings.len(), 2);

    let body_id = ir.geometry.bodies[0].id.clone();
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("occ1 resolves to final blue")
        ),
        Some(BLUE)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[202])),
                state: None,
            })
            .expect("occ2 stays base grey")
        ),
        Some(GREY)
    );
}

#[test]
fn multiple_occurrence_contexts_on_one_override_are_order_independent() {
    let first = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#205);
{}
#336=PRESENTATION_STYLE_BY_CONTEXT((#335),#210);
#337=OVER_RIDING_STYLED_ITEM('',(#326,#336),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "occ1 red", RED),
        surface_style_chain(330, "occ2 blue", BLUE),
    ));
    let swapped = first.replace("(#326,#336)", "(#336,#326)");

    let mut outputs = Vec::new();
    for source in [first, swapped] {
        let decoded = decode_source(source);
        let ir = decoded.ir();
        assert_valid(ir);
        assert!(decoded.report().losses.is_empty());
        assert_eq!(ir.model.appearance_bindings.len(), 3);
        let body_id = ir.geometry.bodies[0].id.clone();
        assert_eq!(
            rgb_of(
                ir.effective_display_color(&InstanceTarget {
                    entity: AppearanceTarget::Body(body_id.clone()),
                    path: Some(occ_path(&[201])),
                    state: None,
                })
                .expect("occ1")
            ),
            Some(RED)
        );
        assert_eq!(
            rgb_of(
                ir.effective_display_color(&InstanceTarget {
                    entity: AppearanceTarget::Body(body_id),
                    path: Some(occ_path(&[202])),
                    state: None,
                })
                .expect("occ2")
            ),
            Some(BLUE)
        );
        outputs.push(ir.model.appearance_bindings.clone());
    }
    assert_eq!(outputs[0], outputs[1]);
}

#[test]
fn mixed_occurrence_and_representation_contexts_transfer_occurrence_and_retain_representation() {
    let source = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#205);
{}
#336=PRESENTATION_STYLE_BY_CONTEXT((#335),#32);
#337=OVER_RIDING_STYLED_ITEM('',(#326,#336),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "occ1 red", RED),
        surface_style_chain(330, "repr blue", BLUE),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &["#336 in #32"]
    ));
    assert_retains(
        ir,
        &[
            "step:data:over_riding_styled_item#337",
            "step:data:presentation_style_by_context#336",
        ],
    );
    assert!(!retains_record(
        ir,
        "step:data:presentation_style_by_context#326"
    ));
    assert!(!retains_record(ir, "step:data:styled_item#307"));
}

#[test]
fn nested_assembly_mlrd_occurrence_colour_has_two_step_path() {
    let source = nested_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
#310=MULTI_LEVEL_REFERENCE_DESIGNATOR('mlrd-1','Sub1 Part2','',#102,#105,$,(#221,#232));
#311=PRODUCT_DEFINITION_SHAPE('','',#310);
#312=(REPRESENTATION_RELATIONSHIP('','',#32,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#204) SHAPE_REPRESENTATION_RELATIONSHIP());
#313=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#312,#311);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#313);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "mlrd blue", BLUE),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );

    let body_id = ir.geometry.bodies[0].id.clone();
    let placed = ir
        .model
        .appearance_bindings
        .iter()
        .find(|binding| binding.target.path.is_some())
        .expect("mlrd occurrence binding");
    assert_eq!(placed.target.path, Some(occ_path(&[221, 232])));
    assert_eq!(placed.precedence, Some(AppearancePrecedence::Nearest));
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[221, 232])),
                state: None,
            })
            .expect("mlrd target resolves")
        ),
        Some(BLUE)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[222, 232])),
                state: None,
            })
            .expect("sibling subassembly stays grey")
        ),
        Some(GREY)
    );
    assert!(!retains_record(
        ir,
        "step:data:multi_level_reference_designator#310"
    ));
}

#[test]
fn conflicting_same_occurrence_contexts_give_up_and_keep_base_colour() {
    let first = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#205);
{}
#336=PRESENTATION_STYLE_BY_CONTEXT((#335),#205);
#337=OVER_RIDING_STYLED_ITEM('',(#326,#336),#31,#307);",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "occ1 red", RED),
        surface_style_chain(330, "occ1 blue", BLUE),
    ));
    let swapped = first.replace("(#326,#336)", "(#336,#326)");

    for source in [first, swapped] {
        let decoded = decode_source(source);
        let ir = decoded.ir();
        assert_valid(ir);
        assert_eq!(ir.model.appearance_bindings.len(), 1);
        assert_eq!(
            binding_rgb(ir, &ir.model.appearance_bindings[0]),
            Some(GREY)
        );
        assert!(has_loss(
            &decoded.report().losses,
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
            &["STYLED_ITEM #337", "equal-precedence"]
        ));
    }
}

#[test]
fn complex_external_mapping_occurrence_override_decodes_cleanly() {
    let source = flat_assembly(&format!(
        "\
{}
#306=PRESENTATION_STYLE_ASSIGNMENT((#305));
#307=STYLED_ITEM('',(#306),#31);
{}
#326=(PRESENTATION_STYLE_ASSIGNMENT((#325)) PRESENTATION_STYLE_BY_CONTEXT(#205));
#327=(OVER_RIDING_STYLED_ITEM(#307) REPRESENTATION_ITEM('') STYLED_ITEM((#326),#31));",
        surface_style_chain(300, "part grey", GREY),
        surface_style_chain(320, "complex red", RED),
    ));

    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:#?}",
        decoded.report().losses
    );
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    let body_id = ir.geometry.bodies[0].id.clone();
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id.clone()),
                path: Some(occ_path(&[201])),
                state: None,
            })
            .expect("occ1 complex override")
        ),
        Some(RED)
    );
    assert_eq!(
        rgb_of(
            ir.effective_display_color(&InstanceTarget {
                entity: AppearanceTarget::Body(body_id),
                path: Some(occ_path(&[202])),
                state: None,
            })
            .expect("occ2 stays grey")
        ),
        Some(GREY)
    );
}

#[test]
fn enclosing_subassembly_override_suppresses_free_curve_shuo_base() {
    let source = nested_assembly(
        "\
#400=POLYLINE('free curve',(#10,#11));
#401=SHAPE_REPRESENTATION('free curve rep',(#400),#4);
#300=COLOUR_RGB('base grey',0.5,0.5,0.5);
#305=CURVE_STYLE('',#300,$,$);
#310=SPECIFIED_HIGHER_USAGE_OCCURRENCE('shuo-1','Sub1 Part1','',#102,#105,$,#221,#231);
#311=PRODUCT_DEFINITION_SHAPE('','',#310);
#312=(REPRESENTATION_RELATIONSHIP('','',#32,#106) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#204) SHAPE_REPRESENTATION_RELATIONSHIP());
#313=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#312,#311);
#316=PRESENTATION_STYLE_BY_CONTEXT((#305),#313);
#317=STYLED_ITEM('',(#316),#400);
#320=COLOUR_RGB('override red',1.,0.,0.);
#325=CURVE_STYLE('',#320,$,$);
#326=PRESENTATION_STYLE_BY_CONTEXT((#325),#225);
#327=OVER_RIDING_STYLED_ITEM('',(#326),#400,#317);",
    );
    let decoded = decode_source(source);
    let ir = decoded.ir();
    assert_valid(ir);
    assert_eq!(
        ir.model.appearance_bindings.len(),
        1,
        "enclosing subassembly override [221] must suppress base SHUO [221, 231]: {:#?}",
        ir.model.appearance_bindings
    );
    assert_eq!(binding_rgb(ir, &ir.model.appearance_bindings[0]), Some(RED));
}

#[test]
fn an_override_on_a_middle_subassembly_covers_the_paths_through_it() {
    let base = occ_path(&[1, 2, 3]);
    assert!(path_covers(Some(&occ_path(&[2])), Some(&base)));
    assert!(!path_covers(Some(&occ_path(&[1, 3])), Some(&base)));
}
