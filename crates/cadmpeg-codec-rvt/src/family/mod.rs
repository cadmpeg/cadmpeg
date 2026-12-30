// SPDX-License-Identifier: Apache-2.0
//! Parametric family decoder: reads standalone `.rfa`/`.rft` families, live
//! embedded family documents inside `.rvt` projects, and top-level in-place
//! family forms into CADIR sketches, datums, form features, parameters, and
//! configurations.

mod emit;
mod geometry;
mod sketch;
mod types;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::container::insert_attribute;
use crate::dialect::DocumentKind;
use crate::family::geometry::{
    parse_array, parse_connector, parse_form, parse_geom_combination, ArrayRecord, ConnectorRecord,
    FamilyForm, GeomCombinationRecord,
};
use crate::family::sketch::{
    parse_alignment, parse_curve_elem, parse_curve_loops_field, parse_family_dim, parse_path3d,
    parse_profile_ref_plane, parse_ref_plane, parse_sketch_plane, parse_var_sketch,
    AlignmentRecord, Curve3, FamilyDimKind, FamilyDimRecord, Path3dRecord, ProfileRefPlaneRecord,
    RefPlaneRecord, SketchCurveRecord, SketchPlaneRecord, VarSketchRecord, Vec3,
};
use crate::family::types::{parse_family_record, parse_param_def, FamilyMetadata, FamilyParamDef};
use crate::ids::DocKey;
use crate::loss::RvtLossCode;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

/// Collected family elements belonging to one document scope (`Main` or an
/// embedded family content key).
#[derive(Debug)]
pub(crate) struct FamilyDoc {
    pub(crate) doc: DocKey,
    pub(crate) metadata: Option<FamilyMetadata>,
    pub(crate) family_candidates: Vec<FamilyMetadata>,
    pub(crate) nested_family_ids: BTreeSet<u64>,
    pub(crate) family_names: BTreeMap<u64, String>,
    pub(crate) element_labels: BTreeMap<u64, String>,
    pub(crate) param_defs: BTreeMap<i64, FamilyParamDef>,
    pub(crate) var_sketches: BTreeMap<u64, VarSketchRecord>,
    pub(crate) sketch_planes: BTreeMap<u64, SketchPlaneRecord>,
    pub(crate) profile_ref_planes: BTreeMap<u64, ProfileRefPlaneRecord>,
    pub(crate) ref_planes: BTreeMap<u64, RefPlaneRecord>,
    pub(crate) curves: BTreeMap<u64, SketchCurveRecord>,
    pub(crate) paths_3d: BTreeMap<u64, Path3dRecord>,
    pub(crate) profile_symbol_loops: BTreeMap<u64, Vec<Curve3>>,
    pub(crate) dims: Vec<FamilyDimRecord>,
    pub(crate) alignments: Vec<AlignmentRecord>,
    pub(crate) forms: Vec<FamilyForm>,
    pub(crate) geom_combinations: Vec<GeomCombinationRecord>,
    pub(crate) connectors: Vec<ConnectorRecord>,
    pub(crate) arrays: Vec<ArrayRecord>,
    pub(crate) ch103_bboxes: BTreeMap<u64, (Vec3, Vec3)>,
    pub(crate) unread_forms: BTreeMap<String, usize>,
}

impl FamilyDoc {
    pub(crate) fn new(doc: DocKey) -> Self {
        Self {
            doc,
            metadata: None,
            family_candidates: Vec::new(),
            nested_family_ids: BTreeSet::new(),
            family_names: BTreeMap::new(),
            element_labels: BTreeMap::new(),
            param_defs: BTreeMap::new(),
            var_sketches: BTreeMap::new(),
            sketch_planes: BTreeMap::new(),
            profile_ref_planes: BTreeMap::new(),
            ref_planes: BTreeMap::new(),
            curves: BTreeMap::new(),
            paths_3d: BTreeMap::new(),
            profile_symbol_loops: BTreeMap::new(),
            dims: Vec::new(),
            alignments: Vec::new(),
            forms: Vec::new(),
            geom_combinations: Vec::new(),
            connectors: Vec::new(),
            arrays: Vec::new(),
            ch103_bboxes: BTreeMap::new(),
            unread_forms: BTreeMap::new(),
        }
    }

    pub(crate) fn owner_family_id(&self) -> u64 {
        self.metadata.as_ref().map_or(0, |m| m.element_id)
    }

