// SPDX-License-Identifier: Apache-2.0
//! Identity of the format that owns entity IDs decoded from an ASM stream.

use cadmpeg_core::parallelism::current_task;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ids::{Identity, IdentityComponent, IdentityKey, IdentityNamespace};
use std::cell::RefCell;

/// A scope and the pool task that set it.
struct TaskScope {
    task: u64,
    scope: IdentityComponent,
}

thread_local! {
    static ACTIVE_BREP_SCOPE: RefCell<Option<TaskScope>> = const { RefCell::new(None) };
}

/// Whether `namespace` forms a valid `brep/<namespace>/brep` identity scope.
#[must_use]
pub fn is_valid_brep_namespace(namespace: &str) -> bool {
    IdentityComponent::try_new(format!("brep/{namespace}/brep")).is_ok()
}

/// Run `f` with ASM BREP identities minted directly under
/// `<format>:brep/<namespace>/brep:<kind>#<key>`.
///
/// The namespace applies to the pool task that calls this function. Another
/// task that runs on the thread while `f` waits for its helpers sees only a
/// namespace that it sets itself.
pub fn with_brep_namespace<R>(namespace: Option<&str>, f: impl FnOnce() -> R) -> R {
    struct Guard(Option<TaskScope>);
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
    let prev = ACTIVE_BREP_SCOPE.with(|slot| {
        slot.replace(Some(TaskScope {
            task: current_task(),
            scope,
        }))
    });
    let _guard = Guard(prev);
    f()
}

fn read_active_scope<R>(read: impl FnOnce(Option<&IdentityComponent>) -> R) -> R {
    ACTIVE_BREP_SCOPE.with(|slot| {
        let active = slot.borrow();
        read(
            active
                .as_ref()
                .filter(|active| active.task == current_task())
                .map(|active| &active.scope),
        )
    })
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

    /// The codec id this format admits. `Display` writes the same text.
    #[must_use]
    #[inline]
    pub(crate) const fn as_str(self) -> &'static str {
        self.format.as_str()
    }

    #[must_use]
    #[inline]
    pub(crate) fn brep_namespace(self, kind: &IdentityComponent) -> IdentityNamespace {
        read_active_scope(|scope| {
            if let Some(scope) = scope {
                IdentityNamespace::from_components(self.format, scope, kind)
            } else {
                let scope = cadmpeg_ir::identity_component!("brep");
                IdentityNamespace::from_components(self.format, &scope, kind)
            }
        })
    }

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

    #[must_use]
    #[inline]
    pub(crate) fn brep_identity(
        self,
        kind: &IdentityComponent,
        key: impl Into<IdentityKey>,
    ) -> Identity {
        Identity::compose(&self.brep_namespace(kind), key)
    }

    pub(crate) fn try_brep_identity(
        self,
        kind: &IdentityComponent,
        record_index: usize,
    ) -> Result<Identity, cadmpeg_core::CodecError> {
        let text = read_active_scope(|scope| match scope {
            Some(scope) => format!(
                "{}:{}:{}#{record_index}",
                self.format,
                scope.as_str(),
                kind.as_str()
            ),
            None => format!("{}:brep:{}#{record_index}", self.format, kind.as_str()),
        });
        Identity::new(text).map_err(cadmpeg_core::CodecError::malformed)
    }
}

impl std::fmt::Display for IdFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The validated identity scope ASM BREP ids are minted under, passed
/// explicitly to the threads that mint them.
///
/// A scope with a namespace mints `<format>:brep/<namespace>/brep:<kind>#<key>`,
/// the ids [`with_brep_namespace`] mints on the calling thread; a scope
/// without one mints `<format>:brep:<kind>#<key>`. Holding a scope is the
/// proof that its namespace forms valid identities, so minting through it
/// reads no thread-local state and cannot fail on the namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrepIdScope {
    format: IdFormat,
    namespace: Option<Box<str>>,
    component: IdentityComponent,
}

impl BrepIdScope {
    /// The scope of `format` and `namespace`, or `None` where `namespace`
    /// does not form a valid BREP identity.
    ///
    /// `None` reports nothing: the caller keeps unqualified ids and lets the
    /// qualification that would have used the namespace refuse it at its own
    /// position, so an earlier error still takes precedence.
    #[must_use]
    pub fn try_new(format: IdFormat, namespace: Option<&str>) -> Option<Self> {
        let Some(namespace) = namespace else {
            return Some(Self {
                format,
                namespace: None,
                component: cadmpeg_ir::identity_component!("brep"),
            });
        };
        let component = IdentityComponent::try_new(format!("brep/{namespace}/brep")).ok()?;
        let probe = format!("{format}:{}:body#0", component.as_str());
        cadmpeg_ir::ids::BodyId::mint(probe).ok()?;
        Some(Self {
            format,
            namespace: Some(namespace.into()),
            component,
        })
    }

    /// The format that owns the minted ids.
    #[must_use]
    pub fn format(&self) -> IdFormat {
        self.format
    }

    /// The namespace the ids are qualified by, if any.
    #[must_use]
    pub fn namespace(&self) -> Option<&str> {
        self.namespace.as_deref()
    }

    /// The namespace `<format>:<scope>:<kind>` of ids of `kind`.
    #[must_use]
    #[inline]
    pub fn brep_namespace(&self, kind: &IdentityComponent) -> IdentityNamespace {
        IdentityNamespace::from_components(self.format.format, &self.component, kind)
    }

