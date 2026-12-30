// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::geometry::ProfileGeometryWork;

#[test]
fn each_assumption_charges_its_own_loss() {
    let feature = cadmpeg_f3d_native::ids::neutral_feature_id_parts("f3d:design", "Extrude", 1, 10);
    let mut codes = std::collections::BTreeSet::new();
    for one in [
        ProfileNotes::CROSSING_RUNS,
        ProfileNotes::COINCIDENT,
        ProfileNotes::ISLAND_ABSENCE,
        ProfileNotes::COINCIDENT_CIRCLE_PIECE,
        ProfileNotes::PIECE_PARTITION,
    ] {
        let work = ProfileGeometryWork::new();
        work.note(one);
        work.finish_selection();
        let mut losses = work.losses();
        losses.extend(work.coincident_losses([0; 2], &format!("Feature {feature}")));
        assert_eq!(losses.len(), 1);
        codes.insert(format!("{:?}", losses[0].code));
    }
    assert_eq!(codes.len(), 5);
}
