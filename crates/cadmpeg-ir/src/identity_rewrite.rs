// SPDX-License-Identifier: Apache-2.0
//! What a CADIR record states about itself: its arena, and the walks over its
//! identities and numbers, which `#[derive(Identities)]` fills in.

/// Walks one value that the way to it names.
macro_rules! step {
    ($visit:ident, $name:expr, $value:expr) => {{
        $visit.enter(&$name);
        crate::nodes::Go::go($value, $visit);
        $visit.leave();
    }};
}

/// Both walks of a type from one listing of its fields. `shown` also shows
/// the value to the visitor.
macro_rules! walks {
    (@leaf) => {
        fn fields<Visitor: crate::nodes::Visit>(&mut self, _: &mut Visitor) {}
        fn look_fields<Looker: crate::nodes::Look>(&self, _: &mut Looker) {}
    };
    (shown [$($generics:tt)*] $ty:ty, $this:ident, $visit:ident => {}) => {
        impl<$($generics)*> crate::nodes::Nodes for $ty {
            shown_node!();
            walks!(@leaf);
        }
    };
    ([$($generics:tt)*] $ty:ty, $this:ident, $visit:ident => {}) => {
        impl<$($generics)*> crate::nodes::Nodes for $ty {
            walks!(@leaf);
        }
    };
    (@both $this:ident, $visit:ident => $body:block) => {
        fn fields<Visitor: crate::nodes::Visit>(&mut self, $visit: &mut Visitor) {
            let $this = self;
            $body
        }

        fn look_fields<Looker: crate::nodes::Look>(&self, $visit: &mut Looker) {
            let $this = self;
            $body
        }
    };
    (shown [$($generics:tt)*] $ty:ty, $this:ident, $visit:ident => $body:block) => {
        impl<$($generics)*> crate::nodes::Nodes for $ty {
            shown_node!();
            walks!(@both $this, $visit => $body);
        }
    };
    ([$($generics:tt)*] $ty:ty, $this:ident, $visit:ident => $body:block) => {
        impl<$($generics)*> crate::nodes::Nodes for $ty {
            walks!(@both $this, $visit => $body);
        }
    };
}

/// Shows a record to the visitor before the walk of its fields.
macro_rules! shown_node {
    () => {
        fn nodes<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
            if visit.node(self) {
                crate::nodes::Nodes::fields(self, visit);
            }
        }

        fn look<Looker: crate::nodes::Look>(&self, look: &mut Looker) {
            if look.node(self) {
                crate::nodes::Nodes::look_fields(self, look);
            }
        }
    };
}

macro_rules! nodes_wrapper {
    ($type:ty) => {
        walks!([] $type, this, visit => {
            let Self(value) = this;
            crate::nodes::Go::go(value, visit);
        });
    };
}

macro_rules! nodes_record {
    ($type:ty; {$($field:ident),* $(,)?}) => {
        walks!([] $type, this, visit => {
            let Self { $($field),* } = this;
            $(step!(visit, stringify!($field), $field);)*
        });
    };
}

macro_rules! rewrite_scalar {
    ([$($params:tt)*] $type:ty) => {
        impl<$($params)*> crate::schema::rewrite::typed::RewriteIdentities for $type {
            const HAS_IDENTITY_FIELDS: bool = false;
            fn visit_identity_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                Ok(())
            }
            fn visit_typed_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                _visitor: &mut dyn FnMut(&str, crate::schema::rewrite::typed::ReferenceKind) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                Ok(())
            }
            fn rewrite_identities(
                self,
                _rewrite_context: &cadmpeg_core::decode::DecodeContext<'_>,
                _identity_map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
            ) -> Result<Self, cadmpeg_core::CodecError> {
                Ok(self)
            }
        }
    };
    ($type:ty) => {
        rewrite_scalar!([] $type);
    };
}

