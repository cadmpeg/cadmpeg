// SPDX-License-Identifier: Apache-2.0
//! What every home of a document does with its arenas.

use cadmpeg_core::CodecError;

use crate::arenas::RepeatedId;

macro_rules! declare_home_nodes {
    ($home:ident, {$($field:ident),* $(,)?}) => {
        impl $crate::nodes::Nodes for $home {
            fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
                let Self { $($field,)* } = self;
                $(crate::nodes::Nodes::nodes($field, visit);)*
            }
        }
    };
}
pub(crate) use declare_home_nodes;

/// Methods every home struct derives from its own arenas.
macro_rules! declare_home_arenas {
    ($home:ident, $($field:ident: $ty:ty;)*) => {
        impl $home {
            /// Total number of admitted neutral entities across this home's arenas.
            pub fn entity_count(&self) -> usize {
                0 $(+ self.$field.len())*
            }

            pub(crate) fn is_finalized(&self) -> bool {
                true $(&& $crate::arenas::home::arena_is_ordered(&self.$field))*
            }

            pub(crate) fn unordered_arena(&self) -> Option<&'static str> {
                $(if !$crate::arenas::home::arena_is_strictly_ordered(&self.$field) {
                    return Some(stringify!($field));
                })*
                None
            }

            pub(crate) fn repeated_ids(&mut self, home: &'static str, differing: $crate::arenas::DifferingCopies) -> Vec<$crate::arenas::RepeatedId> {
                let mut repeated = Vec::new();
                $($crate::arenas::drop_repeated_copies(
                    &mut self.$field,
                    $crate::schema::ArenaRecord::record_identity,
                    &$crate::arenas::Arena::Home { home, field: stringify!($field) },
                    differing,
                    &mut repeated,
                );)*
                repeated
            }

            pub(crate) fn queue_repeated_id_scans<'a>(
                &'a mut self,
                home: &'static str,
                differing: $crate::arenas::DifferingCopies,
                jobs: &mut Vec<$crate::arenas::home::ArenaRepeatedScan<'a>>,
            ) {
                $(if self.$field.len() > 1 {
                    let rows = &mut self.$field;
                    jobs.push((
                        rows.len(),
                        Box::new(move || {
                            let mut repeated = Vec::new();
                            $crate::arenas::drop_repeated_copies(
                                rows,
                                $crate::schema::ArenaRecord::record_identity,
                                &$crate::arenas::Arena::Home { home, field: stringify!($field) },
                                differing,
                                &mut repeated,
                            );
                            repeated
                        }),
                    ));
                })*
            }

            pub(crate) fn id_at(&self, arena: &str, index: usize) -> Option<String> {
                $(if arena == stringify!($field) {
                    return self
                        .$field
                        .get(index)
                        .map(|record| $crate::schema::ArenaRecord::record_identity(record).to_owned());
                })*
                None
            }

            /// Sort each arena lexicographically by its entity identity.
            pub fn finalize(&mut self) {
                $($crate::arenas::home::sort_arena(&mut self.$field);)*
            }

            pub(crate) fn queue_sorts<'a>(&'a mut self, jobs: &mut Vec<$crate::arenas::home::ArenaSort<'a>>) {
                $(if self.$field.len() > 1 {
                    let rows = &mut self.$field;
                    jobs.push((rows.len(), Box::new(move || $crate::arenas::home::sort_arena(rows))));
                })*
            }

            fn append_arenas(&mut self, other: &mut Self) {
                $(self.$field.append(&mut other.$field);)*
            }

            /// Keeps the records whose identity `keep` accepts.
            pub fn retain_records(&mut self, keep: &dyn Fn(&str) -> bool) {
                $(self.$field.retain(|record| {
                    keep($crate::schema::ArenaRecord::record_identity(record))
                });)*
            }

            fn repro_select_arenas(&self, ids: &std::collections::BTreeSet<String>) -> Self {
                use $crate::schema::ArenaRecord;
                let mut selected = Self::default();
                $(selected.$field = self.$field.iter()
                    .filter(|entity| ids.contains(entity.record_identity())).cloned().collect();)*
                selected
            }
        }
    };
}
pub(crate) use declare_home_arenas;

