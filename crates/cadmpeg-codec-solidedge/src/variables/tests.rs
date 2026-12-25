// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::{Dimension, RefTarget};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, ExpressionToken, Node, UnaryOp};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformBodies, TransformStep, Transformation};
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Cone, Fillet, FilletSection, FilletSet,
    FilletSize, Hole, HoleHead, HolePositions, HoleShape, ShellFeature, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{SolidOutput, Thickness};
use cadmpeg_ir::design::parameter::{ParameterDefinition, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, UnitSystem, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::scalar::{
    Angle, InteriorAngle, Length, NonNegativeLength, NonZeroReal, PositiveLength,
};
use cadmpeg_ir::topology::Unstated;

use super::project;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{decode, profile_run_document, square, ProfileFrame, Slot};

mod loss_reporting;

const EPS_VAL: f64 = 1e-9;

fn push_utf16(out: &mut Vec<u8>, text: &str) {
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn push_counted_utf16(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(
        &u32::try_from(text.encode_utf16().count())
            .unwrap()
            .to_le_bytes(),
    );
    push_utf16(out, text);
}

fn frame(form: u16, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&0x5151_u16.to_le_bytes());
    out.extend_from_slice(&form.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn dvo_payload(value: f64, unit: u16, flags: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&unit.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out
}

fn jdim_payload(kind: u8, value: f64, comment: Option<&str>, zero_tail_len: usize) -> Vec<u8> {
    let mut out = vec![0_u8; 40];
    out[0] = kind;
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&[
        0x01,
        0x00,
        0x01,
        if comment.is_some() { 0x10 } else { 0x00 },
    ]);
    if let Some(text) = comment {
        push_counted_utf16(&mut out, text);
    }
    if zero_tail_len > 0 {
        out.extend_from_slice(&2_u32.to_le_bytes());
        out.resize(out.len() + zero_tail_len - 4, 0);
    }
    out
}

fn assoc_payload(ports: &[(u16, u32)], formula: &str) -> Vec<u8> {
    // 8-byte object frame + 62 header bytes place sig_len at object offset 70.
    let mut out = vec![0_u8; 62];
    let mut sig = String::new();
    for (idx, _) in ports.iter().enumerate() {
        sig.push_str(if idx == 0 { "%>i" } else { "%<i" });
    }
    sig.push('\0');
    out.extend_from_slice(&u32::try_from(sig.len()).unwrap().to_le_bytes());
    out.extend_from_slice(sig.as_bytes());
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&0x20_u16.to_le_bytes());
    out.extend_from_slice(&u32::try_from(ports.len()).unwrap().to_le_bytes());
    for &(flag, oid) in ports {
        out.extend_from_slice(&0x20_u16.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&flag.to_le_bytes());
        out.extend_from_slice(&oid.to_le_bytes());
        out.extend_from_slice(&[0_u8; 16]);
    }
    let units = formula.encode_utf16().count() + 1;
    out.extend_from_slice(&u32::try_from(units).unwrap().to_le_bytes());
    push_utf16(&mut out, formula);
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

enum NmOwner {
    None,
    Group(u32, u32),
    Feature(u32, u32, u32),
    FeatureSub(u32, u32, u32, u32),
}

fn nm_payload(entries: &[(u32, &str, NmOwner)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for (oid, name, owner) in entries {
        out.extend_from_slice(&oid.to_le_bytes());
        push_counted_utf16(&mut out, name);
        match *owner {
            NmOwner::None => {
                out.extend_from_slice(&0_u32.to_le_bytes());
                out.push(0);
            }
            NmOwner::Group(group, slot) => {
                out.extend_from_slice(&1_u32.to_le_bytes());
                out.extend_from_slice(&group.to_le_bytes());
                out.extend_from_slice(&slot.to_le_bytes());
                out.push(1);
            }
            NmOwner::Feature(feat, x, y) => {
                out.extend_from_slice(&2_u32.to_le_bytes());
                out.extend_from_slice(&1_u32.to_le_bytes());
                out.extend_from_slice(&feat.to_le_bytes());
                out.extend_from_slice(&x.to_le_bytes());
                out.extend_from_slice(&y.to_le_bytes());
                out.push(1);
            }
            NmOwner::FeatureSub(feat, a, b, z) => {
                out.extend_from_slice(&3_u32.to_le_bytes());
                out.extend_from_slice(&1_u32.to_le_bytes());
                out.extend_from_slice(&feat.to_le_bytes());
                out.extend_from_slice(&2_u32.to_le_bytes());
                out.extend_from_slice(&a.to_le_bytes());
                out.extend_from_slice(&b.to_le_bytes());
                out.extend_from_slice(&z.to_le_bytes());
                out.push(1);
            }
        }
    }
    out
}

fn build_psm_streams(
    classes: &[&str],
    objects: &[(u16, u32, Vec<u8>)],
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut cluster = Vec::new();
    cluster.extend_from_slice(&0x6C90_F544_u32.to_le_bytes());
    cluster.extend_from_slice(&u32::try_from(objects.len()).unwrap().to_le_bytes());

    let mut map = Vec::new();
    map.extend_from_slice(b"sseg");
    map.extend_from_slice(&u16::try_from(objects.len()).unwrap().to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());
    map.extend_from_slice(&1_u16.to_le_bytes());
    map.extend_from_slice(&0_u16.to_le_bytes());

    for (form, id, payload) in objects {
        let off = u32::try_from(cluster.len()).unwrap();
        cluster.extend_from_slice(&frame(*form, *id, payload));
        map.extend_from_slice(&16_u16.to_le_bytes());
        map.extend_from_slice(&off.to_le_bytes());
        map.extend_from_slice(&id.to_le_bytes());
        map.extend_from_slice(&(form << 6).to_le_bytes());
        map.extend_from_slice(&0_u16.to_le_bytes());
        map.extend_from_slice(&0_u16.to_le_bytes());
        map.extend_from_slice(&0_u16.to_le_bytes());
    }

    let mut tt = Vec::new();
    tt.extend_from_slice(b"ePyT");
    tt.extend_from_slice(&[0_u8; 6]);
    tt.extend_from_slice(&u16::try_from(classes.len()).unwrap().to_le_bytes());
    tt.extend_from_slice(&0_u16.to_le_bytes());
    tt.extend_from_slice(&u16::try_from(classes.len()).unwrap().to_le_bytes());
    tt.extend_from_slice(&0_u32.to_le_bytes());
    for (idx, name) in classes.iter().enumerate() {
        tt.extend_from_slice(&[0_u8; 16]);
        tt.extend_from_slice(&u32::try_from(idx).unwrap().to_le_bytes());
        tt.extend_from_slice(&1_u16.to_le_bytes());
        tt.extend_from_slice(&0xFFFF_u16.to_le_bytes());
        tt.extend_from_slice(&0_u32.to_le_bytes());
        let name_len = name.len() + 1;
        tt.extend_from_slice(&u16::try_from(name_len).unwrap().to_le_bytes());
        tt.extend_from_slice(name.as_bytes());
        tt.push(0);
        tt.extend_from_slice(&0_u16.to_le_bytes());
    }
    tt.extend_from_slice(b"ePyT");
    tt.extend_from_slice(&[0_u8; 6]);
    tt.extend_from_slice(&0_u16.to_le_bytes());
    tt.extend_from_slice(&0_u16.to_le_bytes());
    tt.extend_from_slice(&0_u16.to_le_bytes());
    tt.extend_from_slice(&0_u32.to_le_bytes());

    (cluster, map, tt)
}

fn run_cluster_project(
    classes: &[&str],
    objects: &[(u16, u32, Vec<u8>)],
) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let (cluster_bytes, map_bytes, tt_bytes) = build_psm_streams(classes, objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).expect("valid map"))];
    let types = TypeTable::parse(&tt_bytes).expect("valid type table");
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).expect("valid cluster");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let def = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            def.clone(),
            cadmpeg_ir::products::ExternalDocument::default(),
        ));
    let mut losses = Vec::new();
    project(&ctx, &cluster, &types, &def, &mut ir, &mut losses).unwrap();
    crate::decode::complete_scopes(&mut ir);
    ctx.finish_session().unwrap();
    (ir, losses)
}

