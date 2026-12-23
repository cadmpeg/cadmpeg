// SPDX-License-Identifier: Apache-2.0
//! The body of a design walk, written as the patterns that destructure the
//! walked type.

/// Destructures `$value` as `Self` and walks, in written order, every name the
/// matched pattern binds; `_` skips a field. The patterns have no rest pattern
/// and the match has no wildcard arm, so a new field or variant does not
/// compile until a pattern names it.
///
/// `into` calls `name.walk(into)?` and yields `Ok(())`. A call such as
/// `walk_wire(owner, out)` calls that method on each name and yields `()`.
///
/// In the `into` form, `name => "operand"` names an operand that only a feature
/// marked `unstated` leaves out: it calls
/// `into.operand(name.as_ref(), "operand")?`.
macro_rules! walk_bound {
    (@name $call:tt, _) => {};
    (@name $call:tt, $skipped:ident _) => {};
    (@name [walk($into:ident)?], $name:ident => $operand:literal) => {
        $into.operand($name.as_ref(), $operand)?;
    };
    (@name [$method:ident ($($argument:ident),+) $($question:tt)?], $name:ident) => {
        $name.$method($($argument),+)$($question)?;
    };
    (@shape $value:ident, $call:tt, struct {
        $($field:ident $(: $skip:tt)? $(=> $operand:literal)?),* $(,)?
    }) => {
        let Self { $($field $(: $skip)?),* } = $value;
        $($crate::walk_bound::walk_bound!(@name $call, $field $($skip)? $(=> $operand)?);)*
    };
    (@shape $value:ident, $call:tt, enum {
        $($variant:ident $(($($item:tt),*))? $({
            $($field:ident $(: $skip:tt)? $(=> $operand:literal)?),* $(,)?
        })?),*
        $(,)?
    }) => {
        match $value {
            $(Self::$variant $(($($item),*))? $({ $($field $(: $skip)?),* })? => {
                $($($crate::walk_bound::walk_bound!(@name $call, $item);)*)?
                $($($crate::walk_bound::walk_bound!(
                    @name $call, $field $($skip)? $(=> $operand)?
                );)*)?
            })*
        }
    };
    ($value:ident, $into:ident, $($shape:tt)+) => {{
        $crate::walk_bound::walk_bound!(@shape $value, [walk($into)?], $($shape)+);
        Ok(())
    }};
    ($value:ident, $method:ident ($($argument:ident),+), $($shape:tt)+) => {{
        $crate::walk_bound::walk_bound!(@shape $value, [$method($($argument),+)], $($shape)+);
    }};
}
pub(crate) use walk_bound;