macro_rules! reference_kind {
    (Any) => {
        crate::schema::rewrite::typed::ReferenceKind::Any
    };
    (Native) => {
        crate::schema::rewrite::typed::ReferenceKind::Native
    };
    ($kind:ident) => {
        crate::schema::rewrite::typed::ReferenceKind::Arena(crate::schema::EntityKind::$kind)
    };
}

macro_rules! rewrite_identity_wrapper {
    ($name:ty, $kind:ident) => {
        impl crate::schema::rewrite::typed::RewriteIdentities for $name {
            fn visit_identity_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                visitor(self.0.as_str())
            }
            fn visit_typed_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(
                    &str,
                    crate::schema::rewrite::typed::ReferenceKind,
                ) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                visitor(self.0.as_str(), reference_kind!($kind))
            }
            fn rewrite_identities(
                self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
            ) -> Result<Self, cadmpeg_core::CodecError> {
                crate::schema::rewrite::typed::RewriteIdentities::rewrite_identities(
                    self.0, ctx, map,
                )
                .map(Self)
            }
        }
    };
}

macro_rules! rewrite_local_wrapper {
    ($name:ty) => {
        impl crate::schema::rewrite::typed::RewriteIdentities for $name {
            fn visit_identity_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                visitor(&self.0)
            }
            fn visit_typed_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(
                    &str,
                    crate::schema::rewrite::typed::ReferenceKind,
                ) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                visitor(&self.0, crate::schema::rewrite::typed::ReferenceKind::Local)
            }
            fn visit_local_members(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                visitor(&self.0)
            }
            fn rewrite_identities(
                self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
            ) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("typed rewrite tuple")?;
                crate::schema::rewrite::typed::RewriteIdentities::rewrite_identities(
                    self.0, ctx, map,
                )
                .map(Self)
            }
        }
    };
}

macro_rules! rewrite_record_field {
    (literal, $value:expr, $ctx:expr, $map:expr) => {
        Ok::<_, cadmpeg_core::CodecError>($value)
    };
    (native_options, $value:expr, $ctx:expr, $map:expr) => {
        crate::schema::rewrite::typed::rewrite_options($value, $ctx, $map)
    };
    (source_settings, $value:expr, $ctx:expr, $map:expr) => {
        crate::schema::rewrite::typed::rewrite_options($value, $ctx, $map)
    };
    (native_ref, $value:expr, $ctx:expr, $map:expr) => {
        crate::schema::rewrite::typed::native_fields::FullFidelityReference::rewrite($value, $map)
    };
    (geometry_ref, $value:expr, $ctx:expr, $map:expr) => {
        crate::schema::rewrite::typed::native_fields::FullFidelityReference::rewrite($value, $map)
    };
    (endpoint_refs, $value:expr, $ctx:expr, $map:expr) => {
        crate::schema::rewrite::typed::native_fields::FullFidelityReference::rewrite($value, $map)
    };
    ($field:ident, $value:expr, $ctx:expr, $map:expr) => {
        crate::schema::rewrite::typed::RewriteIdentities::rewrite_identities($value, $ctx, $map)
    };
}

macro_rules! visit_record_field {
    (native_ref, $value:expr, $ctx:expr, $visitor:expr) => {
        Ok::<_, cadmpeg_core::CodecError>(())
    };
    ($field:ident, $value:expr, $ctx:expr, $visitor:expr) => {
        crate::schema::rewrite::typed::RewriteIdentities::visit_typed_references(
            $value, $ctx, $visitor,
        )
    };
}