fn param_named<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::parameter::DesignParameter {
    ir.design
        .parameters
        .iter()
        .find(|p| {
            p.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some(name)
        })
        .unwrap_or_else(|| panic!("missing parameter {name}"))
}

fn neutral_errors(ir: &cadmpeg_ir::CadIr) -> Vec<String> {
    cadmpeg_ir::validate::validate_neutral(ir)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|f| f.message)
        .collect()
}

#[test]
fn filters_system_groups_shadows_and_enums_and_emits_neutral_formulas() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JDim",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (10, "SysDensity", NmOwner::Group(3, 0)),
        (11, "SysDensity_", NmOwner::None),
        (12, "SysMass", NmOwner::Group(7, 0)),
        (13, "SysElastic", NmOwner::Group(8, 3)),
        (14, "SysWeld", NmOwner::Group(5, 0)),
        (15, "SmOptionEnum", NmOwner::Group(4, 6)),
        (16, "SmThickness", NmOwner::Group(4, 0)),
        (20, "alpha", NmOwner::None),
        (21, "width", NmOwner::None),
        (22, "length", NmOwner::None),
        (23, "height", NmOwner::Feature(999, 2, 3)),
        (24, "half_len", NmOwner::FeatureSub(999, 34, 6, 1)),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 10, dvo_payload(7800.0, 16, 0x0F9D)),
        (1, 11, dvo_payload(7800.0, 16, 0x0111)),
        (1, 12, dvo_payload(1.5, 3, 0x0185)),
        (1, 13, dvo_payload(2.0e11, 27, 0x0185)),
        (1, 14, dvo_payload(0.0, 16, 0x0F9D)),
        (1, 15, dvo_payload(57.0, 58, 0x0181)),
        (1, 16, dvo_payload(0.002, 1, 0x079D)),
        (1, 20, dvo_payload(0.5, 2, 0x000F)),
        (1, 21, dvo_payload(0.05, 1, 0x000F)),
        (2, 22, jdim_payload(1, 0.08, Some("note"), 52)),
        (2, 23, jdim_payload(1, 0.13, None, 52)),
        (2, 24, jdim_payload(1, 0.04, None, 52)),
        // Unnamed internal constant that must not be emitted.
        (1, 30, dvo_payload(13.0, 58, 0x0001)),
        // Formulas: 0E$1+$2, 0E$1/2, and an ignored 0M link.
        (
            3,
            40,
            assoc_payload(&[(0x4000, 23), (0x8000, 21), (0x8000, 22)], "0E$1+$2"),
        ),
        (
            3,
            41,
            assoc_payload(&[(0x4000, 24), (0x8000, 22)], "0E=$1/2"),
        ),
        (3, 42, assoc_payload(&[(0x4000, 21), (0x8000, 20)], "0M$1")),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == SolidEdgeLossCode::ParameterExpressionUnread.note("").code)
            .count(),
        1,
        "unexpected losses: {losses:?}"
    );
    assert_eq!(ir.design.parameters.len(), 6);
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());

    let width_param = param_named(&ir, "width");
    let (width_text, width_refs) = printed_neutral(width_param);
    assert_eq!(width_text, "0.05[m]");
    assert!(width_refs.is_empty());

    let sm = param_named(&ir, "SmThickness");
    assert_eq!(sm.kind, Some(ValueKind::Quantity(Quantity::LENGTH)));
    assert_eq!(
        sm.value,
        Some(ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap()
        ))
    );

    let alpha = param_named(&ir, "alpha");
    assert_eq!(alpha.kind, Some(ValueKind::Quantity(Quantity::ANGLE)));
    assert_eq!(alpha.unit, None);
    let (alpha_text, alpha_refs) = printed_neutral(alpha);
    assert_eq!(alpha_text, "0.5[rad]");
    assert!(alpha_refs.is_empty());

    let len = param_named(&ir, "length");
    assert_eq!(len.comment.as_deref(), Some("note"));
    assert!(
        (match len.value {
            Some(ParameterValue::Number(v)) => v.get(),
            _ => panic!(),
        } - 80.0)
            .abs()
            <= EPS_VAL
    );

    let height = param_named(&ir, "height");
    let width = param_named(&ir, "width");
    let length = param_named(&ir, "length");
    assert_eq!(height.native_ref, None);
    let (height_text, height_refs) = printed_neutral(height);
    assert_eq!(height_text, "$0 + $1");
    assert_eq!(height_refs, vec![width.id.clone(), length.id.clone()]);

    let half = param_named(&ir, "half_len");
    let (half_text, half_refs) = printed_neutral(half);
    assert_eq!(half_text, "$0 / 2");
    assert_eq!(half_refs, vec![length.id.clone()]);
}

fn printed_neutral(
    param: &cadmpeg_ir::design::parameter::DesignParameter,
) -> (String, Vec<cadmpeg_ir::design::ids::ParameterId>) {
    let ParameterDefinition::Expression(Expression::Neutral(neutral)) = &param.definition else {
        panic!("expected neutral expression on {:?}", param.name);
    };
    let wire = cadmpeg_ir::design::expr::print(&neutral.0).unwrap();
    let refs = wire
        .refs
        .into_iter()
        .map(|r| match r.target {
            RefTarget::Parameter(id) => id,
            other @ RefTarget::External { .. } => panic!("unexpected ref target: {other:?}"),
        })
        .collect();
    (wire.text, refs)
}

#[test]
fn non_neutral_formula_stays_source_and_charges_loss() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[(20, "base", NmOwner::None), (21, "derived", NmOwner::None)]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (2, 40, assoc_payload(&[(0x4000, 21), (0x8000, 20)], "1E2x")),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    assert!(losses
        .iter()
        .any(|l| l.code == SolidEdgeLossCode::ParameterExpressionUnread.note("").code));
    let derived = param_named(&ir, "derived");
    assert!(matches!(
        &derived.definition,
        ParameterDefinition::Expression(Expression::Source {
            dialect: ExpressionDialect::Native(name),
            tokens,
            unplaced,
        }) if name.as_str() == "solidedge"
            && unplaced.is_empty()
            && tokens.iter().any(|t| matches!(t, ExpressionToken::Text(_)))
    ));
}

#[test]
fn invalid_name_manager_charges_parameters_unread() {
    let classes = ["Name Manager object"];
    let mut bad = nm_payload(&[(20, "x", NmOwner::None)]);
    // Replace owner tag 0 with unsupported tag 9.
    let len = bad.len();
    bad[len - 5..len - 1].copy_from_slice(&9_u32.to_le_bytes());
    let (ir, losses) = run_cluster_project(&classes, &[(0, 1, bad)]);
    assert!(ir.design.parameters.is_empty());
    assert!(losses
        .iter()
        .any(|l| l.code == SolidEdgeLossCode::ParametersUnread.note("").code));
}

#[test]
fn unreadable_variable_objects_charge_value_unread() {
    let classes = ["Name Manager object", "Double Value Object", "CLSID_JDim"];
    let nm = nm_payload(&[
        (20, "short_dvo", NmOwner::None),
        (21, "bad_dim", NmOwner::None),
    ]);
    let objects = vec![(0, 1, nm), (1, 20, vec![0_u8; 4]), (2, 21, vec![1_u8; 16])];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    assert_eq!(ir.design.parameters.len(), 2);
    assert_eq!(
        losses
            .iter()
            .filter(|l| l.code == SolidEdgeLossCode::ParameterValueUnread.note("").code)
            .count(),
        2
    );
}

