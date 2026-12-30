// SPDX-License-Identifier: Apache-2.0
//! Validate transition membership without materializing geometry rows.
use super::{
    check_delta_order, check_entity_membership, check_persistent_tags_order, check_row_delta_order,
    EntityMembership,
};
use crate::history_records::fast_map::FastSet;
use crate::history_records::{
    AsmHistoricalEntityDelta, AsmHistoricalRow, AsmHistoricalRowDelta, AsmHistoricalRowsDelta,
    AsmHistoricalSlotRepeat, AsmHistoricalTopologyDelta, AsmHistoricalTransition,
    AsmTransitionError,
};

macro_rules! slot_sets {
    ($($family:ident),*) => {
        #[derive(Default)]
        struct SlotSets {
            surfaces: FastSet<i64>,
            curves: FastSet<i64>,
            $($family: FastSet<i64>,)*
        }

        impl SlotSets {
            fn apply(
                &mut self,
                AsmHistoricalTopologyDelta { surfaces, curves, $($family),* }:
                    &AsmHistoricalTopologyDelta,
                updated: &[i64],
            ) -> Result<(), AsmTransitionError> {
                $(apply_entities(&mut self.$family, $family, updated)?;)*
                apply_entities(&mut self.surfaces, surfaces, updated)?;
                apply_entities(&mut self.curves, curves, updated)
            }
        }
    };
}
slot_families!(slot_sets);

macro_rules! row_sets {
    ($($table:ident),*) => {
        #[derive(Default)]
        struct RowSets {
            face_envelopes: FastSet<i64>,
            edge_envelopes: FastSet<i64>,
            surface_repeats: FastSet<i64>,
            curve_repeats: FastSet<i64>,
            persistent_subentity_tags: FastSet<i64>,
            $($table: FastSet<i64>,)*
        }

        impl RowSets {
            fn apply(
                &mut self,
                AsmHistoricalRowsDelta {
                    face_envelopes,
                    edge_envelopes,
                    surface_repeats,
                    curve_repeats,
                    persistent_subentity_tags,
                    $($table),*
                }: &AsmHistoricalRowsDelta,
            ) -> Result<(), AsmTransitionError> {
                apply_rows(&mut self.face_envelopes, face_envelopes)?;
                apply_rows(&mut self.edge_envelopes, edge_envelopes)?;
                apply_rows(&mut self.surface_repeats, surface_repeats)?;
                apply_rows(&mut self.curve_repeats, curve_repeats)?;
                check_persistent_tags_order(persistent_subentity_tags)?;
                apply_rows(&mut self.persistent_subentity_tags, persistent_subentity_tags)?;
                $(apply_rows(&mut self.$table, $table)?;)*
                Ok(())
            }
        }
    };
}
row_tables!(row_sets);

#[derive(Default)]
pub(super) struct Memberships {
    slots: SlotSets,
    rows: RowSets,
}

impl EntityMembership for FastSet<i64> {
    fn updates_match(&self, delta: &AsmHistoricalEntityDelta, updated: &[i64]) -> bool {
        updated
            .iter()
            .copied()
            .filter(|slot| self.contains(slot) && delta.deleted.binary_search(slot).is_err())
            .eq(delta.updated.iter().copied())
    }

    fn first_present(&self, keys: &[i64]) -> Option<i64> {
        keys.iter().copied().find(|slot| self.contains(slot))
    }

    fn first_absent(&self, keys: &[i64]) -> Option<i64> {
        keys.iter().copied().find(|slot| !self.contains(slot))
    }

    fn has_between(&self, low: i64, high: i64) -> bool {
        self.iter().any(|&slot| slot > low && slot < high)
    }
}

fn apply_entities(
    current: &mut FastSet<i64>,
    delta: &AsmHistoricalEntityDelta,
    updated: &[i64],
) -> Result<(), AsmTransitionError> {
    if delta.is_empty() {
        return Ok(());
    }
    check_delta_order(delta)?;
    check_entity_membership(delta, current, updated)?;
    for slot in &delta.deleted {
        current.remove(slot);
    }
    current.extend(&delta.inserted);
    Ok(())
}

fn apply_rows<R: AsmHistoricalRow>(
    current: &mut FastSet<i64>,
    delta: &AsmHistoricalRowDelta<R>,
) -> Result<(), AsmTransitionError> {
    check_row_delta_order(delta)?;
    for key in &delta.removed {
        if !current.remove(key) {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
    }
    current.extend(delta.set.iter().map(R::key));
    Ok(())
}

impl Memberships {
    pub(super) fn has_retained_rows(&self) -> bool {
        macro_rules! any {
            ($($table:ident),*) => { false $(|| !self.rows.$table.is_empty())* };
        }
        retained_tables!(any)
    }
    pub(super) fn apply(
        &mut self,
        transition: &AsmHistoricalTransition,
    ) -> Result<(), AsmTransitionError> {
        self.slots
            .apply(&transition.topology, &transition.records.updated)?;
        self.rows.apply(&transition.rows)?;
        macro_rules! check_repeats {
            ($($family:ident: $repeats:ident),*) => {
                $({
                    let named = |row: &AsmHistoricalSlotRepeat| {
                        row.count >= 2 && self.slots.$family.contains(&row.slot)
                    };
                    let repeated = |slot: &i64| self.rows.$repeats.contains(slot);
                    if !transition.rows.$repeats.set.iter().all(named)
                        || transition.topology.$family.deleted.iter().any(repeated)
                    {
                        return Err(AsmTransitionError::MembershipCoverage);
                    }
                })*
            };
        }
        repeated_families!(check_repeats);
        Ok(())
    }
}
