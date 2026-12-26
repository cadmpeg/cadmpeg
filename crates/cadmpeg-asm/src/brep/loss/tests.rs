// SPDX-License-Identifier: Apache-2.0

use super::unmapped_support_charts;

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
        assert!(unmapped_support_charts(&ir.geometry.procedural_curves).eq(messages.iter().copied()));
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
