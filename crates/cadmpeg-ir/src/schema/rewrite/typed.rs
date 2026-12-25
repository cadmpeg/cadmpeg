// SPDX-License-Identifier: Apache-2.0
//! Typed identity replacement under the caller's decode policy.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;

use crate::index::FastBuildHasher;

mod cache;
pub mod native_fields;

pub use cache::TextReplacements;

/// Rewrite owned fields without projecting or reconstructing a serde value.
pub trait RewriteIdentities: Sized {
    /// False only when identity and text replacement cannot change this value.
    const HAS_IDENTITY_FIELDS: bool = true;

    /// Rewrite identity markers in an existing native wire value.
    /// Owners without a declared native wire layout refuse this operation.
    fn rewrite_native_value(
        _ctx: &DecodeContext<'_>,
        _value: &mut serde_json::Value,
        _map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        Err(CodecError::malformed(
            "typed owner has no native identity layout",
        ))
    }

    /// Visit borrowed typed references without projecting a value tree.
    /// Scalar owners expose no references. Each record and enum level of
    /// the walk charges one level of nesting depth; containers (options,
    /// sequences, arrays, maps, boxes, tuples) charge none, since a type
    /// can contain itself only through a record or an enum.
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError>;

    /// Visit borrowed state-local member identities: the historical bodies,
    /// faces, edges, and vertices that `visit_identity_references` leaves out.
    /// Owners without such members expose none.
    fn visit_local_members(
        &self,
        _ctx: &DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        Ok(())
    }

    /// Return the rewritten value or the original resource refusal.
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError>;
}

/// The caller's identity mapping. A trait object, so that all callers share
/// one instance of the typed rewrite walk.
type MapFn<'ctx> = dyn FnMut(&str) -> Result<String, CodecError> + 'ctx;

/// A validated prefix insertion that is injective on identities starting with
/// `format_prefix`.
struct BijectivePrefix {
    format_prefix: String,
    target_prefix: String,
}

impl BijectivePrefix {
    fn new(format_prefix: &str, inserted_prefix: &str) -> Option<Self> {
        let codec_id = format_prefix.strip_suffix(':')?;
        if codec_id.is_empty()
            || !codec_id
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9'))
        {
            return None;
        }
        if inserted_prefix.is_empty()
            || inserted_prefix
                .chars()
                .any(|c| c == ':' || c == '#' || c.is_whitespace())
        {
            return None;
        }
        let mut target_prefix = String::with_capacity(format_prefix.len() + inserted_prefix.len());
        target_prefix.push_str(format_prefix);
        target_prefix.push_str(inserted_prefix);
        Some(Self {
            format_prefix: format_prefix.to_owned(),
            target_prefix,
        })
    }

    fn apply(&self, source: &str) -> Option<String> {
        let suffix = source.strip_prefix(&self.format_prefix)?;
        let mut out = String::with_capacity(self.target_prefix.len() + suffix.len());
        out.push_str(&self.target_prefix);
        out.push_str(suffix);
        Some(out)
    }

    fn apply_identity(&self, source: &crate::ids::Identity) -> Option<crate::ids::Identity> {
        let suffix = source.as_str().strip_prefix(&self.format_prefix)?;
        Some(crate::ids::Identity::join_admitted(
            &self.target_prefix,
            suffix,
        ))
    }
}

/// A mapping whose form makes it injective, so that it needs no collision
/// tables.
enum Bijection {
    /// Inserts text after the format of each identity of one format.
    Prefix(BijectivePrefix),
    /// Appends one tail to the key of every identity.
    KeyTail(crate::ids::IdentityKeyTail),
}

impl Bijection {
    fn apply(&self, source: &str) -> Option<String> {
        match self {
            Self::Prefix(prefix) => prefix.apply(source),
            Self::KeyTail(tail) => Some([source, tail.as_str()].concat()),
        }
    }

    fn apply_identity(&self, source: &crate::ids::Identity) -> Option<crate::ids::Identity> {
        match self {
            Self::Prefix(prefix) => prefix.apply_identity(source),
            Self::KeyTail(tail) => Some(source.clone().with_key_tail(tail)),
        }
    }
}