    pub(crate) fn has_content(&self) -> bool {
        self.metadata.is_some()
            || !self.forms.is_empty()
            || !self.curves.is_empty()
            || !self.ref_planes.is_empty()
            || !self.connectors.is_empty()
            || !self.geom_combinations.is_empty()
            || !self.arrays.is_empty()
    }
}

/// Summary statistics recorded on `ir.source.attributes`.
#[derive(Debug, Default, Clone)]
pub(crate) struct FamilyStats {
    pub(crate) family_docs: usize,
    pub(crate) in_place_families: usize,
    pub(crate) parameters: usize,
    pub(crate) reporting_params: usize,
    pub(crate) shared_params: usize,
    pub(crate) formula_params: usize,
    pub(crate) configurations: usize,
    pub(crate) ref_planes: usize,
    pub(crate) sketches: usize,
    pub(crate) spatial_sketches: usize,
    pub(crate) constraints: usize,
    pub(crate) labeled_dims: usize,
    pub(crate) extrusions: usize,
    pub(crate) extrusions_rebuilt: usize,
    pub(crate) revolutions: usize,
    pub(crate) revolutions_rebuilt: usize,
    pub(crate) blends: usize,
    pub(crate) sweeps: usize,
    pub(crate) sweeps_rebuilt: usize,
    pub(crate) swept_blends: usize,
    pub(crate) free_forms: usize,
    pub(crate) text_3d: usize,
    pub(crate) geom_combinations: usize,
    pub(crate) connectors: usize,
    pub(crate) arrays: usize,
    pub(crate) bbox_matches: usize,
    pub(crate) bbox_mismatches: usize,
}

/// Accumulated parametric family records gathered during the single document
/// streaming walk (main document and live embedded family documents).
#[derive(Debug, Default)]
pub(crate) struct FamilyCollector {
    docs: BTreeMap<DocKey, FamilyDoc>,
    symbol_temp: BTreeMap<(DocKey, u64), (Option<i64>, Option<String>)>,
}

impl FamilyCollector {
    /// Ingests one decoded channel-102 element record dispatched by
    /// [`crate::dispatch::DispatchTable`].
    pub(crate) fn ingest_class(
        &mut self,
        doc_key: DocKey,
        id: u64,
        cname: &str,
        graph: &ObjectGraph,
    ) {
        let fdoc = self
            .docs
            .entry(doc_key)
            .or_insert_with(|| FamilyDoc::new(doc_key));
        ingest_record(doc_key, id, cname, graph, fdoc, &mut self.symbol_temp);
    }

    /// Ingests a `GElement` bounding box from a channel-103 record for rebuild
    /// verification against the saved solid.
    pub(crate) fn ingest_ch103_bbox(&mut self, doc_key: DocKey, id: u64, graph: &ObjectGraph) {
        if let Some(bb) = extract_gelement_bbox(graph) {
            self.docs
                .entry(doc_key)
                .or_insert_with(|| FamilyDoc::new(doc_key))
                .ch103_bboxes
                .insert(id, bb);
        }
    }

