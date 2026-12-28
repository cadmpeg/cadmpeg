// SPDX-License-Identifier: Apache-2.0
//! Counts of the native records of one file. Each arena is read once.

use std::collections::HashSet;

use cadmpeg_ir::report::decode::Coverage;

use crate::coverage as key;
use crate::entity_table::{EntityValuePacket, ReferenceSignaturePrefix};
use crate::legacy_entity::CatiaLegacyIdentityLead;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::{
    CatiaEntitySuffixFraming, CatiaLegacySchemaProgramBoundary, CatiaLegacyValue, CatiaNative,
};
use crate::object_graph::ModelingGraphScope;

#[derive(Default)]
pub(super) struct ObjectRecords {
    pub(super) records: usize,
    pub(super) unscoped_graphs: usize,
    pub(super) unscoped_records: usize,
    storage_links: usize,
    unresolved_storage_links: usize,
    pub(super) references: usize,
    pub(super) resolved_references: usize,
    pub(super) null_references: usize,
}

impl ObjectRecords {
    pub(super) fn count(native: &CatiaNative, scope: &ModelingGraphScope) -> Self {
        let mut counts = Self::default();
        for graph in &native.object_graphs {
            counts.records += graph.records.len();
            if !scope.contains(graph.id.as_str()) {
                counts.unscoped_graphs += 1;
                counts.unscoped_records += graph.records.len();
            }
            for record in &graph.records {
                if record.storage_record().is_some() {
                    counts.storage_links += 1;
                } else if record.storage_ref().is_some_and(|stored| stored != 0) {
                    counts.unresolved_storage_links += 1;
                }
                counts.references += record.references.len();
                for reference in &record.references {
                    counts.resolved_references += usize::from(reference.target().is_some());
                    counts.null_references += usize::from(reference.is_null());
                }
            }
        }
        counts
    }

    pub(super) fn unresolved_references(&self) -> usize {
        self.references - self.resolved_references - self.null_references
    }

    pub(super) fn record(&self, coverage: &mut Coverage) {
        coverage.extend([
            (key::DECODED_OBJECT_RECORD_COUNT, self.records),
            (
                key::RETAINED_UNSCOPED_OBJECT_GRAPH_COUNT,
                self.unscoped_graphs,
            ),
            (
                key::RETAINED_UNSCOPED_OBJECT_RECORD_COUNT,
                self.unscoped_records,
            ),
            (key::DECODED_STORAGE_RECORD_LINK_COUNT, self.storage_links),
            (
                key::UNRESOLVED_STORAGE_RECORD_COUNT,
                self.unresolved_storage_links,
            ),
            (key::DECODED_OBJECT_RECORD_REFERENCE_COUNT, self.references),
            (
                key::DECODED_RESOLVED_OBJECT_RECORD_REFERENCE_COUNT,
                self.resolved_references,
            ),
            (
                key::DECODED_NULL_OBJECT_RECORD_REFERENCE_COUNT,
                self.null_references,
            ),
            (
                key::UNRESOLVED_OBJECT_RECORD_REFERENCE_COUNT,
                self.unresolved_references(),
            ),
        ]);
    }
}

#[derive(Default)]
struct ParallelReferences {
    tables: usize,
    rows: usize,
    matched_rows: usize,
    columns: usize,
    classified_columns: usize,
    cells: usize,
    resolved_cells: usize,
    null_cells: usize,
    classified_cells: usize,
}

#[derive(Default)]
pub(super) struct DesignObjects {
    objects: usize,
    pub(super) fields: usize,
    pub(super) classified: usize,
    pub(super) relations: usize,
    pub(super) unowned_relations: usize,
    pub(super) same_object_relations: usize,
    pub(super) reflexive_relations: usize,
    pub(super) owner_links: usize,
    pub(super) unresolved_owners: usize,
    parallel: ParallelReferences,
}