/// One injective identity mapping and its cache.
pub struct IdentityMap<'ctx> {
    map: Box<MapFn<'ctx>>,
    bijective: Option<Bijection>,
    bijective_cache: HashMap<usize, (crate::ids::Identity, crate::ids::Identity), FastBuildHasher>,
    text_index: Option<&'ctx TextReplacements<'ctx>>,
    targets: HashMap<String, crate::ids::Identity, FastBuildHasher>,
    occupied: HashSet<crate::ids::Identity, FastBuildHasher>,
    refused: Option<String>,
    resource_refusal: Option<ResourceLimit>,
}

/// The injective replacements of one [`IdentityMap`] that refused nothing.
pub struct IdentityReplacements(HashMap<String, crate::ids::Identity, FastBuildHasher>);

impl<'ctx> IdentityMap<'ctx> {
    /// Create the identity cache.
    pub fn new(map: impl FnMut(&str) -> Result<String, CodecError> + 'ctx) -> Self {
        Self::with_bijection(None, map)
    }

    /// Create an identity map that appends `tail` to the key of every
    /// identity, without per-identity collision tables.
    #[must_use]
    pub fn key_tail(tail: &crate::ids::IdentityKeyTail) -> Self {
        Self::with_bijection(Some(Bijection::KeyTail(tail.clone())), |source| {
            Ok(source.to_owned())
        })
    }

    fn with_bijection(
        bijective: Option<Bijection>,
        map: impl FnMut(&str) -> Result<String, CodecError> + 'ctx,
    ) -> Self {
        Self {
            map: Box::new(map),
            bijective,
            bijective_cache: HashMap::default(),
            text_index: None,
            targets: HashMap::default(),
            occupied: HashSet::default(),
            refused: None,
            resource_refusal: None,
        }
    }

    /// Create an identity map that inserts `inserted_prefix` immediately after
    /// `format_prefix` without per-identity collision tables when the mapping
    /// is guaranteed injective. Sources that do not start with `format_prefix`
    /// fall back to `fallback` and the checked tables.
    ///
    /// Returns `None` if `format_prefix` is not `<codec_id>:` or
    /// `inserted_prefix` is empty or contains `:`, `#`, or whitespace.
    #[must_use]
    pub fn bijective_prefix(
        format_prefix: &str,
        inserted_prefix: &str,
        fallback: impl FnMut(&str) -> Result<String, CodecError> + 'ctx,
    ) -> Option<Self> {
        let prefix = BijectivePrefix::new(format_prefix, inserted_prefix)?;
        Some(Self::with_bijection(
            Some(Bijection::Prefix(prefix)),
            fallback,
        ))
    }

    /// Also rewrite ordinary text that exactly names an owned source identity.
    /// Source keys must expose unique text in byte order.
    #[must_use]
    pub fn with_text_replacements(mut self, replacements: &'ctx TextReplacements<'ctx>) -> Self {
        self.text_index = Some(replacements);
        self
    }

    fn text(&mut self, source: String) -> Result<String, CodecError> {
        if let Some(limit) = self.resource_refusal {
            return Err(CodecError::ResourceLimit(limit));
        }
        let Some(index) = &self.text_index else {
            return Ok(source);
        };
        Ok(index.get(&source).map_or(source, str::to_owned))
    }

    fn refuse<T>(&mut self, message: std::fmt::Arguments<'_>) -> Result<T, CodecError> {
        let message = std::fmt::format(message);
        self.refused = Some(message.clone());
        Err(CodecError::Malformed(message))
    }

    /// Return any mapping refusal that an enclosing field walk intercepted.
    pub fn finish(&self) -> Result<(), CodecError> {
        if let Some(limit) = self.resource_refusal {
            return Err(CodecError::ResourceLimit(limit));
        }

        match &self.refused {
            Some(message) => Err(CodecError::Malformed(message.to_owned())),
            None => Ok(()),
        }
    }

