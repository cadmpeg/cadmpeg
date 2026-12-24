// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::report::loss::LossNote;

use super::{
    assoc_payload, dvo_payload, nm_payload, param_named, printed_neutral, run_cluster_project,
    NmOwner,
};
use crate::loss::SolidEdgeLossCode;

fn has_loss(losses: &[LossNote], code: SolidEdgeLossCode, needle: &str) -> bool {
    let expected = code.note("").code;
    losses
        .iter()
        .any(|loss| loss.code == expected && loss.message.contains(needle))
}

#[test]
fn duplicate_variable_names_charge_parameters_unread() {
    let classes = ["Name Manager object", "Double Value Object"];
    let nm = nm_payload(&[
        (20, "dup", NmOwner::None),
        (21, "dup", NmOwner::None),
        (22, "dup", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (1, 22, vec![0_u8; 4]),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    let unread_code = SolidEdgeLossCode::ParametersUnread.note("").code;
    let value_unread_code = SolidEdgeLossCode::ParameterValueUnread.note("").code;
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == unread_code && l.message.contains("duplicates an earlier"))
            .count(),
        2
    );
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == value_unread_code)
            .count(),
        1
    );
}

#[test]
fn unreadable_name_manager_targets_charge_parameters_unread() {
    let classes = ["Name Manager object", "Double Value Object", "CLSID_JMPart"];
    let nm = nm_payload(&[
        (20, "missing_obj", NmOwner::None),
        (21, "no_class", NmOwner::None),
        (22, "other_class", NmOwner::None),
        (23, "valid_var", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        // Form 9 has no entry in the type table.
        (9, 21, dvo_payload(0.01, 1, 0x000F)),
        (2, 22, vec![0_u8; 16]),
        (1, 23, dvo_payload(0.03, 1, 0x000F)),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    let unread_code = SolidEdgeLossCode::ParametersUnread.note("").code;
    assert_eq!(
        losses.iter().filter(|l| l.code == unread_code).count(),
        3,
        "{losses:?}"
    );
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParametersUnread,
        "missing from cluster 0"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParametersUnread,
        "no class"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParametersUnread,
        "unsupported class CLSID_JMPart"
    ));
}

#[test]
fn duplicate_formula_output_charges_expression_unread() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[(20, "a", NmOwner::None), (21, "b", NmOwner::None)]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (
            2,
            40,
            assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0E$1*2"),
        ),
        (
            2,
            41,
            assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0E$1*3"),
        ),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "duplicates an earlier"
    ));
    let b = param_named(&ir, "b");
    let (text, _) = printed_neutral(b);
    assert_eq!(text, "$0 * 2");
}

#[test]
fn zero_m_relation_on_named_variable_keeps_literal_and_charges_loss() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JMembassy",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[(20, "linked", NmOwner::None)]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.04, 1, 0x000F)),
        // Unnamed value object driven by 0M emits no loss.
        (1, 21, dvo_payload(0.05, 1, 0x000F)),
        (2, 30, vec![0_u8; 16]),
        (3, 40, assoc_payload(&[(0x4000, 20), (0x8000, 30)], "0M$1")),
        (3, 41, assoc_payload(&[(0x4000, 20), (0x8000, 30)], "0M$1")),
        (3, 42, assoc_payload(&[(0x4000, 21), (0x8000, 30)], "0M$1")),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    let linked = param_named(&ir, "linked");
    let (text, refs) = printed_neutral(linked);
    assert_eq!(text, "0.04[m]");
    assert!(refs.is_empty());
    let expr_unread = SolidEdgeLossCode::ParameterExpressionUnread.note("").code;
    assert_eq!(
        losses.iter().filter(|l| l.code == expr_unread).count(),
        2,
        "{losses:?}"
    );
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "0M external link"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "duplicates an earlier 0M"
    ));
}

