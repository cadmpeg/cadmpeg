// SPDX-License-Identifier: Apache-2.0
//! The body of a design walk, written as the patterns that destructure the
//! walked type.

/// Destructures `$value` as `Self` and walks, in written order, every name the
/// matched pattern binds; `_` skips a field. The patterns have no rest pattern
/// and the match has no wildcard arm, so a new field or variant does not
/// compile until a pattern names it.
macro_rules! walk_bound {
    (@name $into:ident, _) => {};
    (@name $into:ident, $skipped:ident _) => {};
    (@name $into:ident, $name:ident) => {
        $name.walk($into)?;
    };
    ($value:ident, $into:ident, struct { $($field:ident $(: $skip:tt)?),* $(,)? }) => {{
        let Self { $($field $(: $skip)?),* } = $value;
        $($crate::walk_bound::walk_bound!(@name $into, $field $($skip)?);)*
        Ok(())
    }};
    ($value:ident, $into:ident, enum {
        $($variant:ident $(($($item:tt),*))? $({ $($field:ident $(: $skip:tt)?),* $(,)? })?),*
        $(,)?
    }) => {
        match $value {
            $(Self::$variant $(($($item),*))? $({ $($field $(: $skip)?),* })? => {
                $($($crate::walk_bound::walk_bound!(@name $into, $item);)*)?
                $($($crate::walk_bound::walk_bound!(@name $into, $field $($skip)?);)*)?
                Ok(())
            })*
        }
    };
}
pub(crate) use walk_bound;
