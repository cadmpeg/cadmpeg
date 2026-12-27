// SPDX-License-Identifier: Apache-2.0
//! The arenas of a document by name, and the records in them by id.

use crate::schema::ArenaRecord;
use serde::Serialize;

pub mod home;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Arena {
    Home {
        home: &'static str,
        field: &'static str,
    },
    Native {
        codec: String,
        arena: String,
    },
}

impl Arena {
    pub(crate) fn identifies(&self) -> bool {
        !matches!(
            self,
            Self::Home {
                home: "design",
                field: "scopes",
            }
        )
    }

    pub(crate) fn holds_states(&self) -> bool {
        self.is_evaluations()
            || matches!(
                self,
                Self::Home {
                    home: "process",
                    field: "states",
                }
            )
    }

    pub(crate) fn is_evaluations(&self) -> bool {
        matches!(
            self,
            Self::Home {
                home: "design",
                field: "evaluations",
            }
        )
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Home { field, .. } => field,
            Self::Native { .. } => "native",
        }
    }
}

impl std::fmt::Display for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Home { home, field } => write!(f, "{home}.{field}"),
            Self::Native { codec, arena } => write!(f, "native.{codec}.{arena}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Seed {
    pub arena: Arena,
    pub id: String,
}

#[derive(Debug)]
pub(crate) struct RepeatedId {
    pub(crate) arena: crate::arenas::Arena,
    pub(crate) id: String,
    pub(crate) copies: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DifferingCopies {
    /// Every copy, for the decode wrapper's give-up (§2.8).
    Keep,
    /// The first copy in arena order, as a CADIR writer states it (§3.4).
    First,
}

pub(crate) fn drop_repeated_copies<T: PartialEq>(
    records: &mut Vec<T>,
    id: impl Fn(&T) -> &str,
    arena: &crate::arenas::Arena,
    differing: DifferingCopies,
    repeated: &mut Vec<RepeatedId>,
) {
    let mut run: Option<(RepeatedId, bool)> = None;
    records.dedup_by(|later, earlier| {
        if id(later) != id(earlier) {
            return false;
        }
        match run.as_mut() {
            Some((current, differs)) if current.id == id(later) => {
                current.copies += 1;
                *differs |= later != earlier;
            }
            _ => {
                repeated.extend(
                    run.take()
                        .filter(|(_, differs)| *differs)
                        .map(|(repeated_id, _)| repeated_id),
                );
                run = Some((
                    RepeatedId {
                        arena: arena.clone(),
                        id: id(later).to_owned(),
                        copies: 2,
                    },
                    later != earlier,
                ));
            }
        }
        differing == DifferingCopies::First || later == earlier
    });
    repeated.extend(
        run.filter(|(_, differs)| *differs)
            .map(|(repeated_id, _)| repeated_id),
    );
}

#[derive(Debug)]
pub(crate) struct Holder {
    pub(crate) arena: Arena,
    pub(crate) id: String,
    pub(crate) names: Vec<(String, String)>,
}

impl Holder {
    pub(crate) fn of<'k, T: Serialize>(
        arena: &Arena,
        id: &str,
        entity: &T,
        lookup: impl Fn(&str) -> Option<&'k str>,
    ) -> Option<Self> {
        let value = crate::hash::finite_json::to_json_value(entity).ok()?;
        let mut names = Vec::new();
        crate::reference_walk::visit_edges(
            &value,
            "",
            true,
            &|text| lookup(text).into_iter().collect(),
            &mut |path, target: &str| {
                names.push((path.to_owned(), target.to_owned()));
                true
            },
        );
        keys(&value, "", &lookup, &mut names);
        (!names.is_empty()).then(|| Self {
            arena: arena.clone(),
            id: id.to_owned(),
            names,
        })
    }
}

fn keys<'k>(
    value: &serde_json::Value,
    path: &str,
    lookup: &impl Fn(&str) -> Option<&'k str>,
    names: &mut Vec<(String, String)>,
) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if !path.is_empty() {
                    if let Some(target) = lookup(key) {
                        names.push((path.to_owned(), target.to_owned()));
                    }
                }
                let child_path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                keys(child, &child_path, lookup, names);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                keys(item, path, lookup, names);
            }
        }
        _ => {}
    }
}

pub(crate) fn record_text<T: Serialize>(copies: &[T]) -> String {
    fn text<U: Serialize + ?Sized>(value: &U) -> String {
        crate::hash::finite_json::to_compact_canonical_json_string(value).unwrap_or_else(|_| {
            crate::hash::finite_json::to_json_value(value)
                .map(|value| value.to_string())
                .unwrap_or_default()
        })
    }
    match copies {
        [one] => text(one),
        copies => text(copies),
    }
}

pub(crate) fn records<'a, T: ArenaRecord>(records: &'a [T], id: &str) -> &'a [T] {
    let start = records.partition_point(|record| record.record_identity() < id);
    let length = records[start..]
        .iter()
        .take_while(|record| record.record_identity() == id)
        .count();
    &records[start..start + length]
}

pub(crate) fn records_mut<'a, T: ArenaRecord>(records: &'a mut [T], id: &str) -> &'a mut [T] {
    let start = records.partition_point(|record| record.record_identity() < id);
    let length = records[start..]
        .iter()
        .take_while(|record| record.record_identity() == id)
        .count();
    &mut records[start..start + length]
}
