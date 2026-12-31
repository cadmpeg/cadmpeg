// SPDX-License-Identifier: Apache-2.0
//! The two stored forms of a record from one list of fields.

/// Declares the owned form that a record is read from and the borrowed form
/// that it is written from. `field: Owned => Borrowed` gives a field a type in
/// each form.
macro_rules! wire_forms {
    (
        $(#[$owned_meta:meta])*
        $owned_vis:vis struct $owned:ident;
        $(#[$borrowed_meta:meta])*
        $borrowed_vis:vis struct $borrowed:ident<$life:lifetime>;
        {
            $(
                $(#[$field_meta:meta])*
                $field_vis:vis $field:ident: $owned_type:ty $(=> $borrowed_type:ty)?,
            )+
        }
    ) => {
        $(#[$owned_meta])*
        $owned_vis struct $owned {
            $($(#[$field_meta])* $field_vis $field: $owned_type,)+
        }

        $(#[$borrowed_meta])*
        $borrowed_vis struct $borrowed<$life> {
            $($(#[$field_meta])* $field_vis $field: $crate::wire_forms::borrowed_type!($owned_type $(, $borrowed_type)?),)+
        }
    };
}

macro_rules! borrowed_type {
    ($owned:ty) => {
        $owned
    };
    ($owned:ty, $borrowed:ty) => {
        $borrowed
    };
}

pub(crate) use {borrowed_type, wire_forms};