#[test]
fn dimension_header_value_wins_over_zero_tail() {
    let classes = ["Name Manager object", "CLSID_JDim"];
    let nm = nm_payload(&[(20, "cut_x", NmOwner::Group(2, 607))]);
    let mut dim = vec![0_u8; 426];
    dim[0] = 1; // kind = linear (object offset 8)
                // `dimension_older_434` layout: p = 128 in full object (120 inside payload after 8-byte frame).
    dim[116..120].copy_from_slice(&1_u32.to_le_bytes());
    dim[120..124].copy_from_slice(&7_u32.to_le_bytes());
    dim[170..174].copy_from_slice(&7_u32.to_le_bytes());
    dim[174..182].copy_from_slice(&0.1016_f64.to_le_bytes());
    // Trailing zero tail with stale value 0.0.
    dim[382..386].copy_from_slice(&[0x01, 0x00, 0x01, 0x00]);
    let (ir, losses) = run_cluster_project(&classes, &[(0, 1, nm), (1, 20, dim)]);
    assert!(losses.is_empty());
    let cut_x = param_named(&ir, "cut_x");
    let Some(ParameterValue::Number(val)) = cut_x.value else {
        panic!("expected numeric value");
    };
    assert!((val.get() - 101.6).abs() <= EPS_VAL);
}

#[test]
fn full_decode_links_extrude_depth_to_owned_parameter() {
    let frame_xy = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let doc = profile_run_document(
        "JMProtrusionFunction",
        &[(frame_xy, square())],
        false,
        Slot::Empty,
        Slot::Double(0.015),
    );
    let result: DecodeResult = decode(doc);
    assert_eq!(neutral_errors(result.ir()), Vec::<String>::new());
    // Without a Name Manager object, no parameters are emitted.
    assert!(result.ir().design.parameters.is_empty());

    let classes = [
        "Name Manager object",
        "CLSID_JDim",
        "CLSID_JMPart",
        "CLSID_JProfile",
    ];
    let mut part = vec![0_u8; crate::layout::function_object::BLOCK_COUNT - 8];
    part.extend_from_slice(&0_u32.to_le_bytes()); // block length = 0
    let fn_name = b"JMProtrusionFunction\0";
    part.extend_from_slice(&u32::try_from(fn_name.len()).unwrap().to_le_bytes());
    part.extend_from_slice(fn_name);
    let end = part.len();
    part.resize(end + crate::layout::extent_slots::DEPTH + 4, 0);
    part[end + crate::sketches::PROFILE_AFTER_NAME..end + crate::sketches::PROFILE_AFTER_NAME + 4]
        .copy_from_slice(&20_u32.to_le_bytes());
    part[end + crate::layout::extent_slots::DEPTH..end + crate::layout::extent_slots::DEPTH + 4]
        .copy_from_slice(&30_u32.to_le_bytes());

    let nm = nm_payload(&[(30, "Extrude_1_FiniteDepth", NmOwner::Feature(10, 2, 3))]);
    let (cluster_bytes, map_bytes, tt_bytes) = build_psm_streams(
        &classes,
        &[
            (0, 1, nm),
            (1, 30, jdim_payload(1, 0.015, None, 52)),
            (2, 10, part),
            (3, 20, vec![0_u8; 8]),
        ],
    );
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let types = TypeTable::parse(&tt_bytes).unwrap();
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut ir = result.ir().clone();
    let extrude_pos = ir
        .design
        .features
        .iter()
        .position(|f| matches!(f.definition.operation, FeatureOperation::Extrude(_)))
        .expect("decoded extrude feature");
    let fid = crate::features::feature_id(10);
    assert_eq!(ir.design.features[extrude_pos].id, fid);
    let def = ir
        .design
        .scopes
        .iter()
        .find(|scope| super::features_in_scope(&ir, &scope.definition).contains(&fid))
        .expect("scope owning extrude")
        .definition
        .clone();
    let mut losses = Vec::new();
    project(&ctx, &cluster, &types, &def, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let param = param_named(&ir, "Extrude_1_FiniteDepth");
    assert_eq!(param.owner, Some(ParameterOwner::Feature(fid.clone())));
    let FeatureOperation::Extrude(ext) = &ir.design.features[extrude_pos].definition.operation
    else {
        panic!("expected extrude");
    };
    assert!(matches!(
        &ext.span,
        Some(Span::Between { end, .. })
            if matches!(**end, Limit::Amount(Dimension::Parameter(ref id)) if id == &param.id)
    ));
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
}

#[test]
fn negative_literal_and_dimension_mismatch_formula_stay_valid() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (20, "neg_len", NmOwner::None),
        (21, "ang", NmOwner::None),
        (22, "bad_sum", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(-0.005, 1, 0x000F)),
        (1, 21, dvo_payload(0.5, 2, 0x000F)),
        (1, 22, dvo_payload(0.01, 1, 0x000F)),
        // Length + angle is dimensionally inconsistent and must stay Source.
        (
            2,
            40,
            assoc_payload(&[(0x4000, 22), (0x8000, 20), (0x8000, 21)], "0E$1+$2"),
        ),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    let neg = param_named(&ir, "neg_len");
    assert!(matches!(
        &neg.definition,
        ParameterDefinition::Expression(Expression::Neutral(neutral))
            if matches!(&neutral.0, Node::Unary { op: UnaryOp::Negate, .. })
    ));
    let bad = param_named(&ir, "bad_sum");
    assert!(matches!(
        &bad.definition,
        ParameterDefinition::Expression(Expression::Source { .. })
    ));
    assert!(losses
        .iter()
        .any(|l| l.code == SolidEdgeLossCode::ParameterExpressionUnread.note("").code));
}

#[test]
fn arithmetic_parser_handles_precedence_and_parentheses() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (20, "a", NmOwner::None),
        (21, "b", NmOwner::None),
        (22, "c", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.01, 1, 0x000F)),
        (1, 21, dvo_payload(0.02, 1, 0x000F)),
        (1, 22, dvo_payload(0.027, 1, 0x000F)),
        (
            2,
            40,
            assoc_payload(
                &[(0x4000, 22), (0x8000, 20), (0x8000, 21)],
                "0E1.2*$1+($2/2)+0.5*$1",
            ),
        ),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    let c = param_named(&ir, "c");
    let a = param_named(&ir, "a");
    let b = param_named(&ir, "b");
    let (text, refs) = printed_neutral(c);
    assert_eq!(text, "1.2 * $0 + $1 / 2 + 0.5 * $0");
    assert_eq!(refs, vec![a.id.clone(), b.id.clone()]);
}

#[test]
fn symmetric_extrude_links_total_depth_and_ignores_stray_later_slot() {
    let frame_xy = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let doc = crate::test_support::extent_document_with_streams(
        "JMProtrusionFunction",
        &frame_xy,
        &square(),
        crate::test_support::Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(3.0),
            third: Slot::Double(0.020),
            angle: Slot::Empty,
        },
        &[],
    );
    let result: DecodeResult = decode(doc);
    let classes = [
        "Name Manager object",
        "CLSID_JDim",
        "CLSID_JMPart",
        "CLSID_JProfile",
    ];
    let mut part = vec![0_u8; crate::layout::function_object::BLOCK_COUNT - 8];
    part.extend_from_slice(&0_u32.to_le_bytes());
    let fn_name = b"JMProtrusionFunction\0";
    part.extend_from_slice(&u32::try_from(fn_name.len()).unwrap().to_le_bytes());
    part.extend_from_slice(fn_name);
    let end = part.len();
    part.resize(end + crate::layout::extent_slots::DEPTH + 24, 0);
    part[end + crate::sketches::PROFILE_AFTER_NAME..end + crate::sketches::PROFILE_AFTER_NAME + 4]
        .copy_from_slice(&20_u32.to_le_bytes());
    // Put a stray parameter id one stride past the sole profile's depth slot.
    let stray = end + crate::layout::extent_slots::DEPTH + crate::sketches::LOFT_SECTION_STRIDE;
    part[stray..stray + 4].copy_from_slice(&31_u32.to_le_bytes());
    part[end + crate::layout::extent_slots::DEPTH..end + crate::layout::extent_slots::DEPTH + 4]
        .copy_from_slice(&30_u32.to_le_bytes());

    let nm = nm_payload(&[
        (30, "SymDepth", NmOwner::Feature(10, 2, 3)),
        (31, "StrayDepth", NmOwner::Feature(10, 2, 3)),
    ]);
    let (cluster_bytes, map_bytes, tt_bytes) = build_psm_streams(
        &classes,
        &[
            (0, 1, nm),
            (1, 30, jdim_payload(1, 0.020, None, 52)),
            (1, 31, jdim_payload(1, 0.020, None, 52)),
            (2, 10, part),
            (3, 20, vec![0_u8; 8]),
        ],
    );
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let types = TypeTable::parse(&tt_bytes).unwrap();
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut ir = result.ir().clone();
    let extrude_pos = ir
        .design
        .features
        .iter()
        .position(|f| matches!(f.definition.operation, FeatureOperation::Extrude(_)))
        .unwrap();
    let fid = crate::features::feature_id(10);
    let def = ir
        .design
        .scopes
        .iter()
        .find(|scope| super::features_in_scope(&ir, &scope.definition).contains(&fid))
        .unwrap()
        .definition
        .clone();
    let mut losses = Vec::new();
    project(&ctx, &cluster, &types, &def, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let sym = param_named(&ir, "SymDepth");
    let FeatureOperation::Extrude(ext) = &ir.design.features[extrude_pos].definition.operation
    else {
        panic!("expected extrude");
    };
    assert!(matches!(
        &ext.span,
        Some(Span::Symmetric {
            amount: Some(Dimension::Parameter(id)),
            measure: Some(cadmpeg_ir::design::options::SymmetricMeasure::Total),
            limit: None,
        }) if id == &sym.id
    ));
}