impl DesignObjects {
    pub(super) fn count(native: &CatiaNative) -> Self {
        let mut counts = Self::default();
        for object in &native.design_objects {
            counts.objects += 1;
            counts.fields += object.fields.len();
            counts.classified +=
                usize::from(object.owner_class.is_some() || !object.field_classes.is_empty());
            counts.owner_links += usize::from(object.owner_design_object.is_some());
            counts.unresolved_owners += usize::from(object.owner_record.is_none());
            counts.relations += object.relations.len();
            for relation in &object.relations {
                let target = relation.target_design_object.as_deref();
                counts.unowned_relations += usize::from(target.is_none());
                counts.same_object_relations += usize::from(target == Some(object.id.as_str()));
                counts.reflexive_relations +=
                    usize::from(relation.source_field == relation.target_field);
            }
            let Some(table) = &object.parallel_reference_table else {
                continue;
            };
            let parallel = &mut counts.parallel;
            parallel.tables += 1;
            parallel.rows += table.rows().len();
            parallel.columns += table.columns().len();
            for column in table.columns() {
                parallel.classified_columns += usize::from(column.field_class.is_some());
            }
            for row in table.rows() {
                parallel.matched_rows += usize::from(row.matching_design_object.is_some());
                parallel.cells += row.cells.len();
                for cell in &row.cells {
                    parallel.resolved_cells += usize::from(cell.field().is_some());
                    parallel.null_cells += usize::from(cell.is_null());
                    parallel.classified_cells += usize::from(cell.field_class().is_some());
                }
            }
        }
        counts
    }

    pub(super) fn record(&self, coverage: &mut Coverage) {
        let parallel = &self.parallel;
        coverage.extend([
            (key::DECODED_DESIGN_OBJECT_COUNT, self.objects),
            (key::DECODED_DESIGN_FIELD_COUNT, self.fields),
            (key::CLASSIFIED_DESIGN_OBJECT_COUNT, self.classified),
            (key::DECODED_DESIGN_OBJECT_RELATION_COUNT, self.relations),
            (
                key::DECODED_DESIGN_UNOWNED_FIELD_RELATION_COUNT,
                self.unowned_relations,
            ),
            (
                key::DECODED_DESIGN_SAME_OBJECT_RELATION_COUNT,
                self.same_object_relations,
            ),
            (
                key::DECODED_DESIGN_REFLEXIVE_FIELD_RELATION_COUNT,
                self.reflexive_relations,
            ),
            (
                key::DECODED_DESIGN_OBJECT_OWNER_LINK_COUNT,
                self.owner_links,
            ),
            (key::UNRESOLVED_DESIGN_OWNER_COUNT, self.unresolved_owners),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_TABLE_COUNT,
                parallel.tables,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT,
                parallel.rows,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_MATCHED_ROW_COUNT,
                parallel.matched_rows,
            ),
            (
                key::UNMATCHED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT,
                parallel.rows - parallel.matched_rows,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT,
                parallel.columns,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_COLUMN_COUNT,
                parallel.classified_columns,
            ),
            (
                key::UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT,
                parallel.columns - parallel.classified_columns,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
                parallel.cells,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_RESOLVED_CELL_COUNT,
                parallel.resolved_cells,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_NULL_CELL_COUNT,
                parallel.null_cells,
            ),
            (
                key::UNRESOLVED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
                parallel.cells - parallel.resolved_cells - parallel.null_cells,
            ),
            (
                key::DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_CELL_COUNT,
                parallel.classified_cells,
            ),
            (
                key::UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
                parallel.cells - parallel.classified_cells,
            ),
        ]);
    }
}

#[derive(Default)]
pub(super) struct LegacyRuns {
    pub(super) identities: usize,
    pub(super) lead_81: usize,
    pub(super) lead_82: usize,
    pub(super) lead_83: usize,
    pub(super) lead_84: usize,
    pub(super) lead_e5: usize,
    pub(super) lead_fd: usize,
    pub(super) schema_programs: usize,
    vendor_footer_programs: usize,
    directory_bound_programs: usize,
    pub(super) schema_identifiers: usize,
    pub(super) fields: usize,
    pub(super) text_fields: usize,
    pub(super) relations: usize,
    pub(super) synchronous: usize,
    pub(super) asynchronous: usize,
    pub(super) typed_values: usize,
    pub(super) named_values: usize,
}