    /// Rewrite a validated `<format>:<scope>` namespace prefix using the
    /// bijective prefix rule without materializing a full record identity.
    ///
    /// Returns `None` when this map has no bijective prefix rule, has already
    /// recorded a resource refusal, or `namespace` does not start with the
    /// rule's format prefix.
    #[must_use]
    pub fn rewrite_namespace_prefix(&self, namespace: &str) -> Option<String> {
        if self.resource_refusal.is_some() {
            return None;
        }
        self.bijective.as_ref()?.apply(namespace)
    }

    /// Replace an identity once and refuse invalid or colliding targets.
    pub fn identity(&mut self, source: &str) -> Result<String, CodecError> {
        if let Some(limit) = self.resource_refusal {
            return Err(CodecError::ResourceLimit(limit));
        }
        if let Some(bijective) = &self.bijective {
            if let Some(target) = bijective.apply(source) {
                if crate::ids::is_valid_identity(&target) {
                    return Ok(target);
                }
                return self.refuse(format_args!(
                    "identity {source} rewrites to invalid identity {target:?}"
                ));
            }
        }
        self.identity_value(source)
            .map(|target| target.as_str().to_owned())
    }

    pub(crate) fn identity_value(
        &mut self,
        source: &str,
    ) -> Result<crate::ids::Identity, CodecError> {
        let result = self.replace_identity(source);
        if let Err(CodecError::ResourceLimit(limit)) = &result {
            if self.resource_refusal.is_none() {
                self.resource_refusal = Some(*limit);
            }
        }
        result
    }

    /// The replacements this cache made, or `None` where it refused.
    pub fn into_replacements(self) -> Option<IdentityReplacements> {
        (self.refused.is_none() && self.resource_refusal.is_none())
            .then_some(IdentityReplacements(self.targets))
    }

    /// Add `other`, made by the same mapping, to this cache. Returns false,
    /// changing nothing, where a target of `other` is the target of another
    /// source in this cache.
    pub fn merge(&mut self, other: IdentityReplacements) -> bool {
        let collides =
            other
                .0
                .iter()
                .any(|(source, target)| match self.targets.get(source.as_str()) {
                    Some(known) => known != target,
                    None => self.occupied.contains(target),
                });
        if collides {
            return false;
        }
        for (source, target) in other.0 {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.targets.entry(source) {
                self.occupied.insert(target.clone());
                entry.insert(target);
            }
        }
        true
    }

    fn rewrite_known_identity(
        &mut self,
        source: &crate::ids::Identity,
    ) -> Result<crate::ids::Identity, CodecError> {
        if let Some(limit) = self.resource_refusal {
            return Err(CodecError::ResourceLimit(limit));
        }
        if let Some(bijective) = &self.bijective {
            let key = std::ptr::from_ref(source.as_str()).addr();
            if let Some(entry) = self.bijective_cache.get(&key) {
                return Ok(entry.1.clone());
            }
            if let Some(target) = bijective.apply_identity(source) {
                self.bijective_cache
                    .insert(key, (source.clone(), target.clone()));
                return Ok(target);
            }
        }
        self.identity_value(source.as_str())
    }

    fn replace_identity(&mut self, source: &str) -> Result<crate::ids::Identity, CodecError> {
        if let Some(limit) = self.resource_refusal {
            return Err(CodecError::ResourceLimit(limit));
        }
        if let Some(bijective) = &self.bijective {
            if let Some(target) = bijective.apply(source) {
                return match crate::ids::Identity::admit_text(target) {
                    Ok(target) => Ok(target),
                    Err(target) => self.refuse(format_args!(
                        "identity {source} rewrites to invalid identity {target:?}"
                    )),
                };
            }
        }
        if let Some(target) = self.targets.get(source) {
            return Ok(target.clone());
        }
        let target = (self.map)(source)?;
        let target = match crate::ids::Identity::admit_text(target) {
            Ok(target) => target,
            Err(target) => {
                return self.refuse(format_args!(
                    "identity {source} rewrites to invalid identity {target:?}"
                ))
            }
        };
        if !self.occupied.insert(target.clone()) {
            return self.refuse(format_args!(
                "identity {source} collides at rewritten identity {target}"
            ));
        }
        self.targets.insert(source.to_owned(), target.clone());
        Ok(target)
    }
}

