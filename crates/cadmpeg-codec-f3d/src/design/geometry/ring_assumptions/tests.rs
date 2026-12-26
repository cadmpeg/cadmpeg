// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn each_assumption_charges_its_own_loss() {
    let feature = cadmpeg_f3d_native::ids::neutral_feature_id_parts("f3d:design", "Extrude", 1, 10);
    let mut codes = std::collections::BTreeSet::new();
    for one in [
        RingAssumptions::CROSSING_RUNS,
        RingAssumptions::COINCIDENT,
        RingAssumptions::ISLAND_ABSENCE,
        RingAssumptions::COINCIDENT_CIRCLE_PIECE,
        RingAssumptions::PIECE_PARTITION,
    ] {
        let work = ProfileGeometryWork::new();
        one.charge(&work);
        work.finish_selection();
        let mut losses = work.losses();
        losses.extend(work.coincident_losses([0; 2], &format!("Feature {feature}")));
        assert_eq!(losses.len(), 1);
        codes.insert(format!("{:?}", losses[0].code));
    }
    assert_eq!(codes.len(), 5);
}
