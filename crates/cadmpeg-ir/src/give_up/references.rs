// SPDX-License-Identifier: Apache-2.0
//! The names that the records of a document hold of the ids a give-up
//! releases (§3.3).

use crate::arenas::{records, Arena, Holder};
use crate::document::CadIr;
use crate::give_up::{NativeLinks, References};
use crate::native::Native;

/// Adds to the references `$references` the names the records `$records`
/// of the arena `$arena` of the home `$home` hold: by
/// [`References::add_records`] for a home whose records have typed
/// references, and by [`References::add`] otherwise.
macro_rules! add_references {
    (geometry, $references:ident, $arena:expr, $records:expr) => {
        $references.add_records($arena, $records)
    };
    (model, $references:ident, $arena:expr, $records:expr) => {
        $references.add_records($arena, $records)
    };
    ($home:ident, $references:ident, $arena:expr, $records:expr) => {
        for entity in $records {
            $references.add(
                $arena,
                $crate::schema::ArenaRecord::record_identity(entity),
                entity,
            );
        }
    };
}

macro_rules! declare_references {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        impl CadIr {
            /// The references of the document added to `references`, which
            /// counts the ids it names that the document does not hold, by
            /// the walk its naming states (§3.3).
            pub(crate) fn references_from(
                &self,
                mut references: References,
            ) -> References {
                use crate::schema::ArenaRecord;
                $({
                    let arena = Arena::Home {
                        home: stringify!($home),
                        field: stringify!($field),
                    };
                    for entity in self.$home.$field.iter().filter(|_| arena.identifies()) {
                        references.hold(entity.record_identity());
                    }
                })*
                self.native.hold_ids(&mut references);
                self.names_of(references)
            }

            /// The names the records of the document hold of the ids
            /// `references` counts or names, added to `references`, by the
            /// walk its naming states (§3.3).
            pub(crate) fn names_of(
                &self,
                mut references: References,
            ) -> References {
                $({
                    let arena = Arena::Home {
                        home: stringify!($home),
                        field: stringify!($field),
                    };
                    add_references!($home, references, &arena, &self.$home.$field);
                })*
                if references.native_links == NativeLinks::Read {
                    self.native.add_holders(&mut references);
                }
                references
            }

            pub(crate) fn holder(
                &self,
                native_links: NativeLinks,
                arena: &Arena,
                id: &str,
                gone: &std::collections::BTreeSet<String>,
            ) -> Option<Holder> {
                let Arena::Home { home, field } = arena else {
                    return match native_links {
                        NativeLinks::Read => self.native.holder(arena, id, gone),
                        NativeLinks::Unread => None,
                    };
                };
                $(if *home == stringify!($home) && *field == stringify!($field) {
                    let names: Vec<(String, String)> = records(&self.$home.$field, id)
                        .iter()
                        .filter_map(|entity| {
                            Holder::named(native_links, arena, id, entity, |text| {
                                gone.get(text).map(String::as_str)
                            })
                        })
                        .flat_map(|holder| holder.names)
                        .collect();
                    return (!names.is_empty()).then(|| Holder {
                        arena: arena.clone(),
                        id: id.to_owned(),
                        names,
                    });
                })*
                None
            }
        }
    };
}

crate::document::every_arena_registry!(declare_references);

impl Native {
    pub(crate) fn hold_ids(&self, references: &mut References) {
        for record in self
            .0
            .values()
            .flat_map(|namespace| namespace.arenas.values().flatten())
        {
            references.hold(record.id());
        }
    }

    /// Adds the names each namespace record holds to `references`, other
    /// than the `unknowns` stubs, whose links are a set (§3.3).
    pub(crate) fn add_holders(&self, references: &mut References) {
        for (codec, namespace) in &self.0 {
            for (arena, records) in &namespace.arenas {
                if arena.as_str() == "unknowns" {
                    continue;
                }
                let arena = Arena::Native {
                    codec: codec.as_str().to_owned(),
                    arena: arena.as_str().to_owned(),
                };
                for record in records {
                    references.add(&arena, record.id(), record);
                }
            }
        }
    }
}