    /// Emits all collected family design histories (never adding visible solids
    /// beside channel-103 saved geometry).
    pub(crate) fn emit_all(
        mut self,
        ctx: &DecodeContext<'_>,
        kind: DocumentKind,
        ir: &mut CadIr,
        attributes: &mut BTreeMap<NonBlankString, String>,
        losses: &mut Vec<LossNote>,
    ) -> Result<FamilyStats, CodecError> {
        let docs = &mut self.docs;
        let symbol_temp = self.symbol_temp;

        // Select the owning `Family` record per document scope after all
        // `FamilySurrogate`s have been collected. Prefer a record with a populated
        // `FamilyTypeTable` and tie-break by smallest element id.
        for fdoc in docs.values_mut() {
            let chosen = fdoc
                .family_candidates
                .iter()
                .filter(|m| !fdoc.nested_family_ids.contains(&m.element_id))
                .max_by_key(|m| {
                    (
                        !m.types.is_empty(),
                        m.types.len(),
                        std::cmp::Reverse(m.element_id),
                    )
                })
                .cloned();
            fdoc.metadata = chosen;
        }

        // Resolve nested `Family : Type` labels for ElementId parameter values.
        for ((dk, sym_id), (fam_id, sym_name)) in symbol_temp {
            let Some(fdoc) = docs.get_mut(&dk) else {
                continue;
            };
            let Some(sname) = sym_name else {
                continue;
            };
            let label = match fam_id
                .and_then(|v| u64::try_from(v).ok())
                .and_then(|fid| fdoc.family_names.get(&fid))
            {
                Some(fname) if !fname.is_empty() => format!("{fname} : {sname}"),
                _ => sname,
            };
            fdoc.element_labels.insert(sym_id, label);
        }

        let mut stats = FamilyStats::default();
        let emit_index = emit::EmitIndex::build(ir);
        for (&dk, fdoc) in docs.iter() {
            if !fdoc.has_content() {
                continue;
            }
            if dk == DocKey::Main
                && kind == DocumentKind::Project
                && fdoc.forms.is_empty()
                && fdoc.connectors.is_empty()
                && fdoc.geom_combinations.is_empty()
                && fdoc.arrays.is_empty()
            {
                continue;
            }
            for (cls, count) in &fdoc.unread_forms {
                losses.push(RvtLossCode::ClassUnread.note(format!(
                    "{count} family form record(s) of class `{cls}` are not decoded"
                )));
            }
            emit::emit_family_doc_indexed(
                ctx,
                fdoc,
                dk == DocKey::Main && kind == DocumentKind::Family,
                ir,
                losses,
                &mut stats,
                &emit_index,
            )?;
            stats.family_docs += 1;
            if fdoc.metadata.as_ref().is_some_and(|m| m.is_in_place) {
                stats.in_place_families += 1;
            }

            if dk == DocKey::Main && kind == DocumentKind::Family {
                if let Some(meta) = &fdoc.metadata {
                    if let Some(omni) = &meta.omni_class_code {
                        insert_attribute(
                            attributes,
                            cadmpeg_core::nonblank_const!("rvt.family.omniclass"),
                            omni.clone(),
                        );
                    }
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("rvt.family.hosting"),
                        meta.hosting_label().to_owned(),
                    );
                    insert_attribute(
                        attributes,
                        cadmpeg_core::nonblank_const!("rvt.family.shared"),
                        meta.is_shared.to_string(),
                    );
                    if meta.is_in_place {
                        insert_attribute(
                            attributes,
                            cadmpeg_core::nonblank_const!("rvt.family.in_place"),
                            "true".to_owned(),
                        );
                    }
                    if meta.has_types_from_catalog {
                        insert_attribute(
                            attributes,
                            cadmpeg_core::nonblank_const!("rvt.family.has_type_catalog"),
                            "true".to_owned(),
                        );
                    }
                }
            }
        }

        record_stats_attributes(&stats, attributes);
        Ok(stats)
    }
}

type SymbolTempMap = BTreeMap<(DocKey, u64), (Option<i64>, Option<String>)>;

