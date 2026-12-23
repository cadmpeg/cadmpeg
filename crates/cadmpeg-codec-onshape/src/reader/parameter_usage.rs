// SPDX-License-Identifier: Apache-2.0
use std::cell::Cell;
use std::collections::BTreeMap;

use cadmpeg_ir::report::loss::LossNote;
use serde_json::Value;

use super::{features, rows};
use crate::loss::OnshapeLossCode;

#[derive(Clone, Copy, Debug)]
enum Disposition {
    Unread,
    Accounted,
    /// Stated, in a form the remark names.
    Remarked(&'static str),
    Partial(&'static str),
}

#[derive(Debug)]
pub(super) struct ParameterUsage<'a> {
    record: &'a Value,
    dispositions: BTreeMap<&'a str, Cell<Disposition>>,
}

impl<'a> ParameterUsage<'a> {
    pub(super) fn new(record: &'a Value) -> Self {
        let dispositions = Self::keys(record)
            .map(|key| (key, Cell::new(Disposition::Unread)))
            .collect();
        Self {
            record,
            dispositions,
        }
    }

    fn keys(record: &Value) -> impl Iterator<Item = &str> {
        rows(record, "parameters")
            .unwrap_or_default()
            .iter()
            .filter_map(|row| row["parameterId"].as_str())
    }

    pub(super) fn account(&self, keys: &[&str]) {
        for key in keys {
            if let Some(state) = self
                .dispositions
                .get(key)
                .filter(|state| matches!(state.get(), Disposition::Unread))
            {
                state.set(Disposition::Accounted);
            }
        }
    }

    pub(super) fn partial(&self, key: &str, reason: &'static str) {
        if let Some(state) = self.dispositions.get(key) {
            state.set(Disposition::Partial(reason));
        }
    }

    /// Account `key`, whose design field states it in the form `remark` names.
    pub(super) fn remark(&self, key: &str, remark: &'static str) {
        if let Some(state) = self.dispositions.get(key) {
            state.set(Disposition::Remarked(remark));
        }
    }

    pub(super) fn ignore_false(&self, keys: &[&str]) {
        self.ignore_value(keys, &Value::Bool(false));
    }

    pub(super) fn ignore_value(&self, keys: &[&str], value: &Value) {
        self.ignore_rows(keys, |row| row.get("value") == Some(value));
    }

    pub(super) fn ignore_empty_queries(&self, keys: &[&str]) {
        self.ignore_rows(keys, |row| {
            row.get("queries")
                .is_none_or(|queries| queries.as_array().is_some_and(Vec::is_empty))
        });
    }

    /// Accounts each of `keys` whose parameter row satisfies `ignored`.
    fn ignore_rows(&self, keys: &[&str], ignored: impl Fn(&Value) -> bool) {
        for &key in keys {
            if features::parameter(self.record, key).is_ok_and(&ignored) {
                self.account(&[key]);
            }
        }
    }

    /// Whether a stored parameter has no design field.
    pub(super) fn unread(&self) -> bool {
        Self::keys(self.record).any(|key| !self.read(key))
    }

    /// Whether [`Self::report`] names the parameter `key`: the record stores it
    /// and no design field states it.
    pub(super) fn reports(&self, key: &str) -> bool {
        self.dispositions.contains_key(key) && !self.read(key)
    }

    /// Whether a design field states the parameter `key`.
    pub(super) fn read(&self, key: &str) -> bool {
        matches!(
            self.dispositions.get(key).map(Cell::get),
            Some(Disposition::Accounted | Disposition::Remarked(_))
        )
    }

    pub(super) fn report(&self, subject: &str, notes: &mut Vec<LossNote>) {
        for key in Self::keys(self.record) {
            let reason = match self.dispositions.get(key).map(Cell::get) {
                Some(Disposition::Accounted) => continue,
                Some(Disposition::Partial(reason) | Disposition::Remarked(reason)) => reason,
                Some(Disposition::Unread) | None => "has no projected design field",
            };
            notes.push(
                OnshapeLossCode::DesignParameterUnprojected
                    .note(format!("parameter {key} {reason}; subject: {subject}")),
            );
        }
    }
}
