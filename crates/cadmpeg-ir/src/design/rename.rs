// SPDX-License-Identifier: Apache-2.0
//! New identities for the records of a design that is being built.

use crate::design::feature::Feature;
use crate::design::ops::sketch::{Planar, Sketch, SketchConstraint, SketchEntity};
use crate::ids::IdentityError;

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

macro_rules! rename {
    ($($record:ty),* $(,)?) => {
        $(
            impl RenameIdentities for $record {
                fn rename_identities(
                    &mut self,
                    new: &dyn Fn(&str) -> Option<String>,
                ) -> Result<(), IdentityError> {
                    crate::nodes::rename_identities(self, new)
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
