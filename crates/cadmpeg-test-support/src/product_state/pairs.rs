// SPDX-License-Identifier: Apache-2.0
//! Two documents that state one product in two ways.

use cadmpeg_ir::CadIr;

use super::build::{
    activate, add_configuration, add_part, definition_mut, finished, occurrence_mut, place,
    suppressed, two_parts,
};
use super::documents::{
    a_nested_override, a_stored_evaluation, an_inactive_definition,
    moved_by_the_active_configuration,
};
use super::{configuration, State};
use crate::model::{quarter_turn_z, translate};

/// One product, stated in two ways. Both sides show the same bodies at the
/// same places.
#[derive(Debug, Clone)]
pub struct Pair {
    /// What the two ways are.
    pub name: &'static str,
    /// Each document, in the state that a caller asks for by name, or in its
    /// current state where that is `None`.
    pub sides: [(CadIr, Option<State>); 2],
}

/// Every pair.
#[must_use]
pub fn pairs() -> Vec<Pair> {
    let far = translate(540.0, 0.0, 0.0);
    vec![
        Pair {
            name: "a placement of the occurrence, and of the active configuration",
            sides: [
                (
                    changed(|ir| occurrence_mut(ir, "tall-1").transform = Some(far)),
                    None,
                ),
                (moved_by_the_active_configuration().ir, None),
            ],
        },
        Pair {
            name: "suppressed by the occurrence, and by a parent configuration",
            sides: [
                (
                    changed(|ir| occurrence_mut(ir, "tall-1").suppressed = Some(true)),
                    None,
                ),
                (
                    changed(|ir| {
                        let out = vec![("tall-1", suppressed(true))];
                        add_configuration(ir, "root", "wide", None, out);
                        add_configuration(ir, "root", "open", Some("wide"), Vec::new());
                        activate(ir, "root", "open");
                    }),
                    None,
                ),
            ],
        },
        Pair {
            name: "the active configuration, and the same one by name",
            sides: [
                (moved_by_the_active_configuration().ir, None),
                (
                    moved_by_the_active_configuration().ir,
                    Some(State::Configuration(configuration("open"))),
                ),
            ],
        },
        Pair {
            name: "a nested override, and the parts placed directly",
            sides: [
                (a_nested_override().ir, None),
                (
                    changed(|ir| {
                        occurrence_mut(ir, "short-1").transform =
                            Some(quarter_turn_z(100.0, 0.0, 0.0));
                        occurrence_mut(ir, "tall-1").transform =
                            Some(quarter_turn_z(100.0, 70.0, 0.0));
                        place(ir, "root", "short-2", "short", translate(200.0, 0.0, 0.0));
                        place(ir, "root", "tall-2", "tall", translate(240.0, 0.0, 0.0));
                    }),
                    None,
                ),
            ],
        },
        Pair {
            name: "a stored evaluation, and its parts placed there",
            sides: [
                {
                    let stored = a_stored_evaluation();
                    let state = stored.named.into_iter().next().map(|(state, _)| state);
                    (stored.ir, state)
                },
                (
                    changed(|ir| {
                        occurrence_mut(ir, "short-1").transform = Some(translate(100.0, 0.0, 0.0));
                        add_part(ir, "drilled", 15.0);
                        let tall = occurrence_mut(ir, "tall-1");
                        tall.prototype = super::definition("drilled");
                        tall.transform = Some(translate(40.0, 0.0, 50.0));
                    }),
                    None,
                ),
            ],
        },
        Pair {
            name: "an inactive definition, and no occurrence of it",
            sides: [
                (an_inactive_definition().ir, None),
                (
                    changed(|ir| {
                        let gone = super::occurrence("tall-1");
                        definition_mut(ir, "root")
                            .occurrences
                            .retain(|id| *id != gone);
                        ir.model.occurrences.retain(|held| held.id != gone);
                    }),
                    None,
                ),
            ],
        },
    ]
}

fn changed(change: impl FnOnce(&mut CadIr)) -> CadIr {
    let mut ir = two_parts();
    change(&mut ir);
    finished(ir)
}
