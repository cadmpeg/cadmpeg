// SPDX-License-Identifier: Apache-2.0
//! Identifiers of the curves that a restated support gains.

use std::collections::BTreeSet;
use std::f64::consts::PI;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::CadIr;

use super::{
    cone_sector, cut_cylinder_sector, cylinder_band_across_two_periods, loop_periods,
    sector_under_helix, sphere_lune, sphere_lune_with_pole_uses, torus_band_across_the_seam,
    torus_patch,
};

#[test]
fn a_restated_support_gives_its_new_curves_ids_that_no_curve_has() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default())
        .expect("an evaluation context");
    let restate = |ir: &CadIr| {
        let (restated, ..) =
            crate::writer::rational_support::rational_analytic_supports(&ctx, ir, |_| true)
                .expect("the support is restated");
        restated.into_owned()
    };
    let mut checked = 0;
    for ir in vec![
        sphere_lune(1.0),
        sphere_lune(5.0),
        cone_sector(5.0),
        torus_patch([5.0, 5.0]),
        cut_cylinder_sector(5.0, false),
        cut_cylinder_sector(5.0, true),
        sphere_lune_with_pole_uses(1.0),
        sphere_lune_with_pole_uses(5.0),
        sector_under_helix(&["bottom", "start", "end", "cut"], 0.0),
        sector_under_helix(&["bottom", "start", "end", "cut"], 1.0),
        sector_under_helix(&[], 1.0),
        torus_band_across_the_seam(),
        cylinder_band_across_two_periods(),
        loop_periods::cylinder_band([0.0, 0.0], Some([[-0.1, 0.1], [3.0, 5.0]]), true, false),
        loop_periods::cylinder_band([0.0, PI], None, true, false),
    ] {
        let (stated, _) = crate::writer::exact::state_pcurves(&ctx, &ir, |_| true)
            .expect("the curves are stated");
        let mut stated = stated.into_owned();
        let first = restate(&stated);
        let Some(made) = first.geometry.pcurves.iter().find(|pcurve| {
            pcurve.id.as_str().starts_with("iges:writer:pcurve#")
                && stated
                    .geometry
                    .pcurves
                    .iter()
                    .all(|old| old.id != pcurve.id)
        }) else {
            continue;
        };
        checked += 1;
        let mut taken = stated.geometry.pcurves[0].clone();
        taken.id = made.id.clone();
        stated.geometry.pcurves.push(taken);
        let second = restate(&stated);
        let mut ids = BTreeSet::new();
        for pcurve in &second.geometry.pcurves {
            assert!(
                ids.insert(pcurve.id.as_str()),
                "two curves have {}",
                pcurve.id
            );
        }
    }
    assert!(checked > 0, "no fixture makes a curve");
}
