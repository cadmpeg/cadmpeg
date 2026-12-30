// SPDX-License-Identifier: Apache-2.0
//! The component key of an id (CADIR §2.2).
//!
//! The scope of an id read from a component file is `<key>@<scope>`, where
//! `<key>` is the key of the `File` definition of that file. An id of the root
//! file has no `@` in its scope. A stream name that starts with
//! `<format>:<scope>` has the same form.

use super::{IdentityError, IdentityNamespace};

/// The component key of `id`; `None` for an id of the root file.
#[must_use]
pub fn key(id: &str) -> Option<&str> {
    let scope = id.split(':').nth(1)?;
    scope.split_once('@').map(|(key, _)| key)
}

/// `scope` in the component file with the key `key`.
#[must_use]
pub fn scope(key: &str, scope: &str) -> String {
    [key, "@", scope].concat()
}

/// `id` with `key` before its scope; `None` for text without a scope.
#[must_use]
pub fn qualify(id: &str, key: &str) -> Option<String> {
    let (format, rest) = id.split_once(':')?;
    Some([format, ":", key, "@", rest].concat())
}

/// `namespace` in the component file with the key `key`.
///
/// # Errors
///
/// The refusal of a key that an id cannot hold.
pub fn qualify_namespace(
    namespace: &IdentityNamespace,
    key: &str,
) -> Result<IdentityNamespace, IdentityError> {
    IdentityNamespace::new(
        namespace.format(),
        scope(key, namespace.scope()),
        namespace.kind(),
    )
}

/// The component key of `id`, and `id` as its own file states it.
#[must_use]
pub fn split(id: &str) -> (Option<&str>, std::borrow::Cow<'_, str>) {
    let Some(key) = key(id) else {
        return (None, id.into());
    };
    let Some((format, rest)) = id.split_once(':') else {
        return (None, id.into());
    };
    let Some(scope_rest) = rest
        .strip_prefix(key)
        .and_then(|tail| tail.strip_prefix('@'))
    else {
        return (None, id.into());
    };
    (Some(key), [format, ":", scope_rest].concat().into())
}

/// Whether `key` can stand before a scope: it holds text, and none of the
/// characters that end a part of an id.
#[must_use]
pub fn is_key(key: &str) -> bool {
    !key.is_empty() && !key.contains(|c: char| matches!(c, ':' | '@' | '#') || c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::{is_key, key, qualify, qualify_namespace, split};

    #[test]
    fn a_component_key_goes_in_before_the_scope_and_comes_out_again() {
        let alone = "f3d:design:sketch#a@b";
        assert_eq!(key(alone), None);
        assert_eq!(split(alone), (None, alone.into()));
        let member = qualify(alone, "wheel/hub").unwrap();
        assert_eq!(member, "f3d:wheel/hub@design:sketch#a@b");
        assert_eq!(split(&member), (Some("wheel/hub"), alone.into()));
        assert_eq!(key("f3d:wheel@stream"), Some("wheel"));
        assert_eq!(qualify("text", "wheel"), None);
        let namespace = crate::identity_namespace!("f3d", "design", "sketch");
        let qualified = qualify_namespace(&namespace, "wheel").unwrap();
        assert_eq!(qualified.scope(), "wheel@design");
        assert!(is_key("wheel/hub"));
        assert!(["", "a:b", "a@b", "a#b", "a b"]
            .iter()
            .all(|key| !is_key(key)));
    }
}
