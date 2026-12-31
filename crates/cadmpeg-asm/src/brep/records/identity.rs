// SPDX-License-Identifier: Apache-2.0
//! Source identity shared by ASM-native record projections.

use crate::ids::IdFormat;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::schema::rewrite::typed::ReferenceKind;
use std::sync::Arc;

#[derive(Debug, Clone)]
enum NamespaceText {
    Static(&'static str),
    Shared(Arc<str>),
}

/// The static `<format>:asm` text for a known host, whether `name` is the
/// codec id or that full namespace. A bare id is not itself a namespace.
fn static_namespace(name: &str) -> Option<&'static str> {
    Some(match name {
        "f3d" | "f3d:asm" => "f3d:asm",
        "sat" | "sat:asm" => "sat:asm",
        "inventor" | "inventor:asm" => "inventor:asm",
        "alibre" | "alibre:asm" => "alibre:asm",
        "ironcad" | "ironcad:asm" => "ironcad:asm",
        "dwg" | "dwg:asm" => "dwg:asm",
        "acis" | "acis:asm" => "acis:asm",
        _ => return None,
    })
}

impl NamespaceText {
    #[inline]
    fn as_str(&self) -> &str {
        match self {
            Self::Static(s) => s,
            Self::Shared(s) => s,
        }
    }

    fn from_namespace_str(namespace: &str) -> Self {
        match static_namespace(namespace) {
            Some(known) if known == namespace => Self::Static(known),
            _ => Self::Shared(Arc::from(namespace)),
        }
    }
}

impl PartialEq for NamespaceText {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for NamespaceText {}

/// Admitted format and scope of an ASM-native record identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeRecordNamespace {
    namespace: NamespaceText,
}

impl NativeRecordNamespace {
    /// The source namespace without a record kind or index.
    #[must_use]
    #[inline]
    pub fn as_str(&self) -> &str {
        self.namespace.as_str()
    }

    /// Identify the namespace of an unqualified ASM stream.
    #[must_use]
    #[inline]
    pub fn new(format: IdFormat) -> Self {
        let namespace = match static_namespace(format.as_str()) {
            Some(known) => NamespaceText::Static(known),
            None => NamespaceText::Shared(Arc::from(format!("{format}:asm"))),
        };
        Self { namespace }
    }

    pub(super) fn id(&self, kind: &str, record_index: u32) -> String {
        self.serialized_id(kind, record_index).to_string()
    }

    pub(super) fn serialized_id<'a>(
        &'a self,
        kind: &'a str,
        record_index: u32,
    ) -> NativeRecordIdentity<'a> {
        NativeRecordIdentity {
            namespace: self,
            kind,
            record_index,
        }
    }

    pub(super) fn rewrite(
        self,
        kind: &str,
        record_index: u32,
        map: &mut cadmpeg_ir::schema::rewrite::typed::IdentityMap<'_>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        if let Some(target_namespace) = map.rewrite_namespace_prefix(self.as_str()) {
            return Ok(Self {
                namespace: NamespaceText::from_namespace_str(&target_namespace),
            });
        }
        let source = self.serialized_id(kind, record_index).to_string();
        let target = map.identity(&source)?;

        let (namespace, record) = target.rsplit_once(':').ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("ASM identity has no record separator")
        })?;
        let source_record = source
            .rsplit_once(':')
            .map(|(_, record)| record)
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("ASM source identity has no record separator")
            })?;
        if record != source_record {
            return Err(cadmpeg_core::CodecError::malformed(
                "ASM identity rewrite must preserve record kind and index",
            ));
        }
        Ok(Self {
            namespace: NamespaceText::from_namespace_str(namespace),
        })
    }

    pub(super) fn visit(
        &self,
        kind: &str,
        record_index: u32,
        visitor: &mut dyn FnMut(&str, ReferenceKind) -> Result<(), cadmpeg_core::CodecError>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        visitor(
            &self.serialized_id(kind, record_index).to_string(),
            ReferenceKind::Any,
        )
    }

    pub(super) fn from_wire(id: &str, record_index: u32, kind: &str) -> Result<Self, String> {
        let id = Identity::new(id).map_err(|error| error.to_string())?;
        let suffix = format!(":{kind}#{record_index}");
        let namespace = id.as_str().strip_suffix(&suffix).ok_or_else(|| {
            format!("native id does not match {kind} record_index {record_index}")
        })?;
        Ok(Self {
            namespace: NamespaceText::from_namespace_str(namespace),
        })
    }
}