impl RewriteIdentities for crate::ids::Identity {
    fn rewrite_native_value(
        ctx: &DecodeContext<'_>,
        value: &mut serde_json::Value,
        map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("rewrite native identity")?;

        let serde_json::Value::String(source) = value else {
            return Err(CodecError::malformed("native identity must be text"));
        };
        *source = map.identity(source)?;
        Ok(())
    }

    fn visit_identity_references(
        &self,
        _ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        visitor(self.as_str())
    }
    fn rewrite_identities(
        self,
        _ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        map.rewrite_known_identity(&self)
    }
}

macro_rules! rewrite_scalars {
    ($($type:ty),* $(,)?) => {$(
        impl RewriteIdentities for $type {
            const HAS_IDENTITY_FIELDS: bool = false;
    fn rewrite_native_value(_ctx: &DecodeContext<'_>, _value: &mut serde_json::Value, _map: &mut IdentityMap<'_>) -> Result<(), CodecError> {
        Ok(())
    }

            fn visit_identity_references(&self, _ctx: &DecodeContext<'_>, _visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>) -> Result<(), CodecError> {
                Ok(())
            }
            fn rewrite_identities(self, _ctx: &DecodeContext<'_>, _map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
                Ok(self)
            }
        }
    )*};
}
rewrite_scalars!(
    bool,
    char,
    u8,
    u16,
    u32,
    u64,
    usize,
    i8,
    i16,
    i32,
    i64,
    isize,
    f32,
    f64,
    ()
);

impl RewriteIdentities for String {
    fn rewrite_native_value(
        _ctx: &DecodeContext<'_>,
        _value: &mut serde_json::Value,
        _map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        Ok(())
    }

    fn visit_identity_references(
        &self,
        _ctx: &DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        Ok(())
    }
    fn rewrite_identities(
        self,
        _ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        map.text(self)
    }
}

impl<T: RewriteIdentities> RewriteIdentities for Option<T> {
    const HAS_IDENTITY_FIELDS: bool = T::HAS_IDENTITY_FIELDS;
    fn rewrite_native_value(
        ctx: &DecodeContext<'_>,
        value: &mut serde_json::Value,
        map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("walk native identity collection")?;

        if !value.is_null() {
            T::rewrite_native_value(ctx, value, map)?;
        }
        Ok(())
    }

    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        if let Some(value) = self {
            value.visit_identity_references(ctx, visitor)?;
        }
        Ok(())
    }
    fn visit_local_members(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        if let Some(value) = self {
            value.visit_local_members(ctx, visitor)?;
        }
        Ok(())
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("identity rewrite option")?;

        self.map(|value| value.rewrite_identities(ctx, map))
            .transpose()
    }
}

impl<T: RewriteIdentities> RewriteIdentities for Vec<T> {
    const HAS_IDENTITY_FIELDS: bool = T::HAS_IDENTITY_FIELDS;
    fn rewrite_native_value(
        ctx: &DecodeContext<'_>,
        value: &mut serde_json::Value,
        map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("walk native identity collection")?;

        if let serde_json::Value::Array(values) = value {
            for value in values {
                T::rewrite_native_value(ctx, value, map)?;
            }
        }
        Ok(())
    }

    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self {
            value.visit_identity_references(ctx, visitor)?;
        }
        Ok(())
    }
    fn visit_local_members(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self {
            value.visit_local_members(ctx, visitor)?;
        }
        Ok(())
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        if !T::HAS_IDENTITY_FIELDS {
            return Ok(self);
        }
        let _depth = ctx.enter_nested("identity rewrite sequence")?;

        // The consuming, same-type map keeps Vec's allocation through the
        // standard library's in-place collection path, including fallible walks.
        self.into_iter()
            .map(|value| value.rewrite_identities(ctx, map))
            .collect()
    }
}

