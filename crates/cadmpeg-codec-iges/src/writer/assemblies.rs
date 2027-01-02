// SPDX-License-Identifier: Apache-2.0
//! Product definitions lowered to reusable IGES subfigures.

use super::{
    append_part, degrade, joined_parts, named_presentation, number, reference_marker,
    rigid_placement, with_references, writable_name, DirectoryColor, Entity, EntityStatus,
    Placement, Synthesis, WrittenPart,
};
use crate::loss::IgesLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceBinding;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::display::target_record;
use cadmpeg_ir::ids::{BodyId, Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::queries::body_reach::{BodyIndex, ReachedIds, UsedRecord};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet, HashMap};

struct Graph<'a> {
    definitions: BTreeMap<&'a ProductDefinitionId, &'a ProductDefinition>,
    occurrences: BTreeMap<&'a OccurrenceId, &'a Occurrence>,
    referenced: BTreeSet<&'a ProductDefinitionId>,
    owned: BTreeSet<&'a OccurrenceId>,
    order: Vec<&'a ProductDefinitionId>,
    /// The definitions that are written: each active root, and each one that
    /// a written Type 408 instance places.
    written: BTreeSet<&'a ProductDefinitionId>,
    depths: BTreeMap<&'a ProductDefinitionId, usize>,
}

impl<'a> Graph<'a> {
    fn new(ir: &'a CadIr) -> Result<Self, CodecError> {
        let mut graph = Self {
            definitions: BTreeMap::new(),
            occurrences: BTreeMap::new(),
            referenced: BTreeSet::new(),
            owned: BTreeSet::new(),
            order: Vec::new(),
            written: BTreeSet::new(),
            depths: BTreeMap::new(),
        };
        for definition in &ir.model.product_definitions {
            if graph
                .definitions
                .insert(&definition.id, definition)
                .is_some()
            {
                return Err(CodecError::malformed(format_args!(
                    "IGES duplicate definition {}",
                    definition.id
                )));
            }
        }
        for occurrence in &ir.model.occurrences {
            if graph
                .occurrences
                .insert(&occurrence.id, occurrence)
                .is_some()
            {
                return Err(CodecError::malformed(format_args!(
                    "IGES duplicate occurrence {}",
                    occurrence.id
                )));
            }
            if !graph.definitions.contains_key(&occurrence.prototype) {
                return Err(CodecError::malformed(format_args!(
                    "IGES occurrence {} names missing definition {}",
                    occurrence.id, occurrence.prototype
                )));
            }
            graph.referenced.insert(&occurrence.prototype);
        }
        let mut bodies = BTreeSet::new();
        for definition in graph.definitions.values() {
            for body in &definition.bodies {
                if !bodies.insert(body) {
                    return Err(CodecError::malformed(format_args!(
                        "IGES definition {} has the multiply owned body {body}",
                        definition.id
                    )));
                }
            }
            for occurrence in &definition.occurrences {
                if !graph.occurrences.contains_key(occurrence) || !graph.owned.insert(occurrence) {
                    return Err(CodecError::malformed(format_args!(
                        "IGES definition {} has missing or multiply owned occurrence {occurrence}",
                        definition.id
                    )));
                }
            }
        }
        let defs = &ir.model.product_definitions;
        let indices: BTreeMap<&ProductDefinitionId, usize> = defs
            .iter()
            .enumerate()
            .map(|(index, definition)| (&definition.id, index))
            .collect();
        let children_of = |node: usize| {
            defs[node]
                .occurrences
                .iter()
                .map(|occ| indices[&graph.occurrences[occ].prototype])
        };
        let found = cadmpeg_core::graph::cycles(defs.len(), children_of);
        if let Some(set) = found.sets.first() {
            return Err(CodecError::malformed(format_args!(
                "IGES definition cycle at {}",
                defs[set[0]].id
            )));
        }
        let order = cadmpeg_core::graph::dependency_order(defs.len(), children_of, |node| node);
        for node in order {
            let definition = &defs[node];
            let depth = definition
                .occurrences
                .iter()
                .map(|occ| {
                    let proto = &graph.occurrences[occ].prototype;
                    graph.depths[proto] + 1
                })
                .max()
                .unwrap_or(0);
            if depth >= crate::native::MAX_PRODUCT_OCCURRENCE_DEPTH {
                return Err(CodecError::NotImplemented(format!(
                    "IGES definition {} exceeds the reader subfigure nesting bound",
                    definition.id
                )));
            }
            graph.depths.insert(&definition.id, depth);
            graph.order.push(&definition.id);
        }
        let mut pending = graph
            .definitions
            .values()
            .filter(|definition| {
                !graph.referenced.contains(&definition.id) && definition.active != Some(false)
            })
            .map(|definition| &definition.id)
            .collect::<Vec<_>>();
        pending.extend(
            ir.model
                .occurrences
                .iter()
                .filter(|occurrence| {
                    !graph.owned.contains(&occurrence.id) && graph.is_instance(occurrence)
                })
                .map(|occurrence| &occurrence.prototype),
        );
        while let Some(id) = pending.pop() {
            if graph.written.insert(id) {
                let children = graph.definitions[id].occurrences.iter();
                let children = children.map(|child| graph.occurrences[child]);
                pending.extend(
                    children
                        .filter(|child| graph.is_instance(child))
                        .map(|child| &child.prototype),
                );
            }
        }
        Ok(graph)
    }