/// The merge of a home whose records rewrite their identities.
macro_rules! declare_home_rewrite {
    ($home:ident, $($field:ident: $ty:ty;)*) => {
        impl $home {
            fn extend_rewritten_arenas<R: $crate::arenas::home::EntityRewrite>(
                &mut self, other: &mut Self, rewrite: &mut R,
            ) -> Result<(), $crate::arenas::home::ModelRewriteError<R::Error>> {
                $(
                    for entity in std::mem::take(&mut other.$field) {
                        self.$field.push(rewrite.rewrite(entity).map_err($crate::arenas::home::ModelRewriteError::Rewrite)?);
                    }
                )*
                Ok(())
            }
        }
    };
}
pub(crate) use declare_home_rewrite;

/// The merges of a home, over the arenas of [`declare_home_arenas!`].
macro_rules! declare_home_merge {
    ($noun:literal) => {
        #[doc = concat!("Appends every arena of `other` onto the matching arena of this ", $noun, ", each record as it is.")]
        pub fn append(&mut self, mut other: Self) {
            self.append_arenas(&mut other);
        }

        pub(crate) fn repro_select(&self, ids: &std::collections::BTreeSet<String>) -> Self {
            self.repro_select_arenas(ids)
        }

        #[doc = concat!("Append every arena of `other` onto the matching arena of this ", $noun, ", passing each entity through `rewrite`.")]
        #[doc(hidden)]
        pub fn extend_rewritten<R: $crate::arenas::home::EntityRewrite>(
            &mut self, mut other: Self, rewrite: &mut R,
        ) -> Result<(), $crate::arenas::home::ModelRewriteError<R::Error>> {
            self.extend_rewritten_arenas(&mut other, rewrite)
        }
    };
}
pub(crate) use declare_home_merge;

/// Refusal while rewriting or admitting model storage.
#[derive(Debug, thiserror::Error)]
#[doc(hidden)]
pub enum ModelRewriteError<E> {
    /// The entity rewriter refused its input.
    #[error("{0}")]
    Rewrite(E),
    /// The destination storage exceeded its resource limit.
    #[error("resource refusal: {0:?}")]
    Resource(CodecError),
}

impl From<ModelRewriteError<CodecError>> for CodecError {
    fn from(error: ModelRewriteError<CodecError>) -> Self {
        match error {
            ModelRewriteError::Rewrite(error) => error,
            ModelRewriteError::Resource(error) => error,
        }
    }
}

/// Per-entity rewrite applied by the rewrite of a home.
#[doc(hidden)]
pub trait EntityRewrite {
    /// Failure raised while rewriting one entity.
    type Error;

    /// Rewrite one arena entity.
    fn rewrite<T: crate::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error>;
}

pub(crate) type ArenaSort<'a> = (usize, Box<dyn FnOnce() + Send + 'a>);

pub(crate) type ArenaRepeatedJob<'a> = Box<dyn FnOnce() -> Vec<RepeatedId> + Send + 'a>;

pub(crate) type ArenaRepeatedScan<'a> = (usize, ArenaRepeatedJob<'a>);

pub(crate) fn sort_arena<T: crate::schema::ArenaRecord>(rows: &mut [T]) {
    if !arena_is_ordered(rows) {
        rows.sort_by(|left, right| left.record_identity().cmp(right.record_identity()));
    }
}

pub(crate) fn arena_is_ordered<T: crate::schema::ArenaRecord>(values: &[T]) -> bool {
    values
        .windows(2)
        .all(|pair| pair[0].record_identity() <= pair[1].record_identity())
}

pub(crate) fn arena_is_strictly_ordered<T: crate::schema::ArenaRecord>(values: &[T]) -> bool {
    values
        .windows(2)
        .all(|pair| pair[0].record_identity() < pair[1].record_identity())
}

pub(crate) fn sorted_rows<'a, T: crate::schema::ArenaRecord, U>(
    entities: &'a [T],
    project: impl FnMut(&'a T) -> U,
) -> Vec<U> {
    let mut refs = entities.iter().collect::<Vec<_>>();
    refs.sort_by(|left, right| left.record_identity().cmp(right.record_identity()));
    refs.into_iter().map(project).collect()
}
