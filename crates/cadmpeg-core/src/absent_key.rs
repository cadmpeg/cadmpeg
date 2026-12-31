// SPDX-License-Identifier: Apache-2.0
//! Absent-only reads for optional wire keys.
//!
//! An `Option<T>` field written with `skip_serializing_if = "Option::is_none"`
//! writes nothing for `None`, so absence is the one spelling the writer
//! produces. Serde's own `Option` read also admits `null`, which gives the same
//! state a second spelling. [`named_present`] closes that: the key, when
//! stated, states a value, and the refusal names the key it refuses.
//!
//! A field declares that reader through [`crate::named_optional_field!`], which is the
//! only path to the refusal: the visitor behind it is private, so a field
//! cannot refuse `null` without stating which key it is refusing.
//!
//! A field with no `skip_serializing_if` is the mirror case: the writer always
//! states the key, so `null` is its spelling of `None` and an absent key is no
//! spelling at all. [`nullable`] reads that key, and the reading declaration
//! states no `default`, so serde names the field when it is left out.

use serde::Deserialize;

fn present<'de, D, T>(deserializer: D, field: &str) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Visitor<'f, T>(std::marker::PhantomData<T>, &'f str);

    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visitor<'_, T> {
        type Value = Option<T>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a stated value, or the key left out")
        }

        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            self.visit_none()
        }

        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            let field = self.1;
            if crate::read_session::repair(crate::read_session::Repair::Spelling, &|| {
                format!("`{field}` states null for an omitted value")
            }) {
                return Ok(None);
            }
            Err(E::custom(
                "this key states a value or is left out; it does not state null",
            ))
        }

        fn visit_some<D: serde::Deserializer<'de>>(
            self,
            deserializer: D,
        ) -> Result<Self::Value, D::Error> {
            T::deserialize(deserializer).map(Some)
        }
    }

    deserializer.deserialize_option(Visitor(std::marker::PhantomData, field))
}

/// Read a stated optional key and name the field in whatever it refuses.
///
/// The refusal itself sees a value, never a key: serde hands a `deserialize_with`
/// function the field's value deserializer and nothing else. The key travels
/// as an argument instead, so the refusal states the instance it refuses. A
/// flattened reader is the case that settles the shape: serde buffers a
/// flattened field's keys into its own content map before the reader runs, so
/// no path a surrounding deserializer tracks reaches inside one.
///
/// # Errors
///
/// Returns the `null` refusal with the key name before it.
pub fn named_present<'de, D, T>(deserializer: D, field: &str) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    present(deserializer, field).map_err(|error| serde::de::Error::custom(named(field, &error)))
}

fn named(field: &str, error: &dyn std::fmt::Display) -> String {
    format!("{field}: {error}")
}

/// Deserialize a required field and prefix any refusal with `field`.
///
/// # Errors
///
/// Returns the inner type's refusal with the field name before it.
pub fn named_field<'de, D, T>(deserializer: D, field: &str) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map_err(|error| serde::de::Error::custom(named(field, &error)))
}

/// Deserialize `Raw` and admit it with `admit`, whose refusal is the refusal.
///
/// # Errors
///
/// Returns `Raw`'s refusal, or the one `admit` states.
pub fn deserialize_admitted<'de, D, Raw, T, R>(
    deserializer: D,
    admit: impl FnOnce(Raw) -> Result<T, R>,
) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    Raw: Deserialize<'de>,
    R: std::fmt::Display,
{
    admit_read(deserializer, Raw::deserialize, admit)
}

/// [`deserialize_admitted`] for a raw form that `read` reads.
///
/// # Errors
///
/// Returns `read`'s refusal, or the one `admit` states.
pub fn admit_read<'de, D, Raw, T, R>(
    deserializer: D,
    read: impl FnOnce(D) -> Result<Raw, D::Error>,
    admit: impl FnOnce(Raw) -> Result<T, R>,
) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    R: std::fmt::Display,
{
    admit(read(deserializer)?).map_err(serde::de::Error::custom)
}

/// Deserialize `Raw`, admit it with `admit`, and refuse with `message` when rejected.
///
/// # Errors
///
/// Returns `Raw`'s refusal, or `message` when `admit` returns `None`.
pub fn deserialize_validated<'de, D, Raw, T>(
    deserializer: D,
    admit: impl FnOnce(Raw) -> Option<T>,
    message: &str,
) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    Raw: Deserialize<'de>,
{
    deserialize_admitted(deserializer, |raw| admit(raw).ok_or(message))
}

/// Define a concrete `deserialize_with` function that forwards to
/// [`deserialize_validated`].
#[doc(hidden)]
#[macro_export]
macro_rules! validated_field {
    ($vis:vis $name:ident, $raw:ty => $value:ty, $admit:expr, $message:expr) => {
        $vis fn $name<'de, D: ::serde::Deserializer<'de>>(
            deserializer: D,
        ) -> ::core::result::Result<$value, D::Error> {
            $crate::absent_key::deserialize_validated::<D, $raw, $value>(
                deserializer,
                $admit,
                $message,
            )
        }
    };
}

