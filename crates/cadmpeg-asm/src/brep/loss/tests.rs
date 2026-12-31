// SPDX-License-Identifier: Apache-2.0

use super::{settle_losses, AsmLoss, RetainedKind};
use cadmpeg_ir::report::loss::{LossKind, LossNote, LossTaxonomy};

fn noted(tag: &'static str, loss: &AsmLoss<'_>) -> LossNote {
    let namespace = cadmpeg_ir::loss_namespace!("test");
    let kind = LossKind::namespaced(namespace, tag, LossTaxonomy::DecodeDiagnostic);
    LossNote::new(kind, loss.to_string())
}

#[test]
fn a_native_support_pcurve_without_a_surface_is_named_by_its_side() {
    for (surface_present, pcurve_present, messages) in [
        (false, false, &[][..]),
        (true, false, &[]),
        (true, true, &[]),
        (
            false,
            true,
            &["Curve test:model:construction#0 support side 0 retains its native pcurve without a neutral surface chart"],
        ),
    ] {
        let ir =
            cadmpeg_test_support::intersection::unbound_support(surface_present, pcurve_present);
        let losses = settle_losses([], &ir.geometry.procedural_curves, |loss| {
            noted("support", loss)
        });
        assert!(losses.iter().map(|loss| loss.message.as_str()).eq(messages.iter().copied()));
    }
}

#[test]
fn cached_construction_kinds_resolve_aliases_and_keep_one_loss() {
    use crate::brep::{stats, AsmBrep};
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};

    let definition = |name: &str| {
        vec![
            Token::SubtypeOpen,
            Token::Ident(name.into()),
            Token::SubtypeClose,
        ]
    };
    let table =
        SubtypeTable::from_definitions(vec![(definition("srf_srf_v_bl_spl_sur").into(), 0)]);
    let record = |tokens: Vec<Token>| Record {
        index: 0,
        name: "spline".into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let mut out = AsmBrep::default();
    for tokens in [
        definition("cyl_spl_sur"),
        definition("srf_srf_v_bl_spl_sur"),
        vec![
            Token::SubtypeOpen,
            Token::Ident("ref".into()),
            Token::Long(0),
            Token::SubtypeClose,
        ],
    ] {
        stats::count_cached_surface(&mut out.stats, &record(tokens), &table);
    }
    assert_eq!(out.stats.other_records(), 3);
    let losses = out.losses();
    let [super::AsmLoss::SurfaceCacheUntyped { surfaces, kinds }] = losses.as_slice() else {
        panic!("one cached-surface loss");
    };
    assert_eq!(*surfaces, 3);
    assert_eq!(
        kinds.get("cached-procedural-surface-untyped:cyl_spl_sur"),
        Some(&1)
    );
    assert_eq!(
        kinds.get("cached-procedural-surface-untyped:srf_srf_v_bl_spl_sur"),
        Some(&2)
    );
}

#[test]
fn settle_losses_excludes_only_carrier_records_and_includes_support_charts() {
    use cadmpeg_ir::ids::UnknownId;
    use cadmpeg_ir::native::unknown::UnknownRecord;

    let ir = cadmpeg_test_support::intersection::unbound_support(false, true);
    let mut brep = crate::brep::AsmBrep::default();
    brep.unknowns.push(UnknownRecord::retained(
        UnknownId::try_from("test:brep:carrier#0").unwrap(),
        0,
        Vec::new(),
        Vec::new(),
    ));
    let tvertex_id = UnknownId::try_from("test:brep:tvertex#1").unwrap();
    brep.unknowns.push(UnknownRecord::retained(
        tvertex_id.clone(),
        0,
        Vec::new(),
        Vec::new(),
    ));
    brep.retained_kinds.insert(tvertex_id, RetainedKind::Vertex);
    brep.stats.partial_procedural_supports = 2;
    brep.stats.other_record_kinds.insert("mesh_data".into(), 3);

    let notes = settle_losses(brep.losses(), &ir.geometry.procedural_curves, |loss| {
        let tag = match loss {
            AsmLoss::RecordRetained(RetainedKind::Vertex) => "vertex",
            AsmLoss::BlendSupportPartial { .. } => "blend",
            AsmLoss::RecordsUnread(_) => "unread",
            AsmLoss::UnmappedSupportChart { .. } => "support",
            _ => "other",
        };
        noted(tag, loss)
    });
    let codes: Vec<String> = notes.iter().map(|note| note.code.to_string()).collect();
    assert_eq!(
        codes,
        vec!["test/vertex", "test/blend", "test/unread", "test/support"]
    );
    assert!(notes[3]
        .message
        .starts_with("Curve test:model:construction#0 support side 0 "));
}

