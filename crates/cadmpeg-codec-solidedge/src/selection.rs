// SPDX-License-Identifier: Apache-2.0
//! The ordered input selections that the design states.

use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, Selection};

pub(crate) fn input_selection(
    targets: impl Iterator<Item = PickTarget>,
    invalid: &str,
) -> Result<OrderedSelection, String> {
    let picks = targets.map(Picked::new).collect();
    Selection::named(Anchor::Input, picks).map_err(|_| invalid.to_owned())
}