fn sketch_fixture() -> (
    cadmpeg_ir::document::CadIr,
    cadmpeg_ir::ids::ProductDefinitionId,
    u32,
    usize,
    cadmpeg_ir::design::ids::SketchEntityId,
    cadmpeg_ir::design::ids::SketchEntityId,
    cadmpeg_ir::design::ids::SketchEntityId,
) {
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::units::FinitePoint2;

    let frame_xy = crate::test_support::ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let doc = crate::test_support::extent_document_with_streams(
        "JMProtrusionFunction",
        &frame_xy,
        &crate::test_support::square(),
        crate::test_support::Slots {
            kind: crate::test_support::Slot::Double(13.0),
            side: crate::test_support::Slot::Double(3.0),
            third: crate::test_support::Slot::Double(0.020),
            angle: crate::test_support::Slot::Empty,
        },
        &[],
    );
    let result = crate::test_support::decode(doc);
    let mut ir = result.ir().clone();
    let sketch = ir.design.sketches[0].clone();
    let profile = crate::sketches::sketch_profile_id(&sketch.id).unwrap();
    let def = ir
        .design
        .scopes
        .iter()
        .find(|scope| {
            super::super::features_in_scope(&ir, &scope.definition).contains(&sketch.owner)
        })
        .unwrap()
        .definition
        .clone();
    let entity_ns = cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_entity");
    let p0 = SketchEntityId::compose(&entity_ns, cadmpeg_ir::identity_key!("fp0"));
    let p1 = SketchEntityId::compose(&entity_ns, cadmpeg_ir::identity_key!("fp1"));
    let c0 = SketchEntityId::compose(&entity_ns, cadmpeg_ir::identity_key!("fc0"));
    for (id, curve) in [
        (
            p0.clone(),
            PlanarCurve::Point(FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap()),
        ),
        (
            p1.clone(),
            PlanarCurve::Point(FinitePoint2::new(Point2 { u: 10.0, v: 0.0 }).unwrap()),
        ),
        (
            c0.clone(),
            PlanarCurve::Circle {
                center: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                radius: PositiveLength::new(5.0).unwrap(),
            },
        ),
    ] {
        ir.design.sketch_entities.push(SketchEntity {
            id,
            sketch: sketch.id.clone(),
            definition: EntityDefinition::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
    }
    let start_idx = ir.design.sketch_constraints.len();
    (ir, def, profile, start_idx, p0, p1, c0)
}

fn push_sketch_constraint(
    ir: &mut cadmpeg_ir::document::CadIr,
    profile: u32,
    member: u32,
    relation: cadmpeg_ir::design::ops::sketch::SketchRelation<
        cadmpeg_ir::design::ops::sketch::Planar,
    >,
) {
    use cadmpeg_ir::design::ops::sketch::SketchConstraint;
    use cadmpeg_ir::design::options::NativeOptions;

    let sketch_id = ir.design.sketches[0].id.clone();
    ir.design.sketch_constraints.push(SketchConstraint {
        id: crate::sketches::constraint_id(profile, member),
        sketch: sketch_id,
        relation,
        name: None,
        active: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: None,
    });
}

fn run_project_on_ir(
    classes: &[&str],
    objects: &[(u16, u32, Vec<u8>)],
    def: &cadmpeg_ir::ids::ProductDefinitionId,
    ir: &mut cadmpeg_ir::document::CadIr,
) -> Vec<LossNote> {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use crate::psm::{Cluster, SpaceMap, TypeTable};

    let (cluster_bytes, map_bytes, tt_bytes) = super::build_psm_streams(classes, objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let types = TypeTable::parse(&tt_bytes).unwrap();
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut losses = Vec::new();
    super::super::project(&ctx, &cluster, &types, def, ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();
    losses
}

#[test]
fn direct_zero_e_alias_on_unnamed_sketch_dim_binds_parameter_or_reports_mismatch() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, SketchRelation};
    use cadmpeg_ir::scalar::Length;

    let (mut ir, def, profile, start_idx, p0, p1, _c0) = sketch_fixture();
    for (member, mm) in [(310, 10.0), (311, 12.0), (312, 10.0)] {
        push_sketch_constraint(
            &mut ir,
            profile,
            member,
            SketchRelation::Distance {
                a: Operand::Entity(p0.clone()),
                b: Operand::Entity(p1.clone()),
                along: Some(DistanceAxis::Horizontal),
                doubled: None,
                value: Dimension::Literal(Length::new(mm).unwrap()),
            },
        );
    }

    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JDim",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (20, "side_len", NmOwner::None),
        (21, "unitless", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.010, 1, 0x000F)),
        (1, 21, dvo_payload(10.0, 58, 0x000F)),
        (2, 310, super::jdim_payload(1, 0.010, None, 52)),
        (2, 311, super::jdim_payload(1, 0.012, None, 52)),
        (2, 312, super::jdim_payload(1, 0.010, None, 52)),
        (
            3,
            40,
            assoc_payload(&[(0x4000, 310), (0x8000, 20)], "0E= $1"),
        ),
        (
            3,
            41,
            assoc_payload(&[(0x4000, 311), (0x8000, 20)], "0E=$1"),
        ),
        (
            3,
            42,
            assoc_payload(&[(0x4000, 312), (0x8000, 21)], "0E=$1"),
        ),
    ];
    let losses = run_project_on_ir(&classes, &objects, &def, &mut ir);
    let side_len = param_named(&ir, "side_len");
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx].relation,
        SketchRelation::Distance { value: Dimension::Parameter(id), .. } if id == &side_len.id
    ));
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx + 1].relation,
        SketchRelation::Distance { value: Dimension::Literal(len), .. } if (len.get() - 12.0).abs() < 1e-12
    ));
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx + 2].relation,
        SketchRelation::Distance { value: Dimension::Literal(len), .. } if (len.get() - 10.0).abs() < 1e-12
    ));
    let expr_unread = SolidEdgeLossCode::ParameterExpressionUnread.note("").code;
    let unread: Vec<_> = losses.iter().filter(|l| l.code == expr_unread).collect();
    assert_eq!(unread.len(), 1, "{losses:?}");
    assert!(
        unread[0]
            .message
            .contains("2 sketch dimension(s) carry a formula"),
        "{unread:?}"
    );
}