    /// Whether a Type 408 instance states an occurrence.
    fn is_instance(&self, occurrence: &Occurrence) -> bool {
        self.is_active(occurrence)
            && subfigure_placement(occurrence.transform.unwrap_or_default()).is_some()
    }

    fn is_active(&self, occurrence: &Occurrence) -> bool {
        occurrence.suppressed != Some(true)
            && self.definitions[&occurrence.prototype].active != Some(false)
    }
}

pub(super) fn synthesize(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Synthesis, CodecError> {
    let mut metadata = metadata_losses(ir);
    if ir.model.occurrences.is_empty() && ir.model.product_definitions.len() <= 1 {
        let mut synthesis = degrade::synthesize_dropping(ctx, token, ir, version)?;
        synthesis.losses.append(&mut metadata);
        return Ok(synthesis);
    }
    let graph = Graph::new(ir)?;
    let mut writer = AssemblyWriter {
        ctx,
        token,
        version,
        graph,
        records: BodyRecords::new(ctx, ir)?,
        bindings: ByRecord::new(&ir.model.appearance_bindings, |binding| {
            target_record(&binding.target.entity)
        }),
        attributes: ByRecord::new(&ir.model.attributes, |attribute| {
            attributed_record(&attribute.target.entity)
        }),
        part_document: {
            let mut document = ir.clone();
            document.model.appearance_bindings = Vec::new();
            document.model.attributes = Vec::new();
            document
        },
        part: WrittenPart {
            entities: Vec::new(),
            presentations: BTreeMap::new(),
            minimum_resolution: ir.tolerances.linear.get(),
            losses: metadata,
        },
        definitions: BTreeMap::new(),
        depths: BTreeMap::new(),
        split_bodies: BTreeMap::new(),
    };
    for id in writer.graph.order.clone() {
        let definition = writer.graph.definitions[id];
        if !writer.graph.written.contains(id) {
            if !writer.graph.referenced.contains(id) {
                writer.part.losses.push(
                    IgesLossCode::WriterSuppressedOccurrenceOmitted
                        .note(format!("definition {id} is not active and is not written")),
                );
            }
            continue;
        }
        let mut members = writer.bodies(&definition.bodies, Some(Transform::identity()), false)?;
        let mut depth = 0;
        for child in &definition.occurrences {
            let occurrence = writer.graph.occurrences[child];
            let children = writer.occurrence(occurrence)?;
            if children
                .iter()
                .any(|&index| writer.part.entities[index].type_code == 408)
            {
                depth = depth.max(writer.depths[&occurrence.prototype] + 1);
            }
            members.extend(children);
        }
        if !writer.graph.referenced.contains(id) {
            continue;
        }
        writer.depend(&members);
        let name = definition
            .label
            .as_deref()
            .or(definition.source_name.as_deref());
        let name = match name {
            Some(name) if writable_name(name) => name.to_owned(),
            other => {
                if other.is_some() {
                    writer.part.losses.push(
                        IgesLossCode::WriterAssemblyNameNotRepresented
                            .note(format!("definition {id} name is not printable ASCII")),
                    );
                }
                id.as_str().to_owned()
            }
        };
        let name = if writable_name(&name) {
            name
        } else {
            "SUBFIG".into()
        };
        let mut parameters = format!("{depth},{}H{name},{}", name.len(), members.len());
        for member in members {
            parameters.push(',');
            parameters.push_str(&reference_marker(member));
        }
        parameters.push(';');
        let index = writer.part.entities.len();
        writer.part.entities.push(Entity {
            type_code: 308,
            form: 0,
            label: "SUBFIG",
            status: EntityStatus::Definition,
            parameter_body: parameters.into_bytes(),
            transform: None,
            restates: vec![id.as_str().to_owned()],
            spline_claims: None,
        });
        writer.definitions.insert(id, index);
        writer.depths.insert(id, depth);
    }
    for occurrence in &ir.model.occurrences {
        if !writer.graph.owned.contains(&occurrence.id) {
            writer.occurrence(occurrence)?;
        }
    }
    let reached = writer.records.of(ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| &definition.bodies));
    let free = ir.geometry.subset(|id| !reached.contains(id));
    writer.geometry(free)?;
    let mut synthesis = joined_parts(ctx, token, ir, vec![writer.part], version)?;
    synthesis.split_bodies = writer.split_bodies;
    Ok(synthesis)
}