#[test]
fn authoring_units_control_neutral_literals_while_unit_is_omitted() {
    let classes = ["Name Manager object", "Double Value Object", "CLSID_JDim"];
    let nm = nm_payload(&[
        (20, "inch_len", NmOwner::None),
        (21, "sheet_t", NmOwner::None),
        (22, "ang_deg", NmOwner::None),
        (23, "area_m2", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 20, dvo_payload(0.1016, 1, 0x000F)),
        (1, 21, dvo_payload(0.000_812_8, 1, 0x000F)),
        (
            2,
            22,
            jdim_payload(7, std::f64::consts::FRAC_PI_3, None, 52),
        ),
        (1, 23, dvo_payload(2.0, 13, 0x000F)),
    ];
    let (cluster_bytes, map_bytes, tt_bytes) = build_psm_streams(&classes, &objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let types = TypeTable::parse(&tt_bytes).unwrap();
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let def = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    let mut root = cadmpeg_ir::products::ProductDefinition::root(
        def.clone(),
        cadmpeg_ir::products::ExternalDocument::default(),
    );
    root.units = Some(UnitSystem {
        length: UnitSymbol::In,
        angle: Some(UnitSymbol::Deg),
        mass: None,
        time: None,
    });
    ir.model.product_definitions.push(root);
    let mut losses = Vec::new();
    project(&ctx, &cluster, &types, &def, &mut ir, &mut losses).unwrap();
    crate::decode::complete_scopes(&mut ir);
    ctx.finish_session().unwrap();

    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
    for (name, expected_text, expected_val) in [
        ("inch_len", "4[in]", 101.6),
        ("sheet_t", "0.032[in]", 0.8128),
        ("ang_deg", "60[deg]", std::f64::consts::FRAC_PI_3),
        ("area_m2", "2[m^2]", 2_000_000.0),
    ] {
        let param = param_named(&ir, name);
        assert_eq!(param.unit, None, "{name}");
        let (text, refs) = printed_neutral(param);
        assert_eq!(text, expected_text, "{name}");
        assert!(refs.is_empty(), "{name}");
        let Some(ParameterValue::Number(value)) = param.value else {
            panic!("expected numeric value on {name}");
        };
        assert!((value.get() - expected_val).abs() <= EPS_VAL, "{name}");
    }
}

fn part_payload(function: &str, size: usize, slots: &[(usize, u32)]) -> Vec<u8> {
    let mut out = vec![0_u8; crate::layout::function_object::BLOCK_COUNT - 8];
    out.extend_from_slice(&0_u32.to_le_bytes());
    let name = format!("{function}\0");
    out.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    let end = out.len();
    out.resize(end + size, 0);
    for &(after, value) in slots {
        out[end + after..end + after + 4].copy_from_slice(&value.to_le_bytes());
    }
    out
}

fn construction_payload(function: &str, size: usize, slots: &[(usize, u32)]) -> Vec<u8> {
    let mut out = vec![0_u8; 40];
    let name = format!("{function}\0");
    out.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    let end = out.len();
    out.resize(end + size, 0);
    for &(after, value) in slots {
        out[end + after..end + after + 4].copy_from_slice(&value.to_le_bytes());
    }
    out
}

fn unread_sel<O: cadmpeg_ir::design::selection::MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn feature_stub(oid: u32, operation: FeatureOperation) -> Feature {
    Feature {
        id: crate::features::feature_id(oid),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}

fn run_link_scenario(
    classes: &[&str],
    objects: &[(u16, u32, Vec<u8>)],
    features: Vec<Feature>,
) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let (cluster_bytes, map_bytes, tt_bytes) = build_psm_streams(classes, objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let types = TypeTable::parse(&tt_bytes).unwrap();
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let def = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            def.clone(),
            cadmpeg_ir::products::ExternalDocument::default(),
        ));
    let container_id =
        cadmpeg_ir::design::ids::ContainerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "container"),
            cadmpeg_ir::identity_key!("timeline"),
        ));
    let members = features
        .iter()
        .map(|f| Member::Feature(f.id.clone()))
        .collect();
    ir.design
        .containers
        .push(cadmpeg_ir::design::container::Container::Ordered {
            id: container_id.clone(),
            name: None,
            kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
            members,
            folders: Vec::new(),
            rollback: None,
            placement: None,
        });
    ir.design.scopes.push(DesignScope {
        roots: vec![container_id],
        unstated: Some(Unstated::Members),
        ..DesignScope::new(def.clone())
    });
    ir.design.features = features;
    let mut losses = Vec::new();
    project(&ctx, &cluster, &types, &def, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();
    (ir, losses)
}