pub(super) struct NativeRecordIdentity<'a> {
    namespace: &'a NativeRecordNamespace,
    kind: &'a str,
    record_index: u32,
}

impl std::fmt::Display for NativeRecordIdentity<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}:{}#{}",
            self.namespace.as_str(),
            self.kind,
            self.record_index
        )
    }
}

impl serde::Serialize for NativeRecordIdentity<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;
    use serde::{de::DeserializeOwned, Serialize};

    #[test]
    fn known_host_formats_keep_a_static_namespace() {
        for (format, namespace) in [
            (crate::asm_format!("f3d"), "f3d:asm"),
            (crate::asm_format!("sat"), "sat:asm"),
            (crate::asm_format!("inventor"), "inventor:asm"),
            (crate::asm_format!("alibre"), "alibre:asm"),
            (crate::asm_format!("ironcad"), "ironcad:asm"),
            (crate::asm_format!("dwg"), "dwg:asm"),
            (crate::asm_format!("acis"), "acis:asm"),
        ] {
            assert_eq!(
                super::NativeRecordNamespace::new(format).as_str(),
                namespace
            );
        }
    }

    #[test]
    fn native_identity_serialization_borrows_its_namespace() {
        let namespace = super::NativeRecordNamespace::new(crate::asm_format!("f3d"));
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_retained_bytes = 0;
        let (ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let id = namespace.serialized_id("edge-continuity", 1);
        let projected =
            cadmpeg_ir::schema::structural::project(&ctx, &id, "project native identity").unwrap();
        assert_eq!(
            projected,
            serde_json::Value::String("f3d:asm:edge-continuity#1".into())
        );
        assert_eq!(id.to_string(), namespace.id("edge-continuity", 1));
        drop(projected);
        ctx.finish_session().unwrap();
    }

    fn namespace_controls<T: DeserializeOwned + Serialize>(
        kind: &str,
        mut wire: serde_json::Value,
    ) {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
        )
        .expect("empty test input fits the service policy");
        for namespace in [
            "f3d:asm",
            "sat:asm",
            "f3d:role-part/reference-1/occurrence-0@asm",
            "f3d:role-part/reference-1/occurrence-0/xref/child@asm",
            "custom:native%20scope",
        ] {
            let id = format!("{namespace}:{kind}#1");
            wire["id"] = id.clone().into();
            let typed: T = json::from_value(wire.clone()).expect("valid scoped record");
            assert_eq!(json::to_value(&typed).unwrap(), wire);
            let mut document = cadmpeg_ir::CadIr::empty();
            document
                .native
                .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
                .set_arena(&ctx, "namespace_probe", &[typed])
                .unwrap();
            let document: cadmpeg_ir::CadIr =
                json::from_value(json::to_value(document).unwrap()).unwrap();
            let admitted: Vec<T> = document
                .native
                .namespace_any("f3d")
                .unwrap()
                .arena_as("namespace_probe")
                .unwrap();
            assert_eq!(json::to_value(&admitted[0]).unwrap(), wire);
        }
        for namespace in [
            "",
            "f3d",
            ":asm",
            "f3d:",
            "f3d:extra:asm",
            "f3d:bad scope",
            "f3d:bad\u{2003}scope",
            "f3d:bad#scope",
            "custom-format:asm",
            "F3d:asm",
        ] {
            wire["id"] = format!("{namespace}:{kind}#1").into();
            let error = json::from_value::<T>(wire.clone())
                .err()
                .expect("malformed namespace must fail typed admission")
                .to_string();
            assert!(error.contains("identity"), "{error}");
        }
        for id in [format!("f3d:asm:{kind}#2"), "f3d:asm:other-kind#1".into()] {
            wire["id"] = id.into();
            let error = json::from_value::<T>(wire.clone())
                .err()
                .expect("identity must agree with kind and record index")
                .to_string();
            assert!(error.contains("record_index"), "{error}");
        }
    }

    #[test]
    fn macro_record_namespace_is_admitted_before_typed_construction() {
        namespace_controls::<super::super::EdgeContinuity>(
            "edge-continuity",
            cadmpeg_core::json!({
                "id": "f3d:asm:edge-continuity#1", "record_index": 1,
                "edge": "f3d:brep:entity#1", "sense": "forward", "continuity": "tangent"
            }),
        );
    }
}