/// Define the named reader one optional key is declared with.
///
/// The expansion is the concrete function serde's field-deserializer path
/// requires, forwarding to [`named_present`] with the key it names. A field
/// whose type mentions its container's type parameters names them after the
/// reader: `named_optional_field!(deserialize_side<S>, Support<S>, "side")`. A
/// file that declares its keys in a child module states the visibility the
/// parent needs: `named_optional_field!(pub(super) deserialize_side, S, "side")`.
/// A field whose own type's reader admits more than its wire form, such as a
/// `BTreeSet` that merges a repeated member, reads through a wire type that
/// refuses it and converts with `Into`:
/// `named_optional_field!(deserialize_axes, Distinct<Axis> as BTreeSet<Axis>, "axes")`.
///
/// ```
/// cadmpeg_core::named_optional_field!(deserialize_label, String, "label");
///
/// #[derive(Debug, serde::Deserialize)]
/// struct Wire {
///     #[serde(default, deserialize_with = "deserialize_label")]
///     label: Option<String>,
/// }
///
/// let refusal = serde_json::from_str::<Wire>(r#"{"label": null}"#).unwrap_err();
/// assert!(refusal.to_string().starts_with("label: this key states a value"));
/// ```
#[doc(hidden)]
#[macro_export]
macro_rules! named_optional_field {
    ($vis:vis $name:ident, $value:ty, $field:literal) => {
        $vis fn $name<'de, D: ::serde::Deserializer<'de>>(
            deserializer: D,
        ) -> ::core::result::Result<::core::option::Option<$value>, D::Error> {
            $crate::absent_key::named_present(deserializer, $field)
        }
    };
    ($vis:vis $name:ident<$($parameter:ident),+ $(,)?>, $value:ty, $field:literal) => {
        $vis fn $name<'de, D, $($parameter),+>(
            deserializer: D,
        ) -> ::core::result::Result<::core::option::Option<$value>, D::Error>
        where
            D: ::serde::Deserializer<'de>,
            $value: ::serde::Deserialize<'de>,
        {
            $crate::absent_key::named_present(deserializer, $field)
        }
    };
    ($vis:vis $name:ident, $wire:ty as $value:ty, $field:literal) => {
        $vis fn $name<'de, D: ::serde::Deserializer<'de>>(
            deserializer: D,
        ) -> ::core::result::Result<::core::option::Option<$value>, D::Error> {
            $crate::absent_key::named_present::<D, $wire>(deserializer, $field)
                .map(|value| value.map(::core::convert::Into::into))
        }
    };
}

/// Read a required optional key whose writer spells `None` as `null`.
///
/// A field with no `skip_serializing_if` writes the key for every value, so
/// `null` is that key's own spelling of `None`. The reading declaration states
/// no `default`, so an absent key is a missing field named in the error and
/// `null` is the one spelling of `None`.
///
/// The helper exists so every optional key on a read type states which
/// spelling its writer produces: [`named_present`] where the writer omits the key,
/// this where the writer always states it. A field that states neither is an
/// undeclared key, and the wire-crate census names it.
///
/// # Errors
///
/// Returns the inner type's own error.
pub fn nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    #[derive(Debug, serde::Deserialize)]
    struct Holder {
        #[serde(default, deserialize_with = "deserialize_note")]
        note: Option<u32>,
    }

    crate::named_optional_field!(deserialize_note, u32, "note");

    #[test]
    fn null_is_refused_and_a_read_session_reads_it_as_left_out() {
        let error = serde_json::from_str::<Holder>(r#"{"note":null}"#).expect_err("null");
        assert!(
            error.to_string().contains("note: this key states a value"),
            "{error}"
        );
        let (read, repairs) =
            crate::read_session::run(|| serde_json::from_str::<Holder>(r#"{"note":null}"#));
        assert_eq!(read.expect("a session reads null").note, None);
        assert_eq!(repairs.len(), 1);
        assert!(repairs[0].what.contains("`note`"), "{repairs:?}");
    }

    #[test]
    fn named_field_and_validated_report_their_keys() {
        #[derive(Debug, PartialEq, serde::Deserialize)]
        struct Required {
            #[serde(deserialize_with = "deserialize_count")]
            count: std::num::NonZeroU32,
        }
        crate::validated_field!(
            deserialize_count,
            u32 => std::num::NonZeroU32,
            std::num::NonZeroU32::new,
            "count must be nonzero"
        );
        assert_eq!(
            serde_json::from_str::<Required>(r#"{"count":3}"#)
                .unwrap()
                .count
                .get(),
            3
        );
        let err = serde_json::from_str::<Required>(r#"{"count":0}"#).unwrap_err();
        assert!(err.to_string().contains("count must be nonzero"), "{err}");

        let err =
            super::named_field::<_, u32>(serde_json::Value::String("bad".into()), "operation")
                .unwrap_err();
        assert!(err.to_string().starts_with("operation: "), "{err}");
    }
}