impl LegacyRuns {
    pub(super) fn count(native: &CatiaNative) -> Self {
        let mut counts = Self::default();
        for run in &native.legacy_entity_runs {
            counts.identities += run.identities.len();
            for identity in &run.identities {
                *match identity.lead {
                    CatiaLegacyIdentityLead::Lead81 => &mut counts.lead_81,
                    CatiaLegacyIdentityLead::Lead82 => &mut counts.lead_82,
                    CatiaLegacyIdentityLead::Lead83 => &mut counts.lead_83,
                    CatiaLegacyIdentityLead::Lead84 => &mut counts.lead_84,
                    CatiaLegacyIdentityLead::LeadE5 => &mut counts.lead_e5,
                    CatiaLegacyIdentityLead::LeadFd => &mut counts.lead_fd,
                } += 1;
            }
            if let Some(program) = &run.schema_program {
                counts.schema_programs += 1;
                counts.schema_identifiers += program.identifiers.len();
                match program.boundary {
                    CatiaLegacySchemaProgramBoundary::VendorFooter => {
                        counts.vendor_footer_programs += 1;
                    }
                    CatiaLegacySchemaProgramBoundary::StreamDirectory => {
                        counts.directory_bound_programs += 1;
                    }
                }
            }
            counts.fields += run.fields.len();
            for field in &run.fields {
                match &field.value {
                    Some(CatiaLegacyValue::Text { .. }) => counts.text_fields += 1,
                    Some(CatiaLegacyValue::Integer { value })
                        if field.role.as_deref() == Some("synchrone") =>
                    {
                        counts.synchronous += usize::from(*value == 1);
                        counts.asynchronous += usize::from(*value == 0);
                    }
                    _ => {}
                }
            }
            counts.relations += run.relations.len();
            counts.typed_values += run.typed_values.len();
            for value in &run.typed_values {
                counts.named_values += usize::from(value.name.is_some());
            }
        }
        counts
    }

    pub(super) fn record(&self, coverage: &mut Coverage) {
        coverage.extend([
            (key::DECODED_LEGACY_ENTITY_IDENTITY_COUNT, self.identities),
            (
                key::DECODED_LEGACY_SCHEMA_PROGRAM_COUNT,
                self.schema_programs,
            ),
            (
                key::DECODED_LEGACY_VENDOR_FOOTER_SCHEMA_PROGRAM_COUNT,
                self.vendor_footer_programs,
            ),
            (
                key::DECODED_LEGACY_DIRECTORY_BOUND_SCHEMA_PROGRAM_COUNT,
                self.directory_bound_programs,
            ),
            (
                key::DECODED_LEGACY_SCHEMA_IDENTIFIER_COUNT,
                self.schema_identifiers,
            ),
            (key::DECODED_LEGACY_IDENTITY_LEAD_81_COUNT, self.lead_81),
            (key::DECODED_LEGACY_IDENTITY_LEAD_82_COUNT, self.lead_82),
            (key::DECODED_LEGACY_IDENTITY_LEAD_E5_COUNT, self.lead_e5),
            (key::DECODED_LEGACY_IDENTITY_LEAD_FD_COUNT, self.lead_fd),
            (key::DECODED_LEGACY_FIELD_COUNT, self.fields),
            (key::DECODED_LEGACY_TEXT_FIELD_COUNT, self.text_fields),
            (key::DECODED_LEGACY_TYPED_VALUE_COUNT, self.typed_values),
            (key::DECODED_LEGACY_NAMED_VALUE_COUNT, self.named_values),
            (key::DECODED_LEGACY_RELATION_COUNT, self.relations),
            (
                key::DECODED_LEGACY_SYNCHRONOUS_RELATION_COUNT,
                self.synchronous,
            ),
            (
                key::DECODED_LEGACY_ASYNCHRONOUS_RELATION_COUNT,
                self.asynchronous,
            ),
        ]);
    }
}

#[derive(Default)]
struct Signatures {
    of_atom_2: usize,
    instructions: usize,
}

#[derive(Default)]
struct Expressions {
    typed: usize,
    of_formulas: usize,
    referenced: usize,
}

#[derive(Default)]
struct FormulaClasses {
    outputs: usize,
    expressions: usize,
    candidates: usize,
    classified_candidates: usize,
}

