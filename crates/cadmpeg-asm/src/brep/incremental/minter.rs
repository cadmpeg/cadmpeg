// SPDX-License-Identifier: Apache-2.0
//! Explicit, thread-safe ASM BREP identity minting driven by `Option<&BrepIdScope>`.
//!
//! All BREP entity IDs and typed cross-references are minted directly in
//! namespace-qualified form when `BrepIdScope` carries a namespace, while
//! [`cadmpeg_ir::attributes::AttributeValue::Reference`] stays strictly
//! source-local (`<format>:brep:entity#<value>`).

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{
    AdmittedPrefix, AttributeId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity,
    IdentityComponent, IdentityKey, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, UnknownId, VertexId,
};
use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;

use crate::brep::attributes::UNNAMED_RECORD;
use crate::brep::emit::SAVED_EDGE_BODY_ORIGIN;
use crate::brep::identity_rewrite::Qualifier;
use crate::brep::records::identity::NativeRecordNamespace;
use crate::brep::records::BodyNativeKey;
use crate::ids::{brep_key, BrepIdScope, IdFormat};
use crate::sab::Record;

/// Thread-safe identity minter bound to one [`IdFormat`] and optional [`BrepIdScope`].
#[derive(Clone, Debug)]
pub(crate) struct ScopeMinter {
    format: IdFormat,
    scope: Option<BrepIdScope>,
    scoped_entity_prefix: AdmittedPrefix,
    local_entity_prefix: AdmittedPrefix,
    native_namespace: NativeRecordNamespace,
}

impl ScopeMinter {
    pub(crate) fn new(format: IdFormat, scope: Option<&BrepIdScope>) -> Self {
        let local_scope = BrepIdScope::try_new(format, None);
        let active_scope = scope.cloned().or_else(|| local_scope.clone());
        let entity_comp = cadmpeg_ir::identity_component!("entity");
        let scoped_ns = active_scope.as_ref().map_or_else(
            || format.qualified_brep_namespace(None, &entity_comp),
            |s| s.brep_namespace(&entity_comp),
        );
        let local_ns = local_scope.as_ref().map_or_else(
            || format.qualified_brep_namespace(None, &entity_comp),
            |s| s.brep_namespace(&entity_comp),
        );
        let scoped_entity_prefix = AdmittedPrefix::from_namespace(&scoped_ns);
        let local_entity_prefix = AdmittedPrefix::from_namespace(&local_ns);
        let native_namespace = match active_scope.as_ref().and_then(BrepIdScope::namespace) {
            Some(ns) => scoped_native_namespace(format, ns),
            None => NativeRecordNamespace::new(format),
        };
        Self {
            format,
            scope: active_scope,
            scoped_entity_prefix,
            local_entity_prefix,
            native_namespace,
        }
    }

    #[inline]
    pub(crate) const fn format(&self) -> IdFormat {
        self.format
    }

    #[inline]
    pub(crate) fn namespace(&self) -> Option<&str> {
        self.scope.as_ref().and_then(BrepIdScope::namespace)
    }

    /// Return an unqualified [`ScopeMinter`] for the same [`IdFormat`].
    #[inline]
    pub(crate) fn unqualified(&self) -> Self {
        Self::new(self.format, None)
    }