macro_rules! rewrite_record_identity {
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {$($field:ident),* $(,)?}; literal {$($literal:ident),* $(,)?}) => {
        impl<$($generic: crate::schema::rewrite::typed::RewriteIdentities $(+ $bound)?),*> crate::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                self.visit_typed_references(ctx, &mut |id, _| visitor(id))
            }
            fn visit_typed_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str, crate::schema::rewrite::typed::ReferenceKind) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("visit identity fields")?;
                $(visit_record_field!($field, &self.$field, ctx, visitor)?;)*
                Ok(())
            }
            fn rewrite_identities(self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("rewrite identity fields")?;
                let Self { $($field,)* $($literal,)* } = self;
                Ok(Self { $($field: rewrite_record_field!($field, $field, ctx, map)?,)* $($literal,)* })
            }
        }
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {$($field:ident),* $(,)?}) => {
        impl<$($generic: crate::schema::rewrite::typed::RewriteIdentities $(+ $bound)?),*> crate::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                self.visit_typed_references(ctx, &mut |id, _| visitor(id))
            }
            fn visit_typed_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str, crate::schema::rewrite::typed::ReferenceKind) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk typed reference fields")?;
                $(visit_record_field!($field, &self.$field, ctx, visitor)?;)*
                Ok(())
            }
            fn visit_local_members(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk typed local member fields")?;
                $(crate::schema::rewrite::typed::RewriteIdentities::visit_local_members(&self.$field, ctx, visitor)?;)*
                Ok(())
            }
            fn rewrite_identities(self, rewrite_context: &cadmpeg_core::decode::DecodeContext<'_>, identity_map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = rewrite_context.enter_nested("typed rewrite record")?;
                let Self { $($field),* } = self;
                Ok(Self { $($field: rewrite_record_field!($field, $field, rewrite_context, identity_map)?),* })
            }
        }
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; ($($field:ident),* $(,)?)) => {
        impl<$($generic: crate::schema::rewrite::typed::RewriteIdentities $(+ $bound)?),*> crate::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                self.visit_typed_references(ctx, &mut |id, _| visitor(id))
            }
            fn visit_typed_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str, crate::schema::rewrite::typed::ReferenceKind) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk typed reference fields")?;
                let Self($($field),*) = self;
                $(crate::schema::rewrite::typed::RewriteIdentities::visit_typed_references($field, ctx, visitor)?;)*
                Ok(())
            }
            fn visit_local_members(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk typed local member fields")?;
                let Self($($field),*) = self;
                $(crate::schema::rewrite::typed::RewriteIdentities::visit_local_members($field, ctx, visitor)?;)*
                Ok(())
            }
            fn rewrite_identities(self, rewrite_context: &cadmpeg_core::decode::DecodeContext<'_>, identity_map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = rewrite_context.enter_nested("typed rewrite tuple")?;
                let Self($($field),*) = self;
                Ok(Self($(crate::schema::rewrite::typed::RewriteIdentities::rewrite_identities($field, rewrite_context, identity_map)?),*))
            }
        }
    };
}

macro_rules! rewrite_record {
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {$($field:ident),* $(,)?}; literal {$($literal:ident),* $(,)?}) => {
        walks!(shown [$($generic: crate::nodes::Nodes $(+ $bound)?),*] $type, this, visit => {
                let Self {$($field,)* $($literal,)*} = this;
                $(step!(visit, stringify!($field), $field);)*
                $(step!(visit, stringify!($literal), $literal);)*
        });
        rewrite_record_identity!($type, [$($generic $(: $bound)?),*]; {$($field),*}; literal {$($literal),*});
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {$($field:ident),* $(,)?}) => {
        walks!(shown [$($generic: crate::nodes::Nodes $(+ $bound)?),*] $type, this, visit => {
                let Self {$($field),*} = this;
                $(step!(visit, stringify!($field), $field);)*
        });
        rewrite_record_identity!($type, [$($generic $(: $bound)?),*]; {$($field),*});
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; ($($field:ident),* $(,)?)) => {
        walks!(shown [$($generic: crate::nodes::Nodes $(+ $bound)?),*] $type, this, visit => {
                let Self($($field),*) = this;
                $(crate::nodes::Go::go($field, visit);)*
        });
        rewrite_record_identity!($type, [$($generic $(: $bound)?),*]; ($($field),*));
    };
}