#[derive(Default)]
pub(super) struct EntityRecords {
    pub(super) definition_selections: usize,
    pub(super) value_selections: usize,
    pub(super) value_fields: usize,
    pub(super) compact_packets: usize,
    pub(super) numeric_packets: usize,
    pub(super) layout_packets: usize,
    pub(super) e9_scalar_packets: usize,
    pub(super) numeric_pairs: usize,
    pub(super) signatures: usize,
    pub(super) signature_tokens: usize,
    signature_parts: Signatures,
    pub(super) relation_expressions: usize,
    expression_parts: Expressions,
    pub(super) formulas: usize,
    pub(super) resolved_outputs: usize,
    pub(super) null_outputs: usize,
    pub(super) dependencies: usize,
    pub(super) resolved_dependencies: usize,
    formula_classes: FormulaClasses,
    pub(super) escaped_word_suffixes: usize,
    pub(super) token_8149_suffixes: usize,
    pub(super) fixed_fe_f6_suffixes: usize,
    pub(super) paged_atom_suffixes: usize,
}

impl EntityRecords {
    pub(super) fn count(native: &CatiaNative, knowledge_expressions: &HashSet<String>) -> Self {
        let mut counts = Self::default();
        let mut expressions = Vec::new();
        let mut of_formulas = HashSet::new();
        for record in &native.entity_records {
            counts.definition_selections += record.definition_schema_selections.len();
            counts.value_selections += record.value_schema_selections.len();
            counts.numeric_pairs += usize::from(record.numeric_pair().is_some());
            counts.add_values(record);
            if let Some(signature) = &record.reference_signature {
                let (instructions, tokens) = signature.instruction_and_token_counts();
                counts.signatures += 1;
                counts.signature_tokens += tokens;
                counts.signature_parts.instructions += instructions;
                counts.signature_parts.of_atom_2 +=
                    usize::from(signature.prefix() == ReferenceSignaturePrefix::Atom2);
            }
            if let Some(expression) = &record.relation_expression {
                expressions.push(record.id.as_str());
                counts.expression_parts.typed += usize::from(expression.signature().is_some());
            }
            of_formulas.extend(counts.add_formula(record));
            match &record.suffix_framing {
                Some(CatiaEntitySuffixFraming::EscapedWord(_)) => counts.escaped_word_suffixes += 1,
                Some(CatiaEntitySuffixFraming::Token8149) => counts.token_8149_suffixes += 1,
                Some(CatiaEntitySuffixFraming::FixedFeF6 { .. }) => {
                    counts.fixed_fe_f6_suffixes += 1;
                }
                Some(CatiaEntitySuffixFraming::PagedAtomState01 { .. }) => {
                    counts.paged_atom_suffixes += 1;
                }
                None => {}
            }
        }
        counts.relation_expressions = expressions.len();
        counts.expression_parts.of_formulas = of_formulas.len();
        counts.expression_parts.referenced = expressions
            .into_iter()
            .filter(|id| of_formulas.contains(id) || knowledge_expressions.contains(*id))
            .count();
        counts
    }

    fn add_values(&mut self, record: &CatiaEntityRecord) {
        let owned_fields;
        let owned_packets;
        let (fields, packets) = if let Some(views) = record.cached_value_views() {
            views
        } else {
            owned_fields = record.value_fields();
            owned_packets = record.value_packets(&owned_fields);
            (owned_fields.as_slice(), owned_packets.as_slice())
        };
        self.value_fields += fields.len();
        for packet in packets {
            *match packet {
                EntityValuePacket::Compact { .. } => &mut self.compact_packets,
                EntityValuePacket::Numeric { .. } => &mut self.numeric_packets,
                EntityValuePacket::Layout { .. } => &mut self.layout_packets,
                EntityValuePacket::E9Scalar { .. } => &mut self.e9_scalar_packets,
            } += 1;
        }
    }

