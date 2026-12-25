// SPDX-License-Identifier: Apache-2.0
//! Identity of the format that owns entity IDs decoded from an ASM stream.

use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::ids::{Identity, IdentityComponent, IdentityKey, IdentityNamespace};
use std::cell::RefCell;

thread_local! {
    static ACTIVE_BREP_SCOPE: RefCell<Option<IdentityComponent>> = const { RefCell::new(None) };
}

/// Whether `namespace` forms a valid `brep/<namespace>/brep` identity scope.
#[must_use]
pub fn is_valid_brep_namespace(namespace: &str) -> bool {
    IdentityComponent::try_new(format!("brep/{namespace}/brep")).is_ok()
}

/// Run `f` with ASM BREP identities minted directly under
/// `<format>:brep/<namespace>/brep:<kind>#<key>`.
pub fn with_brep_namespace<R>(namespace: Option<&str>, f: impl FnOnce() -> R) -> R {
    struct Guard(Option<IdentityComponent>);
    impl Drop for Guard {
        fn drop(&mut self) {
            ACTIVE_BREP_SCOPE.with(|slot| {
                slot.replace(self.0.take());
            });
        }
    }
    let Some(scope) =
        namespace.and_then(|ns| IdentityComponent::try_new(format!("brep/{ns}/brep")).ok())
    else {
        return f();
    };
    let prev = ACTIVE_BREP_SCOPE.with(|slot| slot.replace(Some(scope)));
    let _guard = Guard(prev);
    f()
}

pub(crate) fn active_brep_scope() -> Option<IdentityComponent> {
    ACTIVE_BREP_SCOPE.with(|slot| slot.borrow().clone())
}

/// A validated static format component of an ASM entity identity.
///
/// ASM callers use format literals owned by the codec. Keeping the proof in
/// this private-field wrapper prevents an arbitrary string from entering the
/// identity namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdFormat {
    format: FormatId,
}

impl IdFormat {
    /// Parse a format literal that is a codec id, returning `None` otherwise.
    #[must_use]
    pub const fn parse_static(value: &'static str) -> Option<Self> {
        match FormatId::parse_static(value) {
            Some(format) => Some(Self { format }),
            None => None,
        }
    }

    /// Construct the namespace used by BREP identities.
    #[must_use]
    #[inline]
    pub(crate) fn brep_namespace(self, kind: &IdentityComponent) -> IdentityNamespace {
        ACTIVE_BREP_SCOPE.with(|slot| {
            let borrowed = slot.borrow();
            if let Some(scope) = borrowed.as_ref() {
                IdentityNamespace::from_components(self.format, scope, kind)
            } else {
                let scope = cadmpeg_ir::identity_component!("brep");
                IdentityNamespace::from_components(self.format, &scope, kind)
            }
        })
    }

    /// Construct the entity namespace with an optional explicit blob qualifier.
    #[must_use]
    pub(crate) fn qualified_brep_namespace(
        self,
        namespace: Option<&str>,
        kind: &IdentityComponent,
    ) -> IdentityNamespace {
        if let Some(scope) =
            namespace.and_then(|ns| IdentityComponent::try_new(format!("brep/{ns}/brep")).ok())
        {
            return IdentityNamespace::from_components(self.format, &scope, kind);
        }
        self.brep_namespace(kind)
    }

    /// Compose an identity under a static BREP namespace.
    #[must_use]
    #[inline]
    pub(crate) fn brep_identity(
        self,
        kind: &IdentityComponent,
        key: impl Into<IdentityKey>,
    ) -> Identity {
        Identity::compose(&self.brep_namespace(kind), key)
    }

    /// Compose an identity whose kind came from a source record.
    pub(crate) fn try_brep_identity(
        self,
        kind: &IdentityComponent,
        record_index: usize,
    ) -> Result<Identity, cadmpeg_core::CodecError> {
        let text = match active_brep_scope() {
            Some(scope) => format!(
                "{}:{}:{}#{record_index}",
                self.format,
                scope.as_str(),
                kind.as_str()
            ),
            None => format!("{}:brep:{}#{record_index}", self.format, kind.as_str()),
        };
        Identity::new(text).map_err(cadmpeg_core::CodecError::malformed)
    }
}

impl std::fmt::Display for IdFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.format.as_str())
    }
}

/// Admit an ASM format literal at compile time.
///
/// The literal is checked while the expansion's `const` proof is evaluated;
/// runtime text must enter through a typed source admission path instead of
/// pretending to be a static format.
#[macro_export]
macro_rules! asm_format {
    ($value:literal) => {{
        const STATIC_FORMAT: $crate::ids::IdFormat =
            match $crate::ids::IdFormat::parse_static($value) {
                Some(format) => format,
                None => panic!("an ASM format id is a codec id"),
            };
        STATIC_FORMAT
    }};
}

/// Compose a typed id under `format:brep:<kind>#<key>`.
macro_rules! brep_id {
    ($format:expr, $type:ty, $kind:literal, $key:expr) => {{
        <$type>::compose(
            &$format.brep_namespace(&cadmpeg_ir::identity_component!($kind)),
            $key,
        )
    }};
}

pub(crate) use brep_id;

/// Build a key from literal and numeric parts without reopening its grammar.
macro_rules! brep_key {
    ($value:literal, $($rest:tt)+) => {{
        cadmpeg_ir::identity_key!($value).then($crate::ids::brep_key!($($rest)+))
    }};
    ($value:literal) => {
        cadmpeg_ir::identity_key!($value)
    };
    ($value:expr, $($rest:tt)+) => {{
        cadmpeg_ir::ids::IdentityKey::from($value).then($crate::ids::brep_key!($($rest)+))
    }};
    ($value:expr) => {
        cadmpeg_ir::ids::IdentityKey::from($value)
    };
}

pub(crate) use brep_key;