impl<T: RewriteIdentities, const N: usize> RewriteIdentities for [T; N] {
    const HAS_IDENTITY_FIELDS: bool = T::HAS_IDENTITY_FIELDS;
    fn rewrite_native_value(
        ctx: &DecodeContext<'_>,
        value: &mut serde_json::Value,
        map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        Vec::<T>::rewrite_native_value(ctx, value, map)
    }

    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self {
            value.visit_identity_references(ctx, visitor)?;
        }
        Ok(())
    }
    fn visit_local_members(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self {
            value.visit_local_members(ctx, visitor)?;
        }
        Ok(())
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("identity rewrite array")?;
        let mut values = Vec::new();
        for value in self {
            values.push(value.rewrite_identities(ctx, map)?);
        }

        values
            .try_into()
            .map_err(|_| CodecError::malformed("identity rewrite changed array length"))
    }
}

impl<K: RewriteIdentities + Ord, V: RewriteIdentities> RewriteIdentities for BTreeMap<K, V> {
    const HAS_IDENTITY_FIELDS: bool = K::HAS_IDENTITY_FIELDS || V::HAS_IDENTITY_FIELDS;
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for (key, value) in self {
            key.visit_identity_references(ctx, visitor)?;
            value.visit_identity_references(ctx, visitor)?;
        }
        Ok(())
    }
    fn visit_local_members(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for (key, value) in self {
            key.visit_local_members(ctx, visitor)?;
            value.visit_local_members(ctx, visitor)?;
        }
        Ok(())
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("identity rewrite map")?;
        let mut rewritten = Self::new();
        for (key, value) in self {
            let key = key.rewrite_identities(ctx, map)?;
            let value = value.rewrite_identities(ctx, map)?;
            rewritten.insert(key, value);
        }
        Ok(rewritten)
    }
}

#[cfg(test)]
mod tests;

impl RewriteIdentities for cadmpeg_core::text::NonBlankString {
    fn rewrite_native_value(
        _ctx: &DecodeContext<'_>,
        _value: &mut serde_json::Value,
        _map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        Ok(())
    }

    fn visit_identity_references(
        &self,
        _ctx: &DecodeContext<'_>,
        _visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        Ok(())
    }
    fn rewrite_identities(
        self,
        _ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let text = map.text(self.into_string())?;

        Self::new(text).ok_or_else(|| CodecError::malformed("rewritten text must be nonblank"))
    }
}
rewrite_scalars!(std::num::NonZeroI64, std::num::NonZeroU32);

impl<T: RewriteIdentities> RewriteIdentities for Box<T> {
    const HAS_IDENTITY_FIELDS: bool = T::HAS_IDENTITY_FIELDS;
    fn rewrite_native_value(
        ctx: &DecodeContext<'_>,
        value: &mut serde_json::Value,
        map: &mut IdentityMap<'_>,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("walk native identity collection")?;

        T::rewrite_native_value(ctx, value, map)?;
        Ok(())
    }

    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.as_ref().visit_identity_references(ctx, visitor)?;
        Ok(())
    }
    fn visit_local_members(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.as_ref().visit_local_members(ctx, visitor)?;
        Ok(())
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("identity rewrite box")?;

        Ok(Box::new((*self).rewrite_identities(ctx, map)?))
    }
}

macro_rules! rewrite_tuple {
    ($($type:ident: $field:ident),*) => {
        impl<$($type: RewriteIdentities),*> RewriteIdentities for ($($type,)*) {
            const HAS_IDENTITY_FIELDS: bool = false $(|| $type::HAS_IDENTITY_FIELDS)*;
            fn visit_identity_references(&self, ctx: &DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>) -> Result<(), CodecError> {
                let ($($field,)*) = self;
                $($field.visit_identity_references(ctx, visitor)?;)*
                Ok(())
            }
            fn visit_local_members(&self, ctx: &DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>) -> Result<(), CodecError> {
                let ($($field,)*) = self;
                $($field.visit_local_members(ctx, visitor)?;)*
                Ok(())
            }
            fn rewrite_identities(self, ctx: &DecodeContext<'_>, map: &mut IdentityMap<'_>) -> Result<Self, CodecError> {
                let _depth = ctx.enter_nested("identity rewrite tuple")?;
                let ($($field,)*) = self;
                Ok(($($field.rewrite_identities(ctx, map)?,)*))
            }
        }
    };
}
rewrite_tuple!(A: first, B: second);
rewrite_tuple!(A: first, B: second, C: third);