struct AssemblyWriter<'a, 'c> {
    ctx: &'a DecodeContext<'c>,
    token: NativeToken,
    version: crate::IgesVersion,
    graph: Graph<'a>,
    records: BodyRecords<'a>,
    bindings: ByRecord<'a, AppearanceBinding>,
    attributes: ByRecord<'a, SourceAttribute>,
    /// The document with the geometry of the bodies in hand, and the
    /// appearance bindings and attributes of its records.
    part_document: CadIr,
    part: WrittenPart,
    definitions: BTreeMap<&'a ProductDefinitionId, usize>,
    depths: BTreeMap<&'a ProductDefinitionId, usize>,
    split_bodies: BTreeMap<BodyId, BodyId>,
}

impl<'a> AssemblyWriter<'a, '_> {
    /// Writes `geometry` and returns the entities that no other of its
    /// entities names. The others state parts of these.
    fn geometry(&mut self, geometry: Topology) -> Result<Vec<usize>, CodecError> {
        self.part_document.model.appearance_bindings = self.bindings.of(&geometry);
        self.part_document.model.attributes = self.attributes.of(&geometry);
        self.part_document.geometry = geometry;
        let parts =
            degrade::parts_dropping(self.ctx, self.token, &self.part_document, self.version)?;
        self.part.losses.extend(parts.losses);
        self.split_bodies.extend(parts.split_bodies);
        let start = self.part.entities.len();
        for mut part in parts.parts {
            self.part.minimum_resolution =
                self.part.minimum_resolution.max(part.minimum_resolution);
            self.part.losses.append(&mut part.losses);
            append_part(&mut self.part.entities, &mut self.part.presentations, part)?;
        }
        let mut named = BTreeSet::new();
        for entity in &self.part.entities[start..] {
            with_references(&entity.parameter_body, |index| {
                named.insert(index);
                Ok(reference_marker(index))
            })?;
        }
        Ok((start..self.part.entities.len())
            .filter(|index| {
                !named.contains(index)
                    && !self.part.entities[*index].status.is_physically_dependent()
            })
            .collect())
    }

    fn bodies(
        &mut self,
        bodies: &'a [BodyId],
        transform: Option<Transform>,
        blank: bool,
    ) -> Result<Vec<usize>, CodecError> {
        if bodies.is_empty() {
            return Ok(Vec::new());
        }
        let mut placed = self.records.subset(bodies);
        let mut refused = BTreeSet::new();
        for body in &mut placed.bodies {
            let composed =
                transform.and_then(|t| t.compose(body.transform.unwrap_or_default()).ok());
            match composed {
                Some(transform) => body.transform = Some(transform),
                None => {
                    refused.insert(body.id.clone());
                    self.part
                        .losses
                        .push(IgesLossCode::WriterOccurrenceOmitted.note(format!(
                            "body {} occurrence placement is not finite",
                            body.id
                        )));
                }
            }
        }
        if !refused.is_empty() {
            let reached = self
                .records
                .of(bodies.iter().filter(|id| !refused.contains(*id)));
            placed = placed.subset(|id| reached.contains(id));
        }
        let members = self.geometry(placed)?;
        if blank {
            self.blank(&members);
        }
        Ok(members)
    }

    fn depend(&mut self, members: &[usize]) {
        for &index in members {
            self.part.entities[index].status = match self.part.entities[index].status {
                EntityStatus::LogicallyDependent => EntityStatus::BothDependent,
                EntityStatus::Independent => EntityStatus::PhysicallyDependent,
                other => other,
            };
        }
    }

    fn blank(&mut self, members: &[usize]) {
        for &index in members {
            self.part
                .presentations
                .entry(index)
                .or_insert_with(|| named_presentation(None, (DirectoryColor::Standard(0), None)))
                .visible = Some(false);
        }
    }

    /// Whether the model does not hold an occurrence, with its loss.
    fn omits(&mut self, occurrence: &Occurrence) -> bool {
        let omitted = !self.graph.is_active(occurrence);
        if omitted {
            self.part.losses.push(
                IgesLossCode::WriterSuppressedOccurrenceOmitted.note(format!(
                    "occurrence {} is suppressed or places an inactive definition, and is not \
                     written",
                    occurrence.id
                )),
            );
        }
        omitted
    }

    fn occurrence(&mut self, occurrence: &Occurrence) -> Result<Vec<usize>, CodecError> {
        if self.omits(occurrence) {
            return Ok(Vec::new());
        }
        let blank = occurrence.visible == Some(false);
        if occurrence.transform.is_none() {
            self.part.losses.extend(
                cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                    "IGES",
                    "places occurrences without a stated placement at the origin",
                    std::iter::once(occurrence.id.as_str()),
                ),
            );
        }
        let transform = occurrence.transform.unwrap_or_default();
        let Some((rotation, translation, scale)) = subfigure_placement(transform) else {
            self.part.losses.push(IgesLossCode::WriterOccurrenceFlattened.note(format!(
                "occurrence {} placement is not a proper uniform similarity; bodies are written in place without subfigure links",
                occurrence.id
            )));
            if occurrence.name.is_some() {
                self.part
                    .losses
                    .push(IgesLossCode::WriterAssemblyNameNotRepresented.note(format!(
                        "flattened occurrence {} has no instance entity for its name",
                        occurrence.id
                    )));
            }
            return self.flatten(&occurrence.prototype, Some(transform), blank);
        };
        let definition = self.definitions[&occurrence.prototype];
        let index = self.part.entities.len();
        self.part.entities.push(Entity {
            type_code: 408,
            form: 0,
            label: "INSTANCE",
            status: EntityStatus::Independent,
            parameter_body: format!(
                "{},{},{},{},{};",
                reference_marker(definition),
                number(translation[0]),
                number(translation[1]),
                number(translation[2]),
                number(scale)
            )
            .into_bytes(),
            transform: Some(rotation),
            restates: vec![occurrence.id.as_str().to_owned()],
            spline_claims: None,
        });
        if occurrence
            .name
            .as_deref()
            .is_some_and(|name| !writable_name(name))
        {
            self.part
                .losses
                .push(IgesLossCode::WriterAssemblyNameNotRepresented.note(format!(
                    "occurrence {} name is not printable ASCII",
                    occurrence.id
                )));
        }
        let mut presentation = named_presentation(
            occurrence.name.as_deref(),
            (DirectoryColor::Standard(0), None),
        );
        presentation.visible = blank.then_some(false);
        self.part.presentations.insert(index, presentation);
        Ok(vec![index])
    }

    fn flatten(
        &mut self,
        id: &ProductDefinitionId,
        transform: Option<Transform>,
        blank: bool,
    ) -> Result<Vec<usize>, CodecError> {
        let _nesting = self.ctx.enter_nested("iges_writer_flatten")?;
        let definition = self.graph.definitions[id];
        let mut members = self.bodies(&definition.bodies, transform, blank)?;
        for child in &definition.occurrences {
            let occurrence = self.graph.occurrences[child];
            if self.omits(occurrence) {
                continue;
            }
            self.part.losses.push(IgesLossCode::WriterOccurrenceFlattened.note(format!(
                "occurrence {} of definition {} is written without subfigure links below flattened definition {id}",
                occurrence.id, occurrence.prototype
            )));
            if occurrence.name.is_some() {
                self.part
                    .losses
                    .push(IgesLossCode::WriterAssemblyNameNotRepresented.note(format!(
                        "flattened occurrence {} has no instance entity for its name",
                        occurrence.id
                    )));
            }
            if occurrence.transform.is_none() {
                self.part.losses.extend(
                    cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable.note(
                        "IGES",
                        "places occurrences without a stated placement at the origin",
                        std::iter::once(occurrence.id.as_str()),
                    ),
                );
            }
            let transform =
                transform.and_then(|t| t.compose(occurrence.transform.unwrap_or_default()).ok());
            let blank = blank || occurrence.visible == Some(false);
            members.extend(self.flatten(&occurrence.prototype, transform, blank)?);
        }
        Ok(members)
    }
}

