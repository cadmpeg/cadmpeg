// SPDX-License-Identifier: Apache-2.0
//! A sheet-metal feature's own bend allowance, and the corner of a flange on
//! several edges (§6.6).

use super::*;
use cadmpeg_ir::design::ops::sheet_metal::CornerSeamForm;

fn flange(edges: &[u32], corner: Option<CornerSeamForm>) -> SheetMetalKind {
    SheetMetalKind::Flange(Flange {
        edges: named(
            edges
                .iter()
                .map(|&index| entity(NameKind::Edge, index))
                .collect(),
        ),
        height: None,
        angle: None,
        width: None,
        bend: bend(),
        rule: None,
        height_datum: None,
        position: None,
        corner,
        outline: None,
    })
}

fn stating(kind: SheetMetalKind, allowance: BendAllowance) -> CadIr {
    with(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: Some(allowance),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}

fn k_factor() -> BendAllowance {
    BendAllowance::KFactor(Dimension::Literal(
        cadmpeg_ir::scalar::FiniteReal::new(0.44).unwrap(),
    ))
}

fn open_corner() -> CornerSeamForm {
    CornerSeamForm::Open {
        gap: Some(Dimension::Literal(
            cadmpeg_ir::scalar::NonNegativeLength::new(0.5).unwrap(),
        )),
    }
}

#[test]
fn a_feature_with_a_bend_can_state_its_own_allowance() {
    assert_no_design_finding(&stating(flange(&[1], None), k_factor()));
    assert_no_design_finding(&stating(
        SheetMetalKind::FlatPattern { fixed: None },
        k_factor(),
    ));
}

#[test]
fn a_feature_without_a_bend_states_no_allowance() {
    assert_finding(
        &stating(
            SheetMetalKind::Wall {
                profile: unread(),
                thickness: None,
                side: None,
                rule: None,
            },
            k_factor(),
        ),
        "design.sheet-metal-allowance-kind-no-bend",
    );
}

#[test]
fn the_table_of_a_feature_allowance_is_checked() {
    let empty = BendAllowance::KFactorTable(KFactorTable {
        rows: Vec::new(),
        lookup: None,
    });
    assert_finding(
        &stating(flange(&[1], None), empty),
        "design.kfactortable-empty-ratios-do-not-increase",
    );
}

#[test]
fn a_flange_corner_joins_two_edges() {
    assert_no_design_finding(&with(sheet(flange(&[1, 2], Some(open_corner())))));
    assert_finding(
        &with(sheet(flange(&[1], Some(open_corner())))),
        "design.flange-corner-fewer-two-edges",
    );
}
