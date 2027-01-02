// SPDX-License-Identifier: Apache-2.0
//! A sheet-metal feature's own bend allowance, and the corner of a flange on
//! several edges (§6.6).

use super::*;
use cadmpeg_ir::design::ops::sheet_metal::CornerSeamForm;

fn flange(edges: &[u32], corner: Option<CornerSeamForm>) -> SheetMetalKind {
    SheetMetalKind::Flange(Flange {
        corner,
        ..Flange::new(
            named(
                edges
                    .iter()
                    .map(|&index| entity(NameKind::Edge, index))
                    .collect(),
            ),
            bend(),
        )
    })
}

fn stating(kind: SheetMetalKind, allowance: BendAllowance) -> CadIr {
    with(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        allowance: Some(allowance),
        ..SheetMetal::new(kind)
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
    let empty = BendAllowance::KFactorTable(KFactorTable::new());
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

#[test]
fn a_literal_k_factor_outside_the_sheet_is_refused() {
    let outside = BendAllowance::KFactor(Dimension::Literal(
        cadmpeg_ir::scalar::FiniteReal::new(1.5).unwrap(),
    ));
    assert_finding(
        &stating(flange(&[1], None), outside),
        "design.kfactor-outside-sheet",
    );
}

#[test]
fn a_bound_k_factor_outside_the_sheet_is_refused() {
    let held = cadmpeg_ir::test_support::design::parameter(
        "k",
        cadmpeg_ir::design::units::ValueKind::Integer,
    );
    let bound = BendAllowance::KFactor(Dimension::Parameter(held.id.clone()));
    let mut ir = stating(flange(&[1], None), bound);
    ir.design
        .parameters
        .push(cadmpeg_ir::design::parameter::DesignParameter {
            value: Some(cadmpeg_ir::design::parameter::ParameterValue::Integer(2)),
            ..held
        });
    assert_finding(&ir, "design.kfactor-outside-sheet");
}