    /// Qualify all typed identities inside `brep` into this minter's explicit
    /// namespace (no-op when unscoped), without consulting any thread-local scope.
    pub(crate) fn qualify_brep(
        &self,
        brep: crate::brep::AsmBrep,
    ) -> Result<crate::brep::AsmBrep, CodecError> {
        let Some(ns) = self.namespace() else {
            return Ok(brep);
        };
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (qualify_ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
        let qualifier = Qualifier::new(self.format, ns);
        let mut qualified = qualifier.clone().qualify(&qualify_ctx, brep)?;
        for regions in qualified.chain_order.body_regions.values_mut() {
            for r in regions.iter_mut() {
                let id = Identity::new(qualifier.id(r.as_str())).map_err(CodecError::malformed)?;
                *r = RegionId::from(id);
            }
        }
        for faces in qualified.chain_order.shell_faces.values_mut() {
            for f in faces.iter_mut() {
                let id = Identity::new(qualifier.id(f.as_str())).map_err(CodecError::malformed)?;
                *f = FaceId::from(id);
            }
        }
        Ok(qualified)
    }

    #[inline]
    fn brep_ns(&self, kind: &IdentityComponent) -> cadmpeg_ir::ids::IdentityNamespace {
        self.scope.as_ref().map_or_else(
            || self.format.qualified_brep_namespace(None, kind),
            |s| s.brep_namespace(kind),
        )
    }

    #[inline]
    pub(crate) fn native_namespace(&self) -> &NativeRecordNamespace {
        &self.native_namespace
    }

    /// Mint a scoped entity identity (`<format>:<scope>:entity#<slot>`).
    #[inline]
    pub(crate) fn entity(&self, slot: i64) -> Identity {
        Identity::compose_admitted_i64(&self.scoped_entity_prefix, slot)
    }

    /// Mint a strictly source-local entity reference (`<format>:brep:entity#<value>`)
    /// for [`cadmpeg_ir::attributes::AttributeValue::Reference`].
    #[inline]
    pub(crate) fn local_entity_ref(&self, value: i64) -> Identity {
        Identity::compose_admitted_i64(&self.local_entity_prefix, value)
    }

    #[inline]
    pub(crate) fn body(&self, slot: i64) -> BodyId {
        BodyId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn region(&self, slot: i64) -> RegionId {
        RegionId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn shell(&self, slot: i64) -> ShellId {
        ShellId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn face(&self, slot: i64) -> FaceId {
        FaceId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn loop_id(&self, slot: i64) -> LoopId {
        LoopId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn coedge(&self, slot: i64) -> CoedgeId {
        CoedgeId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn edge(&self, slot: i64) -> EdgeId {
        EdgeId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn vertex(&self, slot: i64) -> VertexId {
        VertexId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn point(&self, slot: i64) -> PointId {
        PointId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn surface(&self, slot: i64) -> SurfaceId {
        SurfaceId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn curve(&self, slot: i64) -> CurveId {
        CurveId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn pcurve(&self, slot: i64) -> PcurveId {
        PcurveId::from(self.entity(slot))
    }

    #[inline]
    pub(crate) fn reversed_curve(&self, slot: i64) -> CurveId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("entity"));
        CurveId::compose(&ns, brep_key!(slot, ":reversed"))
    }

    #[inline]
    pub(crate) fn procedural_surface(&self, slot: i64) -> ProceduralSurfaceId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("procedural_surface"));
        ProceduralSurfaceId::compose(&ns, IdentityKey::from(slot))
    }

    #[inline]
    pub(crate) fn procedural_curve(&self, slot: i64) -> ProceduralCurveId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("procedural_curve"));
        ProceduralCurveId::compose(&ns, IdentityKey::from(slot))
    }

    #[inline]
    pub(crate) fn tolerant_coedge_curve(&self, slot: i64) -> CurveId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("tolerant-coedge-curve"));
        CurveId::compose(&ns, IdentityKey::from(slot))
    }

    #[inline]
    pub(crate) fn point_edge_curve(&self, slot: i64) -> CurveId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("point-edge-curve"));
        CurveId::compose(&ns, IdentityKey::from(slot))
    }

    #[inline]
    pub(crate) fn saved_edge_body(&self, edge_slot: i64) -> BodyId {
        BodyId::compose(&self.brep_ns(&SAVED_EDGE_BODY_ORIGIN), edge_slot)
    }

    #[inline]
    pub(crate) fn saved_edge_region(&self, edge_slot: i64) -> RegionId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("saved-edge-region"));
        RegionId::compose(&ns, IdentityKey::from(edge_slot))
    }

    #[inline]
    pub(crate) fn saved_edge_shell(&self, edge_slot: i64) -> ShellId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("saved-edge-shell"));
        ShellId::compose(&ns, IdentityKey::from(edge_slot))
    }

    #[inline]
    pub(crate) fn attribute(&self, record_index: usize) -> AttributeId {
        let ns = self.brep_ns(&cadmpeg_ir::identity_component!("attribute"));
        AttributeId::compose(&ns, IdentityKey::from(record_index))
    }

    pub(crate) fn unknown_record_id(&self, rec: &Record) -> Result<UnknownId, CodecError> {
        let head = if rec.head().is_empty() {
            UNNAMED_RECORD
        } else {
            rec.head()
        };
        let kind = IdentityComponent::try_new(head.to_owned()).map_err(|error| {
            CodecError::malformed(format_args!(
                "invalid ASM source identity component: {error}"
            ))
        })?;
        let id = match &self.scope {
            Some(scope) => scope.try_brep_identity(&kind, rec.index)?,
            None => self.format.try_brep_identity(&kind, rec.index)?,
        };
        Ok(UnknownId::from(id))
    }
}

fn scoped_native_namespace(format: IdFormat, namespace: &str) -> NativeRecordNamespace {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let Ok((ctx, _)) = DecodeContext::from_root_bytes(&[], &arena, &policy) else {
        return NativeRecordNamespace::new(format);
    };
    let Some(unscoped) = BrepIdScope::try_new(format, None) else {
        return NativeRecordNamespace::new(format);
    };
    let dummy = BodyNativeKey {
        source_namespace: NativeRecordNamespace::new(format),
        record_index: 0,
        body: BodyId::compose(
            &unscoped.brep_namespace(&cadmpeg_ir::identity_component!("entity")),
            0_i64,
        ),
        body_ordinal: 0,
        source_brep: None,
        asm_body_key: None,
    };
    let mut map = Qualifier::new(format, namespace).identity_map();
    match dummy.rewrite_identities(&ctx, &mut map) {
        Ok(rewritten) => rewritten.source_namespace,
        Err(_) => NativeRecordNamespace::new(format),
    }
}