/// The entries of one arena by the record that each names. A part of a model
/// is written with those of its records, so that the cost of a part does not
/// grow with the entries for the rest.
struct ByRecord<'a, T> {
    all: &'a [T],
    positions: HashMap<&'a str, Vec<usize>>,
}

impl<'a, T: Clone> ByRecord<'a, T> {
    fn new(all: &'a [T], record: impl Fn(&'a T) -> Option<&'a Identity>) -> Self {
        let mut positions = HashMap::<_, Vec<_>>::new();
        for (position, entry) in all.iter().enumerate() {
            if let Some(record) = record(entry) {
                positions.entry(record.as_str()).or_default().push(position);
            }
        }
        Self { all, positions }
    }

    /// The entries that name a record of `geometry`, in their order.
    fn of(&self, geometry: &Topology) -> Vec<T> {
        let mut held = (geometry.identities())
            .filter_map(|id| self.positions.get(id))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        held.sort_unstable();
        // `identities` repeats the id of each record that shares it.
        held.dedup();
        held.into_iter().map(|at| self.all[at].clone()).collect()
    }
}

/// The identity of the topology or carrier record that `target` names.
fn attributed_record(target: &AttributeTarget) -> Option<&Identity> {
    Some(match target {
        AttributeTarget::Body(id) => id.as_ref(),
        AttributeTarget::Region(id) => id.as_ref(),
        AttributeTarget::Shell(id) => id.as_ref(),
        AttributeTarget::Face(id) => id.as_ref(),
        AttributeTarget::Loop(id) => id.as_ref(),
        AttributeTarget::Coedge(id) => id.as_ref(),
        AttributeTarget::Edge(id) => id.as_ref(),
        AttributeTarget::Vertex(id) => id.as_ref(),
        AttributeTarget::Surface(id) => id.as_ref(),
        AttributeTarget::Curve(id) => id.as_ref(),
        AttributeTarget::Point(id) => id.as_ref(),
        AttributeTarget::Record { id, .. } => id,
        AttributeTarget::Document
        | AttributeTarget::Feature(_)
        | AttributeTarget::Sketch(_)
        | AttributeTarget::Parameter(_)
        | AttributeTarget::ProductDefinition(_)
        | AttributeTarget::Occurrence(_)
        | AttributeTarget::Tessellation(_)
        | AttributeTarget::Pmi(_)
        | AttributeTarget::Drawing(_)
        | AttributeTarget::Configuration(_) => return None,
    })
}