#[test]
fn unnamed_sketch_dim_formulas_and_zero_m_links_emit_grouped_losses() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, RadialMeasure, SketchRelation};
    use cadmpeg_ir::scalar::Length;

    let (mut ir, def, profile, start_idx, p0, p1, c0) = sketch_fixture();
    for member in [320, 321, 323, 324] {
        push_sketch_constraint(
            &mut ir,
            profile,
            member,
            SketchRelation::Distance {
                a: Operand::Entity(p0.clone()),
                b: Operand::Entity(p1.clone()),
                along: Some(DistanceAxis::Horizontal),
                doubled: None,
                value: Dimension::Literal(Length::new(15.0).unwrap()),
            },
        );
    }
    push_sketch_constraint(
        &mut ir,
        profile,
        322,
        SketchRelation::Radial {
            of: c0,
            measure: RadialMeasure::Diameter,
            value: Dimension::Literal(Length::new(10.0).unwrap()),
        },
    );

    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JDim",
        "CLSID_JMembassy",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (20, "base", NmOwner::Group(3, 0)),
        (21, "base_", NmOwner::None),
        (22, "kept_var", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(1.0, 58, 0x000F)),
        // Shadow copy (0x0100) omitted without loss.
        (1, 21, dvo_payload(1.0, 58, 0x010F)),
        (1, 22, dvo_payload(0.015, 1, 0x000F)),
        (2, 319, super::jdim_payload(1, 0.015, None, 52)),
        (2, 320, super::jdim_payload(1, 0.015, None, 52)),
        (2, 321, super::jdim_payload(1, 0.015, None, 52)),
        (2, 322, super::jdim_payload(4, 0.010, None, 52)),
        (2, 323, super::jdim_payload(1, 0.015, None, 52)),
        (2, 324, super::jdim_payload(1, 0.015, None, 52)),
        // Unemitted JDim (no sketch constraint) must not charge a loss.
        (2, 399, super::jdim_payload(1, 0.015, None, 52)),
        (3, 50, vec![0_u8; 16]),
        (4, 40, assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0E$1")),
        (
            4,
            41,
            assoc_payload(&[(0x4000, 320), (0x8000, 319)], "0E$1"),
        ),
        (
            4,
            42,
            assoc_payload(&[(0x4000, 321), (0x8000, 22)], "0E$1*1"),
        ),
        (4, 43, assoc_payload(&[(0x4000, 322)], "1E2x")),
        (4, 44, assoc_payload(&[(0x4000, 323), (0x8000, 50)], "0M$1")),
        (4, 45, assoc_payload(&[(0x4000, 324), (0x8000, 50)], "0M$1")),
        (4, 46, assoc_payload(&[(0x4000, 399), (0x8000, 22)], "0E$1")),
    ];
    let losses = run_project_on_ir(&classes, &objects, &def, &mut ir);
    for offset in 0..5 {
        assert!(matches!(
            &ir.design.sketch_constraints[start_idx + offset].relation,
            SketchRelation::Distance {
                value: Dimension::Literal(_),
                ..
            } | SketchRelation::Radial {
                value: Dimension::Literal(_),
                ..
            }
        ));
    }
    let expr_unread = SolidEdgeLossCode::ParameterExpressionUnread.note("").code;
    let unread: Vec<_> = losses.iter().filter(|l| l.code == expr_unread).collect();
    assert_eq!(unread.len(), 2, "{losses:?}");
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "3 sketch dimension(s) carry a formula"
    ));
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "2 sketch dimension(s) carry a 0M external link"
    ));
}

#[test]
fn empty_kept_name_manager_still_reports_emitted_sketch_dim_formula() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, SketchRelation};
    use cadmpeg_ir::scalar::Length;

    let (mut ir, def, profile, _start_idx, p0, p1, _c0) = sketch_fixture();
    push_sketch_constraint(
        &mut ir,
        profile,
        330,
        SketchRelation::Distance {
            a: Operand::Entity(p0),
            b: Operand::Entity(p1),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Literal(Length::new(10.0).unwrap()),
        },
    );

    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JDim",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[(21, "shadow_", NmOwner::None)]);
    let objects = vec![
        (0, 1, nm),
        (1, 21, dvo_payload(1.0, 58, 0x010F)),
        (2, 330, super::jdim_payload(1, 0.010, None, 52)),
        (3, 40, assoc_payload(&[(0x4000, 330)], "1E2x")),
    ];
    let losses = run_project_on_ir(&classes, &objects, &def, &mut ir);
    assert!(ir.design.parameters.is_empty());
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "1 sketch dimension(s) carry a formula"
    ));
}

#[test]
fn kept_formula_with_unkept_input_charges_expression_unread() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (20, "sys_val", NmOwner::Group(3, 0)),
        (21, "driven", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (
            2,
            40,
            assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0E$1*2"),
        ),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 1);
    assert!(has_loss(
        &losses,
        SolidEdgeLossCode::ParameterExpressionUnread,
        "native source expression"
    ));
}