#[test]
fn unreferenced_known_carrier_record_is_reported_as_unread() {
    let source = String::from_utf8(crate::brep::tests::CONE_WITH_POINT_APEX_SAT.to_vec())
        .unwrap()
        .replace(
            "End-of-ASM-data \n",
            "plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\nEnd-of-ASM-data \n",
        );
    let bytes = source.as_bytes();
    let brep = crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        crate::brep::decode_with_header(
            ctx,
            &parsed.records,
            bytes,
            Some(&header),
            "stream",
            crate::asm_format!("f3d"),
            crate::brep::DecodePurpose::Model,
        )
        .expect("decode succeeds")
    })
    .expect("service context");
    let losses = brep.losses();
    assert!(
        losses.iter().any(|loss| matches!(
            loss,
            AsmLoss::RecordsUnread(kinds) if kinds.get("plane-surface") == Some(&1)
        )),
        "unreferenced plane-surface was silently omitted: {losses:#?}"
    );
}

#[test]
fn unread_record_named_like_sentinel_is_reported_as_unread() {
    let source = String::from_utf8(crate::brep::tests::CONE_WITH_POINT_APEX_SAT.to_vec())
        .unwrap()
        .replace(
            "End-of-ASM-data \n",
            "tedge-tolerance-unresolved $-1 -1 $-1 #\ncached-procedural-surface-untyped $-1 -1 $-1 #\nEnd-of-ASM-data \n",
        );
    let bytes = source.as_bytes();
    let brep = crate::test_support::with_service_context(bytes, |ctx| {
        let parsed = crate::sat::parse(ctx, bytes).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        crate::brep::decode_with_header(
            ctx,
            &parsed.records,
            bytes,
            Some(&header),
            "stream",
            crate::asm_format!("f3d"),
            crate::brep::DecodePurpose::Model,
        )
        .expect("decode succeeds")
    })
    .expect("service context");
    let losses = brep.losses();
    assert!(
        losses.iter().any(|loss| matches!(
            loss,
            AsmLoss::RecordsUnread(kinds)
                if kinds.get("tedge-tolerance-unresolved") == Some(&1)
                    && kinds.get("cached-procedural-surface-untyped") == Some(&1)
        )),
        "unread records matching sentinel keys were dropped or misclassified: {losses:#?}"
    );
}

#[test]
fn referenced_subshell_and_wire_are_not_reported_unread() {
    use crate::brep::{decode_with_header, DecodePurpose};
    use crate::sab::{Record, Token};
    let rec = |index: usize, name: &str, refs: &[i64], extra: Vec<Token>| {
        let mut tokens: Vec<Token> = refs.iter().copied().map(Token::Ref).collect();
        tokens.extend(extra);
        Record {
            index,
            name: name.into(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
    };
    let records = [
        rec(0, "body", &[-1, -1, -1, 1], vec![]),
        rec(1, "lump", &[-1, -1, -1, -1, 2, 0], vec![]),
        rec(2, "shell", &[-1, -1, -1, -1, 3, -1, -1, 1], vec![]),
        rec(3, "subshell", &[-1, -1, -1, 2, -1, -1, -1, 4], vec![]),
        rec(4, "wire", &[-1, -1, -1, -1, -1, 3, -1], vec![Token::False]),
        // Unreferenced records of the same kinds must still be reported unread.
        rec(10, "subshell", &[-1, -1, -1, -1, -1, -1, -1, -1], vec![]),
        rec(
            11,
            "wire",
            &[-1, -1, -1, -1, -1, -1, -1],
            vec![Token::False],
        ),
    ];
    let brep = crate::test_support::with_service_context(&[], |ctx| {
        decode_with_header(
            ctx,
            &records,
            &[],
            None,
            "stream",
            crate::asm_format!("f3d"),
            DecodePurpose::Model,
        )
        .expect("decode succeeds")
    })
    .expect("service context");
    assert_eq!(brep.stats.unread_record_kinds.get("subshell"), Some(&1));
    assert_eq!(brep.stats.unread_record_kinds.get("wire"), Some(&1));
}
