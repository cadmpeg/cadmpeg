// SPDX-License-Identifier: Apache-2.0
//! Direct field implementations for the typed identity rewrite contract.

macro_rules! one_zero_enum {
    ($type:ty; { $($variant:ident $(($($tuple:ident),*))? $({$($field:ident),*})?),* $(,)? }) => {
        impl crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                        $($(crate::one_zero::OneZero::one_zero($tuple);)*)?
                        $($(crate::one_zero::OneZero::one_zero($field);)*)?
                    },)*
                }
            }
        }
    };
}

macro_rules! one_zero_wrapper {
    ($type:ty) => {
        impl crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                let Self(value) = self;
                crate::one_zero::OneZero::one_zero(value);
            }
        }
    };
}

macro_rules! one_zero_record {
    ($type:ty; {$($field:ident),* $(,)?}) => {
        impl crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                let Self { $($field),* } = self;
                $(crate::one_zero::OneZero::one_zero($field);)*
            }
        }
    };
}

macro_rules! rewrite_scalar {
    ($type:ty) => {
        impl crate::schema::rewrite::typed::RewriteIdentities for $type {
            const HAS_IDENTITY_FIELDS: bool = false;
            fn rewrite_native_value(
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                _value: &mut serde_json::Value,
                _map: &mut crate::schema::rewrite::typed::IdentityMap<'_>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                Ok(())
            }
            fn visit_identity_references(
                &self,
                _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                _visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>,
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
}

// Full-fidelity references use string wire fields, but their owner declares
// identity semantics. Ordinary display/source text remains ordinary text.
macro_rules! rewrite_record_field {
    (literal, $value:expr, $ctx:expr, $map:expr) => {
        Ok::<_, cadmpeg_core::CodecError>($value)
    };
    (native_options, $value:expr, $ctx:expr, $map:expr) => {
        crate::design::options::rewrite_options($value, $ctx, $map)
    };
    (source_settings, $value:expr, $ctx:expr, $map:expr) => {
        crate::design::options::rewrite_options($value, $ctx, $map)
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
        crate::schema::rewrite::typed::native_fields::FullFidelityReference::visit($value, $visitor)
    };
    ($field:ident, $value:expr, $ctx:expr, $visitor:expr) => {
        crate::schema::rewrite::typed::RewriteIdentities::visit_identity_references(
            $value, $ctx, $visitor,
        )
    };
}

macro_rules! rewrite_native_record_field {
    (native_ref, $ctx:expr, $value:expr, $map:expr, $owner:ty) => {
        crate::schema::rewrite::typed::native_fields::rewrite_reference($value, "native_ref", $map)
    };
    (geometry_ref, $ctx:expr, $value:expr, $map:expr, $owner:ty) => {
        crate::schema::rewrite::typed::native_fields::rewrite_reference(
            $value,
            "geometry_ref",
            $map,
        )
    };
    (endpoint_refs, $ctx:expr, $value:expr, $map:expr, $owner:ty) => {
        crate::schema::rewrite::typed::native_fields::rewrite_reference(
            $value,
            "endpoint_refs",
            $map,
        )
    };
    ($field:ident, $ctx:expr, $value:expr, $map:expr, $owner:ty) => {
        crate::schema::rewrite::typed::native_fields::rewrite_field(
            $ctx,
            $value,
            stringify!($field),
            $map,
            |owner: &$owner| Some(&owner.$field),
        )
    };
}

macro_rules! rewrite_record_identity {
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {$($field:ident),* $(,)?}; literal {$($literal:ident),* $(,)?}) => {
        impl<$($generic: crate::schema::rewrite::typed::RewriteIdentities $(+ $bound)?),*> crate::schema::rewrite::typed::RewriteIdentities for $type {
            fn rewrite_native_value(ctx: &cadmpeg_core::decode::DecodeContext<'_>, value: &mut serde_json::Value, map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk identity fields")?;
                $(rewrite_native_record_field!($field, ctx, value, map, Self)?;)*
                Ok(())
            }
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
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
            fn rewrite_native_value(ctx: &cadmpeg_core::decode::DecodeContext<'_>, value: &mut serde_json::Value, map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("walk native typed fields")?;
                $(rewrite_native_record_field!($field, ctx, value, map, Self)?;)*
                Ok(())
            }
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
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
                let _depth = ctx.enter_nested("walk typed reference fields")?;
                let Self($($field),*) = self;
                $(crate::schema::rewrite::typed::RewriteIdentities::visit_identity_references($field, ctx, visitor)?;)*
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
        impl<$($generic: crate::one_zero::OneZero $(+ $bound)?),*> crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                let Self {$($field,)* $($literal,)*} = self;
                $(crate::one_zero::OneZero::one_zero($field);)*
                $(crate::one_zero::OneZero::one_zero($literal);)*
            }
        }
        rewrite_record_identity!($type, [$($generic $(: $bound)?),*]; {$($field),*}; literal {$($literal),*});
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {$($field:ident),* $(,)?}) => {
        impl<$($generic: crate::one_zero::OneZero $(+ $bound)?),*> crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                let Self {$($field),*} = self;
                $(crate::one_zero::OneZero::one_zero($field);)*
            }
        }
        rewrite_record_identity!($type, [$($generic $(: $bound)?),*]; {$($field),*});
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; ($($field:ident),* $(,)?)) => {
        impl<$($generic: crate::one_zero::OneZero $(+ $bound)?),*> crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                let Self($($field),*) = self;
                $(crate::one_zero::OneZero::one_zero($field);)*
            }
        }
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
                let _depth = ctx.enter_nested("walk typed reference fields")?;
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                        $($(crate::schema::rewrite::typed::RewriteIdentities::visit_identity_references($tuple, ctx, visitor)?;)*)?
                        $($(crate::schema::rewrite::typed::RewriteIdentities::visit_identity_references($field, ctx, visitor)?;)*)?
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
        impl crate::one_zero::ZeroFree for $type {}
        impl crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) { match self { $(Self::$variant => {},)* } }
        }
        rewrite_enum_identity!($type, []; {$($variant),*});
    };
    ($type:ty, [$($generic:ident $(: $bound:path)?),*]; {
        $($variant:ident $(($($tuple:ident),*))? $({$($field:ident),*})?),* $(,)?
    }) => {
        impl<$($generic: crate::one_zero::OneZero $(+ $bound)?),*> crate::one_zero::OneZero for $type {
            fn one_zero(&mut self) {
                match self {
                    $(Self::$variant $(($($tuple),*))? $({$($field),*})? => {
                        $($(crate::one_zero::OneZero::one_zero($tuple);)*)?
                        $($(crate::one_zero::OneZero::one_zero($field);)*)?
                    },)*
                }
            }
        }
        rewrite_enum_identity!($type, [$($generic $(: $bound)?),*]; {
            $($variant $(($($tuple),*))? $({$($field),*})?),*
        });
    };
}
