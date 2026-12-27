// SPDX-License-Identifier: Apache-2.0
//! The instances and records that a read gives up or drops.

use std::collections::BTreeMap;

use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Cause;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Lost {
    GivenUp {
        cause: Cause,
        error: String,
    },
    Dropped {
        needs: u64,
        record: Option<Identity>,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Lists {
    pub(crate) instances: BTreeMap<u64, Lost>,
    pub(crate) records: Vec<(Identity, u64)>,
}

#[derive(Debug, Default)]
pub(crate) struct LostInstances(std::sync::Mutex<Lists>);

impl Clone for LostInstances {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(self.lock().clone()))
    }
}

impl PartialEq for LostInstances {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) || *self.lock() == *other.lock()
    }
}

impl LostInstances {
    fn lock(&self) -> std::sync::MutexGuard<'_, Lists> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn give_up(&self, id: u64, cause: Cause, error: impl std::fmt::Display) {
        self.lock()
            .instances
            .entry(id)
            .or_insert_with(|| Lost::GivenUp {
                cause,
                error: error.to_string(),
            });
    }

    pub(crate) fn give_up_for(&self, id: u64, cause: Cause, why: &LossNote) {
        self.give_up(id, cause, format_args!("{}: {}", why.code, why.message));
    }

    pub(crate) fn drop_with(&self, id: u64, needs: u64) {
        self.lock().instances.entry(id).or_insert(Lost::Dropped {
            needs,
            record: None,
        });
    }

    pub(crate) fn drop_record_with(&self, id: u64, record: Identity, needs: u64) {
        let mut lists = self.lock();
        match lists.instances.entry(id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Lost::Dropped {
                    needs,
                    record: Some(record),
                });
            }
            std::collections::btree_map::Entry::Occupied(entry) => {
                if matches!(entry.get(), Lost::Dropped { record: Some(first), .. } if *first != record)
                {
                    lists.records.push((record, needs));
                }
            }
        }
    }

    pub(crate) fn drop_record(&self, record: Identity, needs: u64) {
        self.lock().records.push((record, needs));
    }

    pub(crate) fn contains(&self, id: u64) -> bool {
        self.lock().instances.contains_key(&id)
    }

    pub(crate) fn take(&self) -> Lists {
        std::mem::take(&mut *self.lock())
    }
}