/// The geometry records that each body uses.
struct BodyRecords<'a> {
    index: BodyIndex<'a>,
    /// The records that a carrier names.
    support: BTreeMap<&'a str, BTreeSet<String>>,
}

impl<'a> BodyRecords<'a> {
    fn new(ctx: &DecodeContext<'_>, ir: &'a CadIr) -> Result<Self, CodecError> {
        let mut support = BTreeMap::new();
        macro_rules! links {
            ($($arena:ident),*) => {$(
                for record in &ir.geometry.$arena {
                    let mut names = BTreeSet::new();
                    record.visit_references(ctx, &mut |id| {
                        names.insert(id.to_owned());
                        Ok(())
                    })?;
                    support.insert(record.id.as_str(), names);
                }
            )*};
        }
        links!(
            curves,
            surfaces,
            pcurves,
            procedural_curves,
            procedural_surfaces
        );
        Ok(Self {
            index: BodyIndex::new(&ir.geometry),
            support,
        })
    }

    /// The records that `bodies` use, in the order of their arenas.
    fn subset(&self, bodies: &'a [BodyId]) -> Topology {
        self.index.subset(&self.of(bodies))
    }

    fn of<'s>(&'s self, bodies: impl IntoIterator<Item = &'a BodyId>) -> ReachedIds<'s> {
        let mut reached: ReachedIds<'s> = ReachedIds::default();
        for body in bodies {
            reached.extend(self.index.reach(UsedRecord::Body(body)));
        }
        let mut pending = reached.iter().copied().collect::<Vec<_>>();
        while let Some(id) = pending.pop() {
            for name in self.support.get(id).into_iter().flatten() {
                if reached.insert(name) {
                    pending.push(name);
                }
            }
        }
        reached
    }
}