    /// Counts the formula of a record, and returns the id of its expression.
    fn add_formula<'n>(&mut self, record: &'n CatiaEntityRecord) -> Option<&'n str> {
        let formula = record.formula_relation()?;
        self.formulas += 1;
        let output = &formula.output_entity.reference;
        self.resolved_outputs += usize::from(output.entity().is_some());
        self.null_outputs += usize::from(output.is_null());
        self.formula_classes.outputs += usize::from(output.class_name().is_some());
        let expression = &formula.expression_entity.reference;
        self.formula_classes.expressions += usize::from(expression.class_name().is_some());
        self.dependencies += formula.parameter_dependencies.len();
        for dependency in &formula.parameter_dependencies {
            self.resolved_dependencies += usize::from(dependency.candidates.len() == 1);
            self.formula_classes.candidates += dependency.candidates.len();
            for candidate in &dependency.candidates {
                self.formula_classes.classified_candidates +=
                    usize::from(candidate.class_name().is_some());
            }
        }
        expression.entity()
    }

    pub(super) fn unresolved_outputs(&self) -> usize {
        self.formulas - self.resolved_outputs - self.null_outputs
    }

    pub(super) fn unresolved_dependencies(&self) -> usize {
        self.dependencies - self.resolved_dependencies
    }

    pub(super) fn record(&self, coverage: &mut Coverage) {
        let (signatures, expressions) = (&self.signature_parts, &self.expression_parts);
        let classes = &self.formula_classes;
        coverage.extend([
            (
                key::DECODED_DEFINITION_SCHEMA_SELECTION_COUNT,
                self.definition_selections,
            ),
            (key::DECODED_ENTITY_VALUE_FIELD_COUNT, self.value_fields),
            (
                key::DECODED_ENTITY_VALUE_SCHEMA_SELECTION_COUNT,
                self.value_selections,
            ),
            (
                key::DECODED_NUMERIC_ENTITY_VALUE_PACKET_COUNT,
                self.numeric_packets,
            ),
            (
                key::DECODED_NUMERIC_ENTITY_VALUE_PAIR_COUNT,
                self.numeric_pairs,
            ),
            (
                key::DECODED_COMPACT_ENTITY_VALUE_PACKET_COUNT,
                self.compact_packets,
            ),
            (
                key::DECODED_LAYOUT_ENTITY_VALUE_PACKET_COUNT,
                self.layout_packets,
            ),
            (key::DECODED_REFERENCE_SIGNATURE_COUNT, self.signatures),
            (
                key::DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_2_COUNT,
                signatures.of_atom_2,
            ),
            (
                key::DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_35_COUNT,
                self.signatures - signatures.of_atom_2,
            ),
            (
                key::DECODED_REFERENCE_SIGNATURE_INSTRUCTION_COUNT,
                signatures.instructions,
            ),
            (
                key::DECODED_REFERENCE_SIGNATURE_TOKEN_COUNT,
                self.signature_tokens,
            ),
            (
                key::DECODED_RELATION_EXPRESSION_COUNT,
                self.relation_expressions,
            ),
            (
                key::DECODED_TYPED_RELATION_EXPRESSION_COUNT,
                expressions.typed,
            ),
            (
                key::DECODED_UNTYPED_RELATION_EXPRESSION_COUNT,
                self.relation_expressions - expressions.typed,
            ),
            (
                key::DECODED_REFERENCED_RELATION_EXPRESSION_COUNT,
                expressions.referenced,
            ),
            (
                key::DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT,
                expressions.of_formulas,
            ),
            (
                key::UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT,
                self.relation_expressions - expressions.referenced,
            ),
            (key::DECODED_FORMULA_RELATION_COUNT, self.formulas),
            (
                key::DECODED_RESOLVED_FORMULA_OUTPUT_COUNT,
                self.resolved_outputs,
            ),
            (key::DECODED_NULL_FORMULA_OUTPUT_COUNT, self.null_outputs),
            (
                key::UNRESOLVED_FORMULA_OUTPUT_COUNT,
                self.unresolved_outputs(),
            ),
            (
                key::DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
                classes.outputs,
            ),
            (
                key::UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
                self.formulas - classes.outputs,
            ),
            (
                key::DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
                classes.expressions,
            ),
            (
                key::UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
                self.formulas - classes.expressions,
            ),
            (
                key::DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
                self.dependencies,
            ),
            (
                key::DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
                self.resolved_dependencies,
            ),
            (
                key::UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
                self.unresolved_dependencies(),
            ),
            (
                key::DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
                classes.candidates,
            ),
            (
                key::DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
                classes.classified_candidates,
            ),
            (
                key::UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
                classes.candidates - classes.classified_candidates,
            ),
            (
                key::DECODED_ESCAPED_WORD_ENTITY_SUFFIX_COUNT,
                self.escaped_word_suffixes,
            ),
            (
                key::DECODED_TOKEN_8149_ENTITY_SUFFIX_COUNT,
                self.token_8149_suffixes,
            ),
            (
                key::DECODED_FIXED_FE_F6_ENTITY_SUFFIX_COUNT,
                self.fixed_fe_f6_suffixes,
            ),
            (
                key::DECODED_PAGED_ATOM_STATE_01_ENTITY_SUFFIX_COUNT,
                self.paged_atom_suffixes,
            ),
        ]);
    }
}