fn ingest_record(
    doc_key: DocKey,
    id: u64,
    cname: &str,
    graph: &ObjectGraph,
    fdoc: &mut FamilyDoc,
    symbol_temp: &mut SymbolTempMap,
) {
    match cname {
        "Family" => {
            if let Some(meta) = parse_family_record(id, graph) {
                if let Some(name) = &meta.name {
                    fdoc.family_names.insert(id, name.clone());
                } else {
                    fdoc.family_candidates.push(meta);
                }
            }
        }
        "FamilySurrogate" => {
            if let Some(root) = graph.root() {
                if let Some(fid) = root
                    .fields
                    .elem_id("m_elemId")
                    .and_then(|v| u64::try_from(v).ok())
                {
                    fdoc.nested_family_ids.insert(fid);
                }
            }
        }
        "FamilySymbol" => {
            if let Some(root) = graph.root() {
                let fid = root.fields.elem_id("m_familyId");
                let sname = graph
                    .objects_of_class("SymbolInfo")
                    .next()
                    .and_then(|(_, o)| o.fields.str_field("m_name"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                symbol_temp.insert((doc_key, id), (fid, sname));
                let loops = parse_curve_loops_field(graph, "m_arrProfileLoops");
                if !loops.is_empty() {
                    fdoc.profile_symbol_loops.insert(id, loops);
                }
            }
        }
        "MaterialElem" => {
            if let Some((_, mat)) = graph.objects_of_class("Material").next() {
                if let Some(name) = mat.fields.str_field("m_name").filter(|s| !s.is_empty()) {
                    fdoc.element_labels.insert(id, name.to_owned());
                }
            }
        }
        "ParamElemFamily" | "SharedParameterElement" => {
            if let Some(pdef) = parse_param_def(id, graph) {
                fdoc.param_defs.insert(pdef.id, pdef);
            }
        }
        "VarSketch" => {
            if let Some(vs) = parse_var_sketch(graph) {
                fdoc.var_sketches.insert(id, vs);
            }
        }
        "SketchPlane" => {
            if let Some(sp) = parse_sketch_plane(graph) {
                fdoc.sketch_planes.insert(id, sp);
            }
        }
        "ProfileRefPlane" => {
            if let Some(prp) = parse_profile_ref_plane(graph) {
                fdoc.profile_ref_planes.insert(id, prp);
            }
        }
        "RefPlane" => {
            if let Some(rp) = parse_ref_plane(id, graph) {
                fdoc.ref_planes.insert(id, rp);
            }
        }
        "CurveElem" => {
            if let Some(crv) = parse_curve_elem(id, graph) {
                fdoc.curves.insert(id, crv);
            }
        }
        "Path3d" => {
            fdoc.paths_3d.insert(id, parse_path3d(id, graph));
        }
        "LinearDimString" => {
            if let Some(d) = parse_family_dim(id, FamilyDimKind::Linear, graph) {
                fdoc.dims.push(d);
            }
        }
        "RadialDim" => {
            if let Some(d) = parse_family_dim(id, FamilyDimKind::Radial, graph) {
                fdoc.dims.push(d);
            }
        }
        "AngularDim" => {
            if let Some(d) = parse_family_dim(id, FamilyDimKind::Angular, graph) {
                fdoc.dims.push(d);
            }
        }
        "Alignment" => {
            if let Some(a) = parse_alignment(id, graph) {
                fdoc.alignments.push(a);
            }
        }
        "ExtrusionElem" | "RevolutionElem" | "BlendElem" | "SweepElem" | "SweptBlendElem"
        | "FreeFormElement" | "Text3dElem" => {
            if let Some(form) = parse_form(id, cname, graph) {
                fdoc.forms.push(form);
            }
        }
        "FamilyGeomCombination" | "GeomCombination" => {
            if let Some(comb) = parse_geom_combination(id, graph) {
                fdoc.geom_combinations.push(comb);
            }
        }
        "ConnectorElem" => {
            fdoc.connectors.push(parse_connector(id, graph));
        }
        "LinearArray" => {
            if let Some(arr) = parse_array(id, false, graph) {
                fdoc.arrays.push(arr);
            }
        }
        "RadialArray" => {
            if let Some(arr) = parse_array(id, true, graph) {
                fdoc.arrays.push(arr);
            }
        }
        other @ "Form" => {
            *fdoc.unread_forms.entry(other.to_owned()).or_insert(0) += 1;
        }
        _ => {}
    }
}

fn extract_gelement_bbox(graph: &ObjectGraph) -> Option<(Vec3, Vec3)> {
    let (_, ge) = graph.objects_of_class("GElement").next()?;
    let bb = ge
        .field("m_bBox")
        .or_else(|| ge.field("m_tightbBox"))
        .and_then(FieldValue::as_array)?;
    if bb.len() != 2 {
        return None;
    }
    let lo = bb[0].as_point3_ft()?;
    let hi = bb[1].as_point3_ft()?;
    if !lo
        .iter()
        .chain(hi.iter())
        .all(|v| v.is_finite() && v.abs() < 1.0e20)
    {
        return None;
    }
    Some((lo, hi))
}

fn record_stats_attributes(stats: &FamilyStats, attributes: &mut BTreeMap<NonBlankString, String>) {
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.family.doc_count"),
        stats.family_docs.to_string(),
    );
    if stats.in_place_families > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.family.in_place_count"),
            stats.in_place_families.to_string(),
        );
    }
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.family.form_count"),
        (stats.extrusions
            + stats.revolutions
            + stats.blends
            + stats.sweeps
            + stats.swept_blends
            + stats.free_forms
            + stats.text_3d)
            .to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.family.parameter_count"),
        stats.parameters.to_string(),
    );
    insert_attribute(
        attributes,
        cadmpeg_core::nonblank_const!("rvt.family.configuration_count"),
        stats.configurations.to_string(),
    );
    if stats.connectors > 0 {
        insert_attribute(
            attributes,
            cadmpeg_core::nonblank_const!("rvt.family.connector_count"),
            stats.connectors.to_string(),
        );
    }
}