fn subfigure_placement(transform: Transform) -> Option<(Placement, [FiniteReal; 3], FiniteReal)> {
    let rows = transform.affine_rows();
    let scale = rows[0][0].hypot(rows[1][0]).hypot(rows[2][0]);
    if scale <= 0.0 || !scale.is_finite() {
        return None;
    }
    let mut rotation = rows;
    for row in &mut rotation {
        for coefficient in &mut row[..3] {
            *coefficient /= scale;
        }
        row[3] = 0.0;
    }
    let rotation = rigid_placement(Transform::affine(rotation)?)?;
    if rotation.reflected {
        return None;
    }
    let mut translation = [FiniteReal::new(0.0)?; 3];
    for (axis, value) in translation.iter_mut().enumerate() {
        *value = FiniteReal::new(
            (0..3)
                .map(|i| rotation.rows[i][axis].get() * rows[i][3])
                .sum(),
        )?;
    }
    Some((rotation, translation, FiniteReal::new(scale)?))
}

fn metadata_losses(ir: &CadIr) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let placed = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect::<BTreeSet<_>>();
    for definition in &ir.model.product_definitions {
        let mut fields = Vec::new();
        macro_rules! field {
            ($($field:ident),*) => {$(if definition.$field.is_some() { fields.push(stringify!($field)); })*};
        }
        field!(
            kind,
            description,
            part_number,
            title,
            generated_from,
            representations,
            default_representation,
            units,
            general_tolerance,
            unstated
        );
        if !definition.bom_properties.is_empty() {
            fields.push("bom_properties");
        }
        if !definition.instance_bodies.is_empty() {
            fields.push("instance_bodies");
        }
        match &definition.storage {
            Storage::External(_) => fields.push("storage.external"),
            Storage::File { document, source } => {
                if *document != cadmpeg_ir::ExternalDocument::default() {
                    fields.push("storage.document");
                }
                if source.is_some() {
                    fields.push("storage.source");
                }
            }
            Storage::Embedded => {}
        }
        if definition.active == Some(false) {
            fields.push("active");
        }
        if !placed.contains(&definition.id) {
            if definition.source_name.is_some() {
                fields.push("source_name");
            }
            if definition.label.is_some() {
                fields.push("label");
            }
        } else if definition.label.is_some() && definition.source_name.is_some() {
            fields.push("source_name");
        }
        if !fields.is_empty() {
            losses.push(
                IgesLossCode::WriterProductMetadataNotRepresented.note(format!(
                    "definition {} has no subfigure fields for {}",
                    definition.id,
                    fields.join(", ")
                )),
            );
        }
    }
    for occurrence in &ir.model.occurrences {
        let mut fields = Vec::new();
        if occurrence.excluded_from_bom.is_some() {
            fields.push("excluded_from_bom");
        }
        if occurrence.representation.is_some() {
            fields.push("representation");
        }
        if !occurrence.overrides.is_empty() {
            fields.push("overrides");
        }
        if !fields.is_empty() {
            losses.push(
                IgesLossCode::WriterProductMetadataNotRepresented.note(format!(
                    "occurrence {} has no subfigure fields for {}",
                    occurrence.id,
                    fields.join(", ")
                )),
            );
        }
    }
    losses
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_service_context;
    use cadmpeg_ir::appearance::AppearanceTarget;

    fn id(key: &str) -> ProductDefinitionId {
        format!("test:model:product-definition#{key}")
            .try_into()
            .unwrap()
    }

    fn occurrence_id(key: &str) -> OccurrenceId {
        format!("test:model:occurrence#{key}").try_into().unwrap()
    }

    #[test]
    fn a_part_takes_the_entries_of_its_records() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let faces = [0, 1].map(|at| ir.geometry.faces[at].id.clone());
        for (ordinal, face) in [&faces[1], &faces[0], &faces[1]].into_iter().enumerate() {
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                format!("test:model:appearance-binding#{ordinal}")
                    .try_into()
                    .unwrap(),
                AppearanceTarget::Face(face.clone()),
                "test:model:appearance#red".try_into().unwrap(),
            ));
        }
        let bindings = ByRecord::new(&ir.model.appearance_bindings, |binding| {
            target_record(&binding.target.entity)
        });
        let mut part = ir.geometry.clone();
        part.faces.retain(|face| face.id == faces[1]);
        part.faces.push(part.faces[0].clone());
        assert_eq!(
            bindings.of(&part),
            [0, 2].map(|at| ir.model.appearance_bindings[at].clone())
        );
    }

    #[test]
    fn cycles_missing_prototypes_and_missing_occurrences_are_malformed() {
        for defect in 0..3 {
            let mut ir = CadIr::empty();
            let mut definition = ProductDefinition::new(id("part"), Storage::Embedded);
            definition.occurrences.push(occurrence_id("child"));
            ir.model.product_definitions.push(definition);
            if defect != 2 {
                ir.model.occurrences.push(Occurrence::new(
                    occurrence_id("child"),
                    id(if defect == 0 { "part" } else { "absent" }),
                    None,
                ));
            }
            with_service_context(&[], |_ctx| match Graph::new(&ir) {
                Err(CodecError::Malformed(_)) => {}
                Err(other) => panic!("wrong refusal: {other}"),
                Ok(_) => panic!("defective graph admitted"),
            });
        }
    }
}