pub(super) fn record_edge_runs(native: &CatiaNative, coverage: &mut Coverage) {
    let mut of_bound_sides = [0; 3];
    let (mut shared_loci, mut endpoint_loci) = (0, 0);
    for run in &native.consolidated_edge_runs {
        let bound = run.support_bindings.iter().flatten().count();
        of_bound_sides[bound] += 1;
        shared_loci += usize::from(run.shared_loci.is_some());
        endpoint_loci += usize::from(run.endpoint_loci.is_some());
    }
    let [unresolved, partial, full] = of_bound_sides;
    coverage.extend([
        (
            key::DECODED_CONSOLIDATED_EDGE_RUN_COUNT,
            native.consolidated_edge_runs.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_EDGE_RUN_SUPPORT_BINDING_COUNT,
            partial + 2 * full,
        ),
        (key::UNRESOLVED_CONSOLIDATED_EDGE_RUN_COUNT, unresolved),
        (key::PARTIALLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT, partial),
        (key::FULLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT, full),
        (
            key::DECODED_CONSOLIDATED_EDGE_RUN_SHARED_LOCUS_COUNT,
            shared_loci,
        ),
        (
            key::DECODED_CONSOLIDATED_EDGE_RUN_ENDPOINT_LOCUS_COUNT,
            endpoint_loci,
        ),
    ]);
}

#[derive(Default)]
struct ZeroEntityKinds {
    control_03: usize,
    control_05: usize,
    loop_41: usize,
    loop_50: usize,
    loop_c1: usize,
    forward: usize,
}

#[derive(Default)]
pub(super) struct ZeroEntitySupports {
    pub(super) faces: usize,
    pub(super) loop_terminals: usize,
    pub(super) loops: usize,
    pub(super) members: usize,
    pub(super) member_endpoints: usize,
    pub(super) bound_supports: usize,
    pub(super) bound_edge_strides: usize,
    pub(super) supports: usize,
    pub(super) pcurves: usize,
    pub(super) model_curves: usize,
    pub(super) model_constructions: usize,
    pub(super) uv_endpoints: usize,
    pub(super) model_endpoints: usize,
    pub(super) model_midpoints: usize,
    kinds: ZeroEntityKinds,
}

impl ZeroEntitySupports {
    pub(super) fn count(native: &CatiaNative) -> Self {
        let mut counts = Self::default();
        for run in &native.zero_entity_support_runs {
            counts.supports += run.supports.len();
            for support in &run.supports {
                counts.pcurves += usize::from(support.pcurve.is_some());
                counts.model_curves += usize::from(support.model_curve.is_some());
                counts.model_constructions +=
                    usize::from(support.model_curve_construction.is_some());
                counts.uv_endpoints += usize::from(support.uv_endpoints.is_some());
                counts.model_endpoints += usize::from(support.model_endpoints.is_some());
                counts.model_midpoints += usize::from(support.model_midpoint.is_some());
            }
            let Some(face) = &run.face else {
                continue;
            };
            counts.faces += 1;
            counts.kinds.control_03 += usize::from(face.terminal_control == 0x03);
            counts.kinds.control_05 += usize::from(face.terminal_control == 0x05);
            counts.loop_terminals += face.loop_terminals.len();
            counts.loops += face.loops.len();
            for boundary in &face.loops {
                match boundary.loop_class {
                    0x41 => counts.kinds.loop_41 += 1,
                    0x50 => counts.kinds.loop_50 += 1,
                    0xc1 => counts.kinds.loop_c1 += 1,
                    _ => {}
                }
                counts.members += boundary.forward_senses.len();
                counts.kinds.forward += boundary
                    .forward_senses
                    .iter()
                    .filter(|forward| **forward)
                    .count();
                counts.member_endpoints += boundary.oriented_model_endpoints.len();
                counts.bound_supports += boundary.support_record_ordinals.len();
                counts.bound_edge_strides += boundary.edge_stride_records.len();
            }
        }
        counts
    }

