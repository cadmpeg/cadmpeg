// SPDX-License-Identifier: Apache-2.0
//! The arenas of a document by name, and the records in them by id.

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