    /// The id of `kind` and `key` in this scope.
    #[must_use]
    #[inline]
    pub fn brep_identity(&self, kind: &IdentityComponent, key: impl Into<IdentityKey>) -> Identity {
        Identity::compose(&self.brep_namespace(kind), key)
    }

    /// The id of `kind` for the record at `record_index` in this scope.
    ///
    /// # Errors
    ///
    /// Returns [`cadmpeg_core::CodecError::Malformed`] where the composed
    /// text is not an identity.
    pub fn try_brep_identity(
        &self,
        kind: &IdentityComponent,
        record_index: usize,
    ) -> Result<Identity, cadmpeg_core::CodecError> {
        Identity::new(format!(
            "{}:{}:{}#{record_index}",
            self.format,
            self.component.as_str(),
            kind.as_str()
        ))
        .map_err(cadmpeg_core::CodecError::malformed)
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

#[cfg(test)]
mod scope_tests {
    use super::{with_brep_namespace, BrepIdScope, IdFormat};
    use cadmpeg_core::parallelism::run_as_own_task;
    use cadmpeg_ir::identity_component;

    const FORMAT: IdFormat = crate::asm_format!("f3d");

    #[test]
    fn a_scope_admits_exactly_the_namespaces_with_brep_namespace_qualifies() {
        for namespace in ["blob-7", "Body1.smbh", "a_b"] {
            let scope = BrepIdScope::try_new(FORMAT, Some(namespace)).expect("valid namespace");
            assert_eq!(scope.format(), FORMAT);
            assert_eq!(scope.namespace(), Some(namespace));
            assert!(super::is_valid_brep_namespace(namespace));
        }
        for namespace in ["two words", "tab\there", "a:b", "x#y"] {
            assert!(
                BrepIdScope::try_new(FORMAT, Some(namespace)).is_none(),
                "{namespace:?}"
            );
            assert!(!super::is_valid_brep_namespace(namespace));
        }
        let unscoped = BrepIdScope::try_new(FORMAT, None).expect("no namespace is valid");
        assert_eq!(unscoped.namespace(), None);
        let face = identity_component!("entity");
        assert_eq!(
            unscoped.brep_identity(&face, 3_u64).as_str(),
            "f3d:brep:entity#3"
        );
    }

    #[test]
    fn a_scope_applies_only_to_the_task_that_set_it() {
        let entity = identity_component!("entity");
        let mint = || {
            [
                FORMAT.brep_identity(&entity, 1_u64).as_str().to_owned(),
                FORMAT
                    .try_brep_identity(&entity, 1)
                    .expect("identity")
                    .as_str()
                    .to_owned(),
            ]
        };
        let of = |id: &str| [id.to_owned(), id.to_owned()];
        with_brep_namespace(Some("blob-7"), || {
            run_as_own_task(|| {
                assert_eq!(mint(), of("f3d:brep:entity#1"));
                with_brep_namespace(None, || assert_eq!(mint(), of("f3d:brep:entity#1")));
                with_brep_namespace(Some("blob-8"), || {
                    assert_eq!(mint(), of("f3d:brep/blob-8/brep:entity#1"));
                });
            });
            assert_eq!(mint(), of("f3d:brep/blob-7/brep:entity#1"));
        });
    }

    #[test]
    fn worker_threads_mint_what_the_thread_local_namespace_mints() {
        let namespace = "blob-7";
        let scope = BrepIdScope::try_new(FORMAT, Some(namespace)).expect("valid namespace");
        let kinds = ["entity", "body", "face"];
        let expected = with_brep_namespace(Some(namespace), || {
            kinds
                .iter()
                .flat_map(|kind| {
                    let kind =
                        cadmpeg_ir::ids::IdentityComponent::try_new(*kind).expect("kind component");
                    [
                        FORMAT.brep_identity(&kind, 10_u64).as_str().to_owned(),
                        FORMAT
                            .try_brep_identity(&kind, 99)
                            .expect("identity")
                            .as_str()
                            .to_owned(),
                    ]
                })
                .collect::<Vec<_>>()
        });
        let minted = std::thread::scope(|threads| {
            threads
                .spawn(|| {
                    super::read_active_scope(|scope| assert!(scope.is_none()));
                    kinds
                        .iter()
                        .flat_map(|kind| {
                            let kind = cadmpeg_ir::ids::IdentityComponent::try_new(*kind)
                                .expect("kind component");
                            [
                                scope.brep_identity(&kind, 10_u64).as_str().to_owned(),
                                scope
                                    .try_brep_identity(&kind, 99)
                                    .expect("identity")
                                    .as_str()
                                    .to_owned(),
                            ]
                        })
                        .collect::<Vec<_>>()
                })
                .join()
                .expect("worker mints")
        });
        assert_eq!(minted, expected);
        assert_eq!(minted[0], "f3d:brep/blob-7/brep:entity#10");
        let scoped = crate::brep::ScopedAsmBrep::minted_in(&scope, crate::brep::AsmBrep::default());
        assert_eq!(scoped.scope(), &scope);
        assert!(scoped.as_brep().bodies.is_empty());
        let local = crate::brep::LocalAsmBrep::from_unqualified(scoped.into_inner());
        assert!(local.into_inner().faces.is_empty());
        assert_eq!(
            scope.brep_namespace(&identity_component!("entity")),
            with_brep_namespace(Some(namespace), || {
                FORMAT.brep_namespace(&identity_component!("entity"))
            })
        );
    }
}
