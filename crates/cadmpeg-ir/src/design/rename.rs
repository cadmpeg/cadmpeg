// SPDX-License-Identifier: Apache-2.0
//! New identities for the records of a design that is being built.

use crate::design::feature::Feature;
use crate::design::ops::sketch::{Planar, Sketch, SketchConstraint, SketchEntity};
use crate::ids::{Identity, IdentityError};
use crate::nodes::{Named, Nodes, Visit};

/// A design record whose typed identities can be replaced.
pub trait RenameIdentities {
    /// Replaces each typed identity that the record holds and `new` gives
    /// another for. Names and other texts of the source stay.
    ///
    /// # Errors
    ///
    /// [`IdentityError`] where `new` gives a text that is not an identity.
    fn rename_identities(
        &mut self,
        new: &dyn Fn(&str) -> Option<String>,
    ) -> Result<(), IdentityError>;
}

struct Rename<'a> {
    new: &'a dyn Fn(&str) -> Option<String>,
    refused: Option<String>,
}

impl Visit for Rename<'_> {
    const KEYS: bool = true;

    fn identity(&mut self, identity: &mut dyn Named) {
        if let Some(new) = (self.new)(identity.text()) {
            if !identity.rename(new.clone()) {
                self.refused = Some(new);
            }
        }
    }
}

/// Replaces each typed identity that `record` holds and `new` gives another
/// for.
pub(crate) fn rename_identities<T: Nodes + ?Sized>(
    record: &mut T,
    new: &dyn Fn(&str) -> Option<String>,
) -> Result<(), IdentityError> {
    let mut rename = Rename { new, refused: None };
    record.nodes(&mut rename);
    match rename.refused {
        Some(text) => Identity::new(text).map(drop),
        None => Ok(()),
    }
}

macro_rules! rename {
    ($($record:ty),* $(,)?) => {
        $(
            impl RenameIdentities for $record {
                fn rename_identities(
                    &mut self,
                    new: &dyn Fn(&str) -> Option<String>,
                ) -> Result<(), IdentityError> {
                    rename_identities(self, new)
                }
            }
        )*
    };
}

rename!(
    Feature,
    Sketch,
    SketchEntity<Planar>,
    SketchConstraint<Planar>,
);