macro_rules! rewrite_enum_identity {
    ($type:ty, []; {$($variant:ident),* $(,)?}) => {
        rewrite_scalar!($type);
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {
        $($variant:ident $(($($tuple:ident),*))? $({$($field:ident),*})?),* $(,)?
    }) => {
        impl<$($generic: crate::schema::rewrite::typed::RewriteIdentities $(+ $bound)?),*> crate::schema::rewrite::typed::RewriteIdentities for $type {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                self.visit_typed_references(ctx, &mut |id, _| visitor(id))
            }
            fn visit_typed_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str, crate::schema::rewrite::typed::ReferenceKind) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk typed reference fields")?;
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                        $($(crate::schema::rewrite::typed::RewriteIdentities::visit_typed_references($tuple, ctx, visitor)?;)*)?
                        $($(crate::schema::rewrite::typed::RewriteIdentities::visit_typed_references($field, ctx, visitor)?;)*)?
                        Ok(())
                    },)*
                }
            }
            fn visit_local_members(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk typed local member fields")?;
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                        $($(crate::schema::rewrite::typed::RewriteIdentities::visit_local_members($tuple, ctx, visitor)?;)*)?
                        $($(crate::schema::rewrite::typed::RewriteIdentities::visit_local_members($field, ctx, visitor)?;)*)?
                        Ok(())
                    },)*
                }
            }
            fn rewrite_identities(self, rewrite_context: &cadmpeg_core::decode::DecodeContext<'_>, identity_map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self, cadmpeg_core::CodecError> {
                let _depth = rewrite_context.enter_nested("typed rewrite variant")?;
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => Ok(Self::$variant
                        $(($(rewrite_record_field!($tuple, $tuple, rewrite_context, identity_map)?),*))?
                        $({$($field: crate::schema::rewrite::typed::RewriteIdentities::rewrite_identities($field, rewrite_context, identity_map)?),*})?
                    ),)*
                }
            }
        }
    };
}

macro_rules! rewrite_enum {
    ($type:ty, []; {$($variant:ident),* $(,)?}) => {
        walks!(shown [] $type, this, visit => {});
        // A variant that gains data has to be walked.
        const _: fn(&$type) = |value| match value {
            $(<$type>::$variant => {},)*
        };
        rewrite_enum_identity!($type, []; {$($variant),*});
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {
        $($variant:ident $(($($tuple:ident),*))? $({$($field:ident),*})?),* $(,)?
    }) => {
        walks!(shown [$($generic: crate::nodes::Nodes $(+ $bound)?),*] $type, this, visit => {
            match this {
                $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                    visit.enter(&crate::nodes::Snake(stringify!($variant)));
                    $($(crate::nodes::Go::go($tuple, visit);)*)?
                    $($(step!(visit, stringify!($field), $field);)*)?
                    visit.leave();
                },)*
            }
        });
        rewrite_enum_identity!($type, [$($generic $(: $bound)?),*]; {
            $($variant $(($($tuple),*))? $({$($field),*})?),*
        });
    };
}

/// Registers a record of the model with its arena kind and its `id`.
macro_rules! entity_schema {
    ($type:ty, $kind:ident) => {
        impl crate::schema::sealed::Entity for $type {}
        impl crate::schema::EntitySchema for $type {
            const KIND: crate::schema::EntityKind = crate::schema::EntityKind::$kind;

            fn identity(&self) -> &str {
                self.id.as_str()
            }
        }
    };
}

/// Registers a record of the design or the process with its arena kind and
/// the member or method that identifies it.
macro_rules! arena_record {
    ($type:ty, $kind:ident, $($identity:tt)+) => {
        impl crate::schema::sealed::Arena for $type {}
        impl crate::schema::ArenaRecord for $type {
            const KIND: crate::schema::EntityKind = crate::schema::EntityKind::$kind;

            fn record_identity(&self) -> &str {
                self.$($identity)+.as_str()
            }
        }
    };
}