#[test]
fn round_links_multiple_edge_sets_and_ignores_neighbouring_slot() {
    let classes = [
        "Name Manager object",
        "CLSID_JDim",
        "CLSID_JMPart",
        "CLSID_JMTopologyProxy",
    ];
    let nsets = 2;
    let r0_at = crate::layout::round_slots::RADIUS + 2 * nsets * crate::dressup::ROUND_STRIDE;
    let r1_at = r0_at + crate::dressup::ROUND_STRIDE;
    let round_multi = part_payload(
        "JMRoundFunction",
        r1_at + 4,
        &[
            (crate::layout::round_slots::PROXY, 50),
            (
                crate::layout::round_slots::PROXY + crate::dressup::ROUND_STRIDE,
                51,
            ),
            // Neighbouring slot holding a variable with the same value as set 0.
            (r0_at - 4, 32),
            (r0_at, 30),
            (r1_at, 31),
        ],
    );
    let r_plain_at = crate::layout::round_slots::RADIUS + 2 * crate::dressup::ROUND_STRIDE;
    let round_plain = part_payload(
        "JMRoundFunction",
        r_plain_at + 4,
        &[(crate::layout::round_slots::PROXY, 50), (r_plain_at, 99)],
    );
    let nm = nm_payload(&[
        (30, "r0", NmOwner::FeatureSub(10, 34, 6, 1)),
        (31, "r1", NmOwner::FeatureSub(10, 34, 6, 1)),
        (32, "stray", NmOwner::None),
    ]);
    let set = |radius: f64| FilletSet::Edges {
        edges: unread_sel(),
        section: FilletSection {
            size: Some(FilletSize::Radius(Dimension::Literal(
                PositiveLength::new(radius).unwrap(),
            ))),
            profile: None,
            weight: None,
        },
        spine: None,
        hold: [None, None],
    };
    let features = vec![
        feature_stub(
            10,
            FeatureOperation::Fillet(Box::new(Fillet {
                sets: vec![set(3.0), set(5.0)],
                controls: BlendControls::default(),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            11,
            FeatureOperation::Fillet(Box::new(Fillet {
                sets: vec![set(4.0)],
                controls: BlendControls::default(),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
    ];
    let objects = vec![
        (0, 1, nm),
        (1, 30, jdim_payload(2, 0.003, None, 52)),
        (1, 31, jdim_payload(2, 0.005, None, 52)),
        (1, 32, jdim_payload(2, 0.003, None, 52)),
        (1, 99, jdim_payload(2, 0.004, None, 52)), // unnamed: normal, no loss
        (2, 10, round_multi),
        (2, 11, round_plain),
        (3, 50, vec![0_u8; 8]),
        (3, 51, vec![0_u8; 8]),
    ];
    let (ir, losses) = run_link_scenario(&classes, &objects, features);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let r0 = param_named(&ir, "r0");
    let r1 = param_named(&ir, "r1");
    let FeatureOperation::Fillet(multi) = &ir.design.features[0].definition.operation else {
        panic!("expected fillet");
    };
    let FilletSet::Edges { section: s0, .. } = &multi.sets[0] else {
        panic!();
    };
    let FilletSet::Edges { section: s1, .. } = &multi.sets[1] else {
        panic!();
    };
    assert_eq!(
        s0.size,
        Some(FilletSize::Radius(Dimension::Parameter(r0.id.clone())))
    );
    assert_eq!(
        s1.size,
        Some(FilletSize::Radius(Dimension::Parameter(r1.id.clone())))
    );
    let FeatureOperation::Fillet(plain) = &ir.design.features[1].definition.operation else {
        panic!("expected fillet");
    };
    let FilletSet::Edges { section: sp, .. } = &plain.sets[0] else {
        panic!();
    };
    assert_eq!(
        sp.size,
        Some(FilletSize::Radius(Dimension::Literal(
            PositiveLength::new(4.0).unwrap()
        )))
    );
}

#[test]
fn hole_links_diameter_depth_head_and_thread_and_skips_absent_thread() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JDim",
        "CLSID_JMPart",
    ];
    let cbore = part_payload(
        "JMHoleFunction",
        524,
        &[
            (crate::layout::hole_slots::COUNTERBORE_DEPTH, 33),
            (crate::layout::hole_slots::DEPTH, 31),
            (crate::layout::hole_slots::DIAMETER, 30),
            (crate::layout::hole_slots::HEAD_DIAMETER, 32),
        ],
    );
    let csink = part_payload(
        "JMHoleFunction",
        524,
        &[
            (crate::layout::hole_slots::SINK_ANGLE, 36),
            (crate::layout::hole_slots::DIAMETER, 34),
            (crate::layout::hole_slots::HEAD_DIAMETER, 35),
        ],
    );
    let tapped = part_payload(
        "JMHoleFunction",
        524,
        &[
            (crate::layout::hole_slots::THREAD_DEPTH, 38),
            (crate::layout::hole_slots::DIAMETER, 37),
        ],
    );
    let simple = part_payload(
        "JMHoleFunction",
        524,
        &[
            (crate::layout::hole_slots::THREAD_DEPTH, 40),
            (crate::layout::hole_slots::DIAMETER, 39),
        ],
    );
    let nm = nm_payload(&[
        (30, "cb_d", NmOwner::Feature(10, 2, 246)),
        (31, "cb_z", NmOwner::Feature(10, 2, 3)),
        (32, "cb_hd", NmOwner::Feature(10, 2, 247)),
        (33, "cb_hz", NmOwner::Feature(10, 2, 14)),
        (34, "cs_d", NmOwner::Feature(11, 2, 246)),
        (35, "cs_hd", NmOwner::Feature(11, 2, 247)),
        (36, "cs_ang", NmOwner::Feature(11, 2, 15)),
        (37, "tap_d", NmOwner::Feature(12, 2, 246)),
        (38, "tap_td", NmOwner::Feature(12, 2, 245)),
        (39, "smp_d", NmOwner::Feature(13, 2, 246)),
        (40, "smp_stale_td", NmOwner::Feature(13, 2, 245)),
    ]);
    let hole_stub = |d: f64, head: HoleHead, extent: Limit<Length>, thread: Option<ThreadSpec>| {
        FeatureOperation::Hole(Box::new(Hole {
            positions: HolePositions::Points {
                points: unread_sel(),
                centers: None,
            },
            start: None,
            direction: None,
            shape: HoleShape::Bore(Bore {
                diameter: Some(Dimension::Literal(PositiveLength::new(d).unwrap())),
                head: Some(head),
                taper: None,
                bottom: None,
                near_chamfer: None,
                neck_chamfer: None,
                far_chamfer: None,
            }),
            extent: Some(extent),
            standard: None,
            thread,
            targets: None,
            series: Vec::new(),
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        }))
    };
    let features = vec![
        feature_stub(
            10,
            hole_stub(
                5.0,
                HoleHead::Counterbore {
                    diameter: Some(Dimension::Literal(PositiveLength::new(10.0).unwrap())),
                    depth: Some(Dimension::Literal(PositiveLength::new(3.0).unwrap())),
                },
                Limit::Amount(Dimension::Literal(Length::new(20.0).unwrap())),
                None,
            ),
        ),
        feature_stub(
            11,
            hole_stub(
                4.0,
                HoleHead::Countersink(Cone {
                    diameter: Some(Dimension::Literal(PositiveLength::new(8.0).unwrap())),
                    depth: None,
                    angle: Some(Dimension::Literal(
                        InteriorAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                    )),
                }),
                Limit::ThroughAll,
                None,
            ),
        ),
        feature_stub(
            12,
            hole_stub(
                6.0,
                HoleHead::Plain,
                Limit::ThroughAll,
                Some(ThreadSpec {
                    standard: None,
                    major_diameter: None,
                    minor_diameter: None,
                    pitch_diameter: None,
                    pitch: None,
                    hand: None,
                    length: Some(ThreadLength::Blind(Dimension::Literal(
                        PositiveLength::new(12.0).unwrap(),
                    ))),
                    modeled: None,
                }),
            ),
        ),
        feature_stub(13, hole_stub(6.0, HoleHead::Plain, Limit::ThroughAll, None)),
    ];
    let objects = vec![
        (0, 1, nm),
        (1, 30, dvo_payload(0.005, 1, 0x9d)),
        (2, 31, jdim_payload(1, 0.020, None, 52)),
        (1, 32, dvo_payload(0.010, 1, 0x9d)),
        (2, 33, jdim_payload(1, 0.003, None, 52)),
        (1, 34, dvo_payload(0.004, 1, 0x9d)),
        (1, 35, dvo_payload(0.008, 1, 0x9d)),
        (
            2,
            36,
            jdim_payload(7, std::f64::consts::FRAC_PI_2, None, 52),
        ),
        (1, 37, dvo_payload(0.006, 1, 0x9d)),
        (1, 38, dvo_payload(0.012, 1, 0x9d)),
        (1, 39, dvo_payload(0.006, 1, 0x9d)),
        (1, 40, dvo_payload(0.099, 1, 0x9d)),
        (3, 10, cbore),
        (3, 11, csink),
        (3, 12, tapped),
        (3, 13, simple),
    ];
    let (ir, losses) = run_link_scenario(&classes, &objects, features);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let FeatureOperation::Hole(h0) = &ir.design.features[0].definition.operation else {
        panic!();
    };
    let HoleShape::Bore(b0) = &h0.shape else {
        panic!()
    };
    assert_eq!(
        b0.diameter,
        Some(Dimension::Parameter(param_named(&ir, "cb_d").id.clone()))
    );
    assert_eq!(
        h0.extent,
        Some(Limit::Amount(Dimension::Parameter(
            param_named(&ir, "cb_z").id.clone()
        )))
    );
    assert_eq!(
        b0.head,
        Some(HoleHead::Counterbore {
            diameter: Some(Dimension::Parameter(param_named(&ir, "cb_hd").id.clone())),
            depth: Some(Dimension::Parameter(param_named(&ir, "cb_hz").id.clone())),
        })
    );
    let FeatureOperation::Hole(h1) = &ir.design.features[1].definition.operation else {
        panic!();
    };
    let HoleShape::Bore(b1) = &h1.shape else {
        panic!()
    };
    assert_eq!(
        b1.head,
        Some(HoleHead::Countersink(Cone {
            diameter: Some(Dimension::Parameter(param_named(&ir, "cs_hd").id.clone())),
            depth: None,
            angle: Some(Dimension::Parameter(param_named(&ir, "cs_ang").id.clone())),
        }))
    );
    let FeatureOperation::Hole(h2) = &ir.design.features[2].definition.operation else {
        panic!();
    };
    assert_eq!(
        h2.thread.as_ref().unwrap().length,
        Some(ThreadLength::Blind(Dimension::Parameter(
            param_named(&ir, "tap_td").id.clone()
        )))
    );
    let FeatureOperation::Hole(h3) = &ir.design.features[3].definition.operation else {
        panic!();
    };
    assert!(h3.thread.is_none());
}

#[test]
fn chamfer_shell_revolve_surface_contour_and_scale_link_via_table() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "CLSID_JDim",
        "CLSID_JMPart",
        "CLSID_JMConstruction",
    ];
    let nm = nm_payload(&[
        (30, "ch_d1", NmOwner::Feature(10, 2, 39)),
        (31, "ch_d2", NmOwner::Feature(10, 2, 40)),
        (32, "ca_d", NmOwner::Feature(11, 2, 39)),
        (33, "ca_a", NmOwner::Feature(11, 2, 40)),
        (34, "sh_t", NmOwner::Feature(12, 2, 6)),
        (35, "rev_pos", NmOwner::Feature(13, 2, 3)),
        (36, "rev_neg", NmOwner::Feature(14, 2, 3)),
        (37, "surf_d", NmOwner::Feature(15, 2, 3)),
        (38, "cf_t", NmOwner::Group(4, 0)),
        (39, "cf_ext", NmOwner::Feature(16, 2, 3)),
        (40, "cf_r", NmOwner::Feature(16, 2, 72)),
        (41, "sc_x", NmOwner::Feature(17, 2, 114)),
        (42, "sc_y", NmOwner::Feature(17, 2, 115)),
        (43, "sc_z", NmOwner::Feature(17, 2, 116)),
    ]);
    let features = vec![
        feature_stub(
            10,
            FeatureOperation::Chamfer(Box::new(Chamfer {
                sets: vec![ChamferSet {
                    edges: unread_sel(),
                    size: Some(ChamferSize::Distances {
                        first: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
                        second: Some(Dimension::Literal(PositiveLength::new(2.0).unwrap())),
                    }),
                    reference: None,
                    flip: None,
                    measure: None,
                }],
                controls: BlendControls::default(),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            11,
            FeatureOperation::Chamfer(Box::new(Chamfer {
                sets: vec![ChamferSet {
                    edges: unread_sel(),
                    size: Some(ChamferSize::DistanceAngle {
                        distance: Some(Dimension::Literal(PositiveLength::new(1.5).unwrap())),
                        angle: Some(Dimension::Literal(
                            InteriorAngle::new(std::f64::consts::FRAC_PI_3).unwrap(),
                        )),
                    }),
                    reference: None,
                    flip: None,
                    measure: None,
                }],
                controls: BlendControls::default(),
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            12,
            FeatureOperation::Shell(Box::new(ShellFeature {
                bodies: None,
                removed: unread_sel(),
                thickness: Some(Thickness::OneSide {
                    value: Some(Dimension::Literal(PositiveLength::new(4.0).unwrap())),
                    side: None,
                }),
                faces: Vec::new(),
                join: None,
                face_meeting: None,
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            13,
            FeatureOperation::Revolve(Box::new(Revolve {
                profile: unread_sel(),
                loops: None,
                axis: None,
                span: Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Literal(
                        Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
                    ))),
                }),
                fit: None,
                output: SolidOutput {
                    body: None,
                    boolean: None,
                },
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            14,
            FeatureOperation::Revolve(Box::new(Revolve {
                profile: unread_sel(),
                loops: None,
                axis: None,
                span: Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Literal(
                        Angle::new(-std::f64::consts::FRAC_PI_2).unwrap(),
                    ))),
                }),
                fit: None,
                output: SolidOutput {
                    body: None,
                    boolean: None,
                },
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            15,
            FeatureOperation::Extrude(Box::new(cadmpeg_ir::design::ops::swept::Extrude {
                profile: unread_sel(),
                loops: None,
                direction: None,
                origin: None,
                span: Some(Span::Between {
                    start: Box::new(Limit::AtOrigin),
                    end: Box::new(Limit::Amount(Dimension::Literal(
                        Length::new(12.0).unwrap(),
                    ))),
                }),
                draft: None,
                fit: None,
                outside: None,
                sheet_cut: None,
                output: SolidOutput {
                    body: None,
                    boolean: None,
                },
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            16,
            FeatureOperation::SheetMetal(Box::new(SheetMetal {
                kind: SheetMetalKind::ContourFlange {
                    profile: unread_sel(),
                    edges: None,
                    width: None,
                    extent: Some(Span::Between {
                        start: Box::new(Limit::Amount(Dimension::Literal(
                            Length::new(43.0).unwrap(),
                        ))),
                        end: Box::new(Limit::AtOrigin),
                    }),
                    thickness: Some(Thickness::OneSide {
                        value: Some(Dimension::Literal(PositiveLength::new(2.0).unwrap())),
                        side: None,
                    }),
                    bend: BendSpec {
                        radius: Some(Dimension::Literal(NonNegativeLength::new(1.0).unwrap())),
                        radius_side: None,
                        relief: None,
                    },
                    vertex_bends: Vec::new(),
                    rule: None,
                },
                allowance: None,
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
        feature_stub(
            17,
            FeatureOperation::TransformBodies(Box::new(TransformBodies {
                bodies: unread_sel(),
                transformation: Transformation {
                    steps: vec![TransformStep::Scale {
                        center: None,
                        factors: Some(ScaleFactors::PerAxis {
                            factors: [
                                Some(Dimension::Literal(NonZeroReal::new(1.5).unwrap())),
                                Some(Dimension::Literal(NonZeroReal::new(2.0).unwrap())),
                                Some(Dimension::Literal(NonZeroReal::new(-1.0).unwrap())),
                            ],
                            frame: None,
                        }),
                    }],
                    resolved: None,
                },
                mode: None,
                native_options: std::collections::BTreeMap::new(),
                source_settings: std::collections::BTreeMap::new(),
            })),
        ),
    ];
    let objects = vec![
        (0, 1, nm),
        (2, 30, jdim_payload(1, 0.001, None, 52)),
        (2, 31, jdim_payload(1, 0.002, None, 52)),
        (2, 32, jdim_payload(1, 0.0015, None, 52)),
        (
            2,
            33,
            jdim_payload(7, std::f64::consts::FRAC_PI_3, None, 52),
        ),
        (2, 34, jdim_payload(1, 0.004, None, 52)),
        (
            2,
            35,
            jdim_payload(7, std::f64::consts::FRAC_PI_2, None, 52),
        ),
        (
            2,
            36,
            jdim_payload(7, std::f64::consts::FRAC_PI_2, None, 52),
        ),
        (2, 37, jdim_payload(1, 0.012, None, 52)),
        (1, 38, dvo_payload(0.002, 1, 0x079D)),
        (2, 39, jdim_payload(1, 0.043, None, 52)),
        (1, 40, dvo_payload(0.001, 1, 0x95)),
        (1, 41, dvo_payload(1.5, 58, 0x9d)),
        (1, 42, dvo_payload(2.0, 58, 0x9d)),
        (1, 43, dvo_payload(-1.0, 58, 0x9d)),
        (
            3,
            10,
            part_payload(
                "JMChamferFunction",
                192,
                &[
                    (crate::layout::chamfer_slots::FIRST, 30),
                    (crate::layout::chamfer_slots::SECOND, 31),
                ],
            ),
        ),
        (
            3,
            11,
            part_payload(
                "JMChamferFunction",
                192,
                &[
                    (crate::layout::chamfer_slots::FIRST, 32),
                    (crate::layout::chamfer_slots::SECOND, 33),
                ],
            ),
        ),
        (
            3,
            12,
            part_payload(
                "JMThinwallAssocFunctionNew",
                104,
                &[(crate::layout::thin_wall_slots::THICKNESS, 34)],
            ),
        ),
        (
            3,
            13,
            part_payload(
                "JMRevolvedProtrusionFunction",
                220,
                &[(crate::layout::revolve_slots::ANGLE, 35)],
            ),
        ),
        (
            3,
            14,
            part_payload(
                "JMRevolvedProtrusionFunction",
                220,
                &[(crate::layout::revolve_slots::ANGLE, 36)],
            ),
        ),
        (
            4,
            15,
            construction_payload(
                "JMExtrudedSurfaceAssocFunc",
                164,
                &[(crate::layout::construction_extrude_slots::DEPTH, 37)],
            ),
        ),
        (
            3,
            16,
            part_payload(
                "JMBaseContourFlangeFunction",
                244,
                &[
                    (crate::layout::contour_slots::THICKNESS, 38),
                    (crate::layout::contour_slots::WIDTH, 39),
                    (crate::layout::contour_slots::RADIUS, 40),
                ],
            ),
        ),
        (
            3,
            17,
            part_payload(
                "JMScaleBodyFunction",
                208,
                &[
                    (crate::layout::scale_body::SX, 41),
                    (crate::layout::scale_body::SY, 42),
                    (crate::layout::scale_body::SZ, 43),
                ],
            ),
        ),
    ];
    let (ir, losses) = run_link_scenario(&classes, &objects, features);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let id = |n| param_named(&ir, n).id.clone();

    let FeatureOperation::Chamfer(c0) = &ir.design.features[0].definition.operation else {
        panic!()
    };
    assert_eq!(
        c0.sets[0].size,
        Some(ChamferSize::Distances {
            first: Some(Dimension::Parameter(id("ch_d1"))),
            second: Some(Dimension::Parameter(id("ch_d2"))),
        })
    );
    let FeatureOperation::Chamfer(c1) = &ir.design.features[1].definition.operation else {
        panic!()
    };
    assert_eq!(
        c1.sets[0].size,
        Some(ChamferSize::DistanceAngle {
            distance: Some(Dimension::Parameter(id("ca_d"))),
            angle: Some(Dimension::Parameter(id("ca_a"))),
        })
    );
    let FeatureOperation::Shell(sh) = &ir.design.features[2].definition.operation else {
        panic!()
    };
    assert_eq!(
        sh.thickness,
        Some(Thickness::OneSide {
            value: Some(Dimension::Parameter(id("sh_t"))),
            side: None,
        })
    );
    let FeatureOperation::Revolve(rp) = &ir.design.features[3].definition.operation else {
        panic!()
    };
    assert!(matches!(
        &rp.span,
        Some(Span::Between { end, .. })
            if matches!(**end, Limit::Amount(Dimension::Parameter(ref p)) if *p == id("rev_pos"))
    ));
    let FeatureOperation::Revolve(rn) = &ir.design.features[4].definition.operation else {
        panic!()
    };
    assert!(matches!(
        &rn.span,
        Some(Span::Between { end, .. })
            if matches!(**end, Limit::Amount(Dimension::Negated(ref p)) if *p == id("rev_neg"))
    ));
    let FeatureOperation::Extrude(ex) = &ir.design.features[5].definition.operation else {
        panic!()
    };
    assert!(matches!(
        &ex.span,
        Some(Span::Between { end, .. })
            if matches!(**end, Limit::Amount(Dimension::Parameter(ref p)) if *p == id("surf_d"))
    ));
    let FeatureOperation::SheetMetal(sm) = &ir.design.features[6].definition.operation else {
        panic!()
    };
    let SheetMetalKind::ContourFlange {
        extent,
        thickness,
        bend,
        ..
    } = &sm.kind
    else {
        panic!()
    };
    assert!(matches!(
        extent,
        Some(Span::Between { start, end })
            if matches!(**start, Limit::Amount(Dimension::Parameter(ref p)) if *p == id("cf_ext"))
                && matches!(**end, Limit::AtOrigin)
    ));
    assert_eq!(
        *thickness,
        Some(Thickness::OneSide {
            value: Some(Dimension::Parameter(id("cf_t"))),
            side: None,
        })
    );
    assert_eq!(bend.radius, Some(Dimension::Parameter(id("cf_r"))));
    let FeatureOperation::TransformBodies(tr) = &ir.design.features[7].definition.operation else {
        panic!()
    };
    let TransformStep::Scale {
        factors: Some(ScaleFactors::PerAxis { factors, .. }),
        ..
    } = &tr.transformation.steps[0]
    else {
        panic!()
    };
    assert_eq!(
        *factors,
        [
            Some(Dimension::Parameter(id("sc_x"))),
            Some(Dimension::Parameter(id("sc_y"))),
            Some(Dimension::Parameter(id("sc_z"))),
        ]
    );
}

#[test]
fn mismatched_slot_value_quantity_or_domain_keeps_literal_and_charges_loss() {
    let classes = [
        "Name Manager object",
        "CLSID_JDim",
        "CLSID_JMPart",
        "CLSID_JMTopologyProxy",
    ];
    let r_at = crate::layout::round_slots::RADIUS + 2 * crate::dressup::ROUND_STRIDE;
    let round = |param_oid: u32| {
        part_payload(
            "JMRoundFunction",
            r_at + 4,
            &[(crate::layout::round_slots::PROXY, 50), (r_at, param_oid)],
        )
    };
    let nm = nm_payload(&[
        (30, "diff_val", NmOwner::FeatureSub(10, 34, 6, 1)),
        (31, "wrong_qty", NmOwner::FeatureSub(11, 34, 6, 1)),
        (32, "zero_val", NmOwner::FeatureSub(12, 34, 6, 1)),
    ]);
    let fillet = |radius: f64| {
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: unread_sel(),
                section: FilletSection {
                    size: Some(FilletSize::Radius(Dimension::Literal(
                        PositiveLength::new(radius).unwrap(),
                    ))),
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls: BlendControls::default(),
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        }))
    };
    let features = vec![
        feature_stub(10, fillet(3.0)),
        feature_stub(11, fillet(3.0)),
        feature_stub(12, fillet(1e-10)),
    ];
    let objects = vec![
        (0, 1, nm),
        (1, 30, jdim_payload(2, 0.005, None, 52)),
        (1, 31, jdim_payload(7, 0.003, None, 52)),
        (1, 32, jdim_payload(2, 0.0, None, 52)),
        (2, 10, round(30)),
        (2, 11, round(31)),
        (2, 12, round(32)),
        (3, 50, vec![0_u8; 8]),
    ];
    let (ir, losses) = run_link_scenario(&classes, &objects, features);
    let code = SolidEdgeLossCode::ParameterLinkMismatch.note("").code;
    let mismatches: Vec<_> = losses.iter().filter(|l| l.code == code).collect();
    assert_eq!(mismatches.len(), 3, "unexpected losses: {losses:?}");
    assert!(mismatches
        .iter()
        .all(|l| l.message.contains("JMRoundFunction")));
    for (idx, expected) in [(0, 3.0), (1, 3.0), (2, 1e-10)] {
        let FeatureOperation::Fillet(f) = &ir.design.features[idx].definition.operation else {
            panic!();
        };
        let FilletSet::Edges { section, .. } = &f.sets[0] else {
            panic!();
        };
        assert_eq!(
            section.size,
            Some(FilletSize::Radius(Dimension::Literal(
                PositiveLength::new(expected).unwrap()
            )))
        );
    }
}

#[test]
fn relation_with_shifted_header_and_trimmed_duplicate_short_dvo() {
    let classes = [
        "Name Manager object",
        "Double Value Object",
        "Assoc subsystem Standard Relation implementation",
    ];
    let nm = nm_payload(&[
        (20, " x ", NmOwner::None),
        (21, "x", NmOwner::None),
        (22, "y", NmOwner::None),
    ]);
    // Signature shifted away from object offset 74 must not match.
    let mut shifted_assoc = vec![0_u8; 40];
    shifted_assoc.extend_from_slice(&assoc_payload(&[(0x4000, 22), (0x8000, 21)], "0E$1"));
    let objects = vec![
        (0, 1, nm),
        (1, 20, vec![0_u8; 4]),
        (1, 21, dvo_payload(0.01, 1, 0x000F)),
        (1, 22, dvo_payload(0.01, 1, 0x000F)),
        (2, 40, shifted_assoc),
    ];
    let (ir, losses) = run_cluster_project(&classes, &objects);
    assert_eq!(ir.design.parameters.len(), 2);
    assert!(losses
        .iter()
        .any(|l| l.code == SolidEdgeLossCode::ParameterExpressionUnread.note("").code));
    assert!(losses
        .iter()
        .any(|l| l.code == SolidEdgeLossCode::ParameterValueUnread.note("").code));
}

#[test]
fn named_sketch_dimensions_link_to_parameters_and_diameter_prefers_tail() {
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::design::ops::sketch::{
        DistanceAxis, EntityDefinition, Operand, PlanarCurve, RadialMeasure, SketchConstraint,
        SketchEntity, SketchRelation,
    };
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Length, PositiveLength};
    use cadmpeg_ir::units::FinitePoint2;

    let frame_xy = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let doc = crate::test_support::extent_document_with_streams(
        "JMProtrusionFunction",
        &frame_xy,
        &square(),
        crate::test_support::Slots {
            kind: Slot::Double(13.0),
            side: Slot::Double(3.0),
            third: Slot::Double(0.020),
            angle: Slot::Empty,
        },
        &[],
    );
    let result: DecodeResult = decode(doc);
    let mut ir = result.ir().clone();
    let sketch = ir.design.sketches[0].clone();
    let profile = crate::sketches::sketch_profile_id(&sketch.id).unwrap();
    let def = ir
        .design
        .scopes
        .iter()
        .find(|scope| super::features_in_scope(&ir, &scope.definition).contains(&sketch.owner))
        .unwrap()
        .definition
        .clone();

    let entity_ns = cadmpeg_ir::identity_namespace!("solidedge", "model", "sketch_entity");
    let p0 = SketchEntityId::compose(&entity_ns, cadmpeg_ir::identity_key!("p0"));
    let p1 = SketchEntityId::compose(&entity_ns, cadmpeg_ir::identity_key!("p1"));
    let c0 = SketchEntityId::compose(&entity_ns, cadmpeg_ir::identity_key!("c0"));
    for (id, curve) in [
        (
            p0.clone(),
            PlanarCurve::Point(FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap()),
        ),
        (
            p1.clone(),
            PlanarCurve::Point(FinitePoint2::new(Point2 { u: 50.0, v: 0.0 }).unwrap()),
        ),
        (
            c0.clone(),
            PlanarCurve::Circle {
                center: FinitePoint2::new(Point2 { u: 0.0, v: 0.0 }).unwrap(),
                radius: PositiveLength::new(10.0).unwrap(),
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
    let push_constraint = |ir: &mut cadmpeg_ir::CadIr, member: u32, relation: SketchRelation<_>| {
        ir.design.sketch_constraints.push(SketchConstraint {
            id: crate::sketches::constraint_id(profile, member),
            sketch: sketch.id.clone(),
            relation,
            name: None,
            active: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
    };
    push_constraint(
        &mut ir,
        300,
        SketchRelation::Distance {
            a: Operand::Entity(p0.clone()),
            b: Operand::Entity(p1.clone()),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Literal(Length::new(50.0).unwrap()),
        },
    );
    push_constraint(
        &mut ir,
        301,
        SketchRelation::Radial {
            of: c0.clone(),
            measure: RadialMeasure::Diameter,
            value: Dimension::Literal(Length::new(20.0).unwrap()),
        },
    );
    push_constraint(
        &mut ir,
        302,
        SketchRelation::Distance {
            a: Operand::Entity(p0),
            b: Operand::Entity(p1),
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Literal(Length::new(99.0).unwrap()),
        },
    );
    push_constraint(
        &mut ir,
        303,
        SketchRelation::Radial {
            of: c0,
            measure: RadialMeasure::Diameter,
            value: Dimension::Literal(Length::new(20.0).unwrap()),
        },
    );

    let classes = ["Name Manager object", "CLSID_JDim"];
    // Build a kind=4 diameter JDim whose primary slot holds the radius (0.010 m)
    // while its trailing displayed value holds the diameter (0.020 m).
    let mut diam = vec![0_u8; 202];
    diam[0] = 4;
    diam[136..140].copy_from_slice(&1_u32.to_le_bytes());
    diam[140..144].copy_from_slice(&77_u32.to_le_bytes());
    diam[190..194].copy_from_slice(&77_u32.to_le_bytes());
    diam[194..202].copy_from_slice(&0.010_f64.to_le_bytes());
    let without_tail = diam.clone();
    diam.extend_from_slice(&0.020_f64.to_le_bytes());
    diam.extend_from_slice(&[0x01, 0x00, 0x01, 0x00]);
    diam.extend_from_slice(&2_u32.to_le_bytes());
    diam.resize(diam.len() + 48, 0);

    let nm = nm_payload(&[
        (300, "SketchLen", NmOwner::None),
        (301, "SketchDiam", NmOwner::None),
        (302, "MismatchLen", NmOwner::None),
        (303, "HeaderDiam", NmOwner::None),
        (304, "LooseDiam", NmOwner::None),
    ]);
    let objects = vec![
        (0, 1, nm),
        (1, 300, jdim_payload(1, 0.050, None, 52)),
        (1, 301, diam),
        (1, 302, jdim_payload(1, 0.050, None, 52)),
        (1, 303, without_tail.clone()),
        (1, 304, without_tail),
    ];
    let (cluster_bytes, map_bytes, tt_bytes) = build_psm_streams(&classes, &objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let types = TypeTable::parse(&tt_bytes).unwrap();
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    assert_eq!(
        crate::dimension::value(cluster.object(301).unwrap().bytes),
        Some(0.010)
    );

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&cluster_bytes, &arena, &policy).unwrap();
    let mut losses = Vec::new();
    project(&ctx, &cluster, &types, &def, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();
    // The header value of `LooseDiam` is a radius or a diameter, and no circle
    // decides which.
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, SolidEdgeLossCode::ParameterValueUnread.kind());
    assert_eq!(param_named(&ir, "LooseDiam").value, None);
    let len_param = param_named(&ir, "SketchLen");
    let diam_param = param_named(&ir, "SketchDiam");
    let header_param = param_named(&ir, "HeaderDiam");
    for param in [diam_param, header_param] {
        assert_eq!(
            param.value,
            Some(ParameterValue::Number(
                cadmpeg_ir::scalar::FiniteReal::new(20.0).unwrap()
            ))
        );
    }
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx + 3].relation,
        SketchRelation::Radial { value: Dimension::Parameter(id), .. } if id == &header_param.id
    ));
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx].relation,
        SketchRelation::Distance { value: Dimension::Parameter(id), .. } if id == &len_param.id
    ));
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx + 1].relation,
        SketchRelation::Radial { value: Dimension::Parameter(id), .. } if id == &diam_param.id
    ));
    assert!(matches!(
        &ir.design.sketch_constraints[start_idx + 2].relation,
        SketchRelation::Distance { value: Dimension::Literal(len), .. } if (len.get() - 99.0).abs() < EPS_VAL
    ));
    assert_eq!(neutral_errors(&ir), Vec::<String>::new());
}