    pub(super) fn record(&self, coverage: &mut Coverage) {
        let kinds = &self.kinds;
        coverage.extend([
            (
                key::DECODED_ZERO_ENTITY_FACE_BOUND_SUPPORT_RUN_COUNT,
                self.faces,
            ),
            (
                key::DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_03_COUNT,
                kinds.control_03,
            ),
            (
                key::DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_05_COUNT,
                kinds.control_05,
            ),
            (
                key::DECODED_ZERO_ENTITY_LOOP_TERMINAL_COUNT,
                self.loop_terminals,
            ),
            (key::DECODED_ZERO_ENTITY_LOOP_RECORD_COUNT, self.loops),
            (key::DECODED_ZERO_ENTITY_LOOP_CLASS_41_COUNT, kinds.loop_41),
            (key::DECODED_ZERO_ENTITY_LOOP_CLASS_50_COUNT, kinds.loop_50),
            (key::DECODED_ZERO_ENTITY_LOOP_CLASS_C1_COUNT, kinds.loop_c1),
            (
                key::DECODED_ZERO_ENTITY_FORWARD_LOOP_MEMBER_COUNT,
                kinds.forward,
            ),
            (
                key::DECODED_ZERO_ENTITY_REVERSED_LOOP_MEMBER_COUNT,
                self.members - kinds.forward,
            ),
            (
                key::DECODED_ZERO_ENTITY_ORIENTED_LOOP_MEMBER_COUNT,
                self.members,
            ),
            (
                key::DECODED_ZERO_ENTITY_ORIENTED_MODEL_ENDPOINT_PAIR_COUNT,
                self.member_endpoints,
            ),
            (
                key::DECODED_ZERO_ENTITY_BOUND_SUPPORT_MEMBER_COUNT,
                self.bound_supports,
            ),
            (
                key::DECODED_ZERO_ENTITY_BOUND_EDGE_STRIDE_RECORD_COUNT,
                self.bound_edge_strides,
            ),
            (
                key::DECODED_ZERO_ENTITY_SUPPORT_OCCURRENCE_COUNT,
                self.supports,
            ),
            (key::DECODED_ZERO_ENTITY_SUPPORT_PCURVE_COUNT, self.pcurves),
            (
                key::DECODED_ZERO_ENTITY_SUPPORT_MODEL_CURVE_COUNT,
                self.model_curves,
            ),
            (
                key::DECODED_ZERO_ENTITY_SUPPORT_MODEL_CONSTRUCTION_COUNT,
                self.model_constructions,
            ),
            (
                key::DECODED_ZERO_ENTITY_UV_ENDPOINT_PAIR_COUNT,
                self.uv_endpoints,
            ),
            (
                key::DECODED_ZERO_ENTITY_MODEL_ENDPOINT_PAIR_COUNT,
                self.model_endpoints,
            ),
            (
                key::DECODED_ZERO_ENTITY_MODEL_MIDPOINT_COUNT,
                self.model_midpoints,
            ),
        ]);
    }
}

