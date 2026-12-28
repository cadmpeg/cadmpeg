// SPDX-License-Identifier: Apache-2.0
//! The root definition of a document, and the meshes that show it.

use crate::document::CadIr;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition};
use crate::provenance::ExternalDocument;
use crate::transform::Transform;

/// Limits and entity-admission accounting for [`CadIr::place_multiple_roots`].
pub struct RootPlacement<'a> {
    /// Maximum number of occurrences allowed in the model.
    pub max_occurrences: usize,
    /// Count of already-admitted entities in the model.
    pub admitted: &'a mut u64,
    /// Operation label passed to [`cadmpeg_core::decode::DecodeContext::admit_entities`].
    pub label: &'static str,
}

impl CadIr {
    /// The root definition of a document that holds a model (§8.1), stated
    /// here where it is absent: [`Self::root_definition`]. A container decode
    /// holds no model records, so it states none and returns `None`.
    pub fn state_root_definition(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        id: ProductDefinitionId,
        document: ExternalDocument,
    ) -> Result<Option<&mut ProductDefinition>, cadmpeg_core::CodecError> {
        if ctx.container_only() {
            return Ok(None);
        }
        self.root_definition(ctx, id, document).map(Some)
    }

    /// States the root definition (§8.1) and returns it: the first
    /// definition stored in the root file, or else a new one with `id` and
    /// the identities `document` the root file records about itself. The
    /// root then owns every body that no definition owns or shows for an
    /// instance: what the file holds at its top. A later call gives it the
    /// bodies added since. A new root is charged to `ctx` as one entity, so a
    /// decoder that then admits its entity total counts it as admitted.
    pub fn root_definition(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        id: ProductDefinitionId,
        document: ExternalDocument,
    ) -> Result<&mut ProductDefinition, cadmpeg_core::CodecError> {
        let definitions = &self.model.product_definitions;
        let held: std::collections::BTreeSet<&str> = definitions
            .iter()
            .flat_map(ProductDefinition::listed_bodies)
            .map(BodyId::as_str)
            .collect();
        let bodies: Vec<BodyId> = self
            .geometry
            .bodies
            .iter()
            .filter(|body| !held.contains(body.id.as_str()))
            .map(|body| body.id.clone())
            .collect();
        let index = match definitions.iter().position(ProductDefinition::is_root) {
            Some(index) => index,
            None => {
                ctx.charge_entities(1, "root product definition")?;
                self.model
                    .product_definitions
                    .push(ProductDefinition::root(id, document));
                self.model.product_definitions.len() - 1
            }
        };
        let root = &mut self.model.product_definitions[index];
        root.bodies.extend(bodies);
        Ok(root)
    }

    /// Places multiple top-level `roots` under a synthetic root definition
    /// with identity occurrences (§8.1), stopping when
    /// `self.model.occurrences.len() >= placement.max_occurrences`. Returns the
    /// slot of the first unplaced root if stopped.
    pub fn place_multiple_roots(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        document_id: ProductDefinitionId,
        roots: &[ProductDefinitionId],
        placement: &mut RootPlacement<'_>,
        mut occurrence_id: impl FnMut(usize) -> OccurrenceId,
    ) -> Result<Option<usize>, cadmpeg_core::CodecError> {
        let mut document = ProductDefinition::root(document_id, ExternalDocument::default());
        let mut stopped_at = None;
        for (slot, root) in roots.iter().enumerate() {
            if self.model.occurrences.len() >= placement.max_occurrences {
                stopped_at = Some(slot);
                break;
            }
            let id = occurrence_id(slot);
            self.model.occurrences.push(Occurrence::new(
                id.clone(),
                root.clone(),
                Some(Transform::identity()),
            ));
            document.occurrences.push(id);
            ctx.admit_entities(
                cadmpeg_core::decode::u64_from_index(self.entity_count()),
                placement.admitted,
                placement.label,
            )?;
        }
        self.model.product_definitions.push(document);
        Ok(stopped_at)
    }

    /// States each tessellation whose role is `Unresolved` as a display of
    /// `definition`: for a decoder whose stored meshes each display the
    /// geometry of the one definition its file holds at its top.
    pub fn display_unresolved_meshes(&mut self, definition: &ProductDefinitionId) {
        for mesh in &mut self.model.tessellations {
            if matches!(mesh.of, crate::tessellation::Meshed::Unresolved) {
                mesh.of = crate::tessellation::Meshed::Display {
                    definition: definition.clone(),
                };
            }
        }
    }
}