/// Records the length of each arena whose records have no further counts.
pub(super) fn record_arenas(native: &CatiaNative, coverage: &mut Coverage) {
    let strides = native.zero_entity_edge_strides.len();
    coverage.extend([
        (
            key::DECODED_CONSOLIDATED_CIRCLE_COUNT,
            native.consolidated_circles.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_CLASS61_RECORD_COUNT,
            native.consolidated_class61_records.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_CHAMFER_COUNT,
            native.consolidated_chamfers.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_CHAMFER_PARAMETER_POINT_COUNT,
            native
                .consolidated_chamfers
                .iter()
                .map(|face| face.parameter_points.len())
                .sum(),
        ),
        (
            key::DECODED_CONSOLIDATED_CONE_COUNT,
            native.consolidated_cones.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_CYLINDER_COUNT,
            native.consolidated_cylinders.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_CLASS60_RECORD_COUNT,
            native.consolidated_class60_records.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_LINE_PROFILE_COUNT,
            native.consolidated_line_profiles.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_PARAMETER_POINT_COUNT,
            native.consolidated_parameter_points.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_PLANE_CARRIER_COUNT,
            native.consolidated_plane_carriers.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_PCURVE_COUNT,
            native.consolidated_pcurves.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_REFERENCE_LIST_COUNT,
            native.consolidated_reference_lists.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_REVOLUTION_COUNT,
            native.consolidated_revolutions.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_SPHERE_COUNT,
            native.consolidated_spheres.len(),
        ),
        (
            key::DECODED_CONSOLIDATED_TORUS_COUNT,
            native.consolidated_tori.len(),
        ),
        (key::DECODED_ZERO_ENTITY_EDGE_STRIDE_COUNT, strides),
        (
            key::DECODED_ZERO_ENTITY_EDGE_STRIDE_ALLOCATION_COUNT,
            5 * strides,
        ),
        (
            key::DECODED_ZERO_ENTITY_EDGE_STRIDE_TOPOLOGY_DISTANCE_COUNT,
            3 * strides,
        ),
        (
            key::DECODED_ZERO_ENTITY_EDGE_STRIDE_VERTEX_OWNER_DISTANCE_COUNT,
            2 * strides,
        ),
        (
            key::DECODED_ZERO_ENTITY_ORIENTED_USE_PAIR_COUNT,
            native.zero_entity_oriented_use_pairs.len(),
        ),
        (
            key::DECODED_ZERO_ENTITY_ORIENTED_USE_COUNT,
            native
                .zero_entity_oriented_use_pairs
                .iter()
                .map(|pair| pair.uses.len())
                .sum(),
        ),
        (
            key::DECODED_ZERO_ENTITY_ORIENTED_USE_ALLOCATION_COUNT,
            native
                .zero_entity_oriented_use_pairs
                .iter()
                .flat_map(|pair| &pair.uses)
                .map(|use_| use_.allocations.len())
                .sum(),
        ),
        (
            key::DECODED_ZERO_ENTITY_ALLOCATION_EDGE_COUNT,
            native.zero_entity_allocation_edges.len(),
        ),
        (
            key::DECODED_ZERO_ENTITY_RECORD_COUNT,
            native.zero_entity_records.len(),
        ),
        (
            key::DECODED_ZERO_ENTITY_SUPPORT_RUN_COUNT,
            native.zero_entity_support_runs.len(),
        ),
        (
            key::DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_COUNT,
            native.zero_entity_vertex_incidences.len(),
        ),
        (
            key::DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_ALLOCATION_COUNT,
            native
                .zero_entity_vertex_incidences
                .iter()
                .map(|incidence| incidence.allocations.len())
                .sum(),
        ),
        (
            key::DECODED_ZERO_ENTITY_VERTEX_OWNER_BINDING_COUNT,
            native
                .zero_entity_vertex_incidences
                .iter()
                .filter(|incidence| incidence.vertex_record.is_some())
                .count(),
        ),
        (key::DECODED_OBJECT_GRAPH_COUNT, native.object_graphs.len()),
        (
            key::DECODED_LEGACY_ENTITY_RUN_COUNT,
            native.legacy_entity_runs.len(),
        ),
        (key::DECODED_VALUE_BLOCK_COUNT, native.value_blocks.len()),
        (
            key::DECODED_VALUE_FIELD_COUNT,
            native
                .value_blocks
                .iter()
                .map(|block| crate::value_block::tokenize(&block.payload).len())
                .sum(),
        ),
        (
            key::DECODED_VALUE_SCHEMA_SELECTION_COUNT,
            native
                .value_blocks
                .iter()
                .map(|block| block.schema_selections.len())
                .sum(),
        ),
    ]);
}
