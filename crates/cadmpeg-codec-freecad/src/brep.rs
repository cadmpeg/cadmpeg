// SPDX-License-Identifier: Apache-2.0
//! `FreeCAD` `FCStd` exact-shape carrier binding, census, and parallel transfer glue.
//!
//! Shared OCCT B-rep parsing, location identity normalization, and CADIR
//! transfer live in [`cadmpeg_brep`].

pub(crate) mod copies;
pub(crate) mod pipeline;
pub(crate) mod topology_transfer;

use std::collections::BTreeMap;

use cadmpeg_brep::{parse_binary, parse_text, BrepForm, ShapePayload};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde::Serialize;

use crate::native::{self, EntryRecord, PropertyRecord};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShapePayloadRecord {
    pub(crate) id: String,
    pub(crate) property: String,
    pub(crate) entry: String,
    pub(crate) payload: ShapePayload,
}

#[derive(Clone, Debug)]
pub(crate) struct ShapePayloadMeta {
    pub(crate) id: String,
    pub(crate) property: String,
    pub(crate) entry: String,
    pub(crate) root_count: Option<usize>,
}

impl ShapePayloadRecord {
    pub(crate) fn into_meta(self) -> ShapePayloadMeta {
        ShapePayloadMeta {
            id: self.id,
            property: self.property,
            entry: self.entry,
            root_count: self.payload.shape_set().map(|set| set.roots.len()),
        }
    }
}

pub(crate) fn parse_shape_payload(name: &str, data: &[u8]) -> Result<ShapePayload, CodecError> {
    if data.is_empty() {
        Ok(ShapePayload::Empty)
    } else if name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("bin"))
    {
        let (facts, version) = parse_binary(data)?;
        Ok(ShapePayload::Binary { facts, version })
    } else {
        let (facts, version) = parse_text(data)?;
        Ok(ShapePayload::Text { facts, version })
    }
}

#[cfg(test)]
pub(crate) fn parse_payloads(
    ctx: &DecodeContext<'_>,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Vec<ShapePayloadRecord>, CodecError> {
    let jobs = PayloadJobs::of(ctx, properties, entries, |_| true);
    let payloads = jobs
        .jobs
        .iter()
        .map(|job| Ok(job.record(job.parse()?)))
        .collect::<Result<Vec<_>, CodecError>>()?;
    let refused = jobs.refused.into_iter().next().map(|(_, error)| error);
    if let Some(error) = jobs.stop.or(refused) {
        return Err(error);
    }
    Ok(payloads)
}

pub(crate) fn parsed_carrier_census(
    ctx: &DecodeContext<'_>,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Result<Vec<CarrierCensusRecord>, CodecError>, CodecError> {
    let jobs = PayloadJobs::of(ctx, properties, entries, |_| true);
    let counted = ctx.map_ordered(&jobs.jobs, |ctx, job| {
        job.parse()
            .map(|payload| census_of(ctx, &job.record(payload)))
    });
    let mut census = Vec::with_capacity(counted.len());
    let mut refused = None;
    for counted in counted {
        match counted? {
            Ok(Some(record)) => census.push(record),
            Ok(None) => {}
            Err(error) => {
                refused.get_or_insert(error);
            }
        }
    }
    let unbound = jobs.refused.into_iter().next().map(|(_, error)| error);
    if let Some(error) = jobs.stop.or(unbound) {
        return Err(error);
    }
    if let Some(error) = refused {
        return Ok(Err(error));
    }
    census.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(Ok(census))
}

struct PayloadJob<'p, 'e> {
    property: &'p PropertyRecord,
    name: String,
    entry: &'e EntryRecord<'e>,
}

impl PayloadJob<'_, '_> {
    fn parse(&self) -> Result<ShapePayload, CodecError> {
        parse_shape_payload(&self.name, self.entry.data())
    }

    fn payload_id(&self) -> String {
        native::native_child_id("shape-payload", &self.property.id, &self.name)
    }

    fn record(&self, payload: ShapePayload) -> ShapePayloadRecord {
        ShapePayloadRecord {
            id: self.payload_id(),
            property: self.property.id.clone(),
            entry: self.entry.id().to_owned(),
            payload,
        }
    }
}

struct PayloadJobs<'p, 'e> {
    jobs: Vec<PayloadJob<'p, 'e>>,
    passed: Vec<&'p PropertyRecord>,
    refused: Vec<(&'p PropertyRecord, CodecError)>,
    stop: Option<CodecError>,
}

impl<'p, 'e> PayloadJobs<'p, 'e> {
    fn of(
        ctx: &DecodeContext<'_>,
        properties: &'p [PropertyRecord],
        entries: &'e [EntryRecord],
        parse: impl Fn(&PropertyRecord) -> bool,
    ) -> Self {
        let mut entries_by_name = BTreeMap::new();
        for entry in entries {
            entries_by_name.insert(entry.name(), entry);
        }
        let mut jobs = Self {
            jobs: Vec::new(),
            passed: Vec::new(),
            refused: Vec::new(),
            stop: None,
        };
        for property in properties
            .iter()
            .filter(|property| property.type_name == "Part::PropertyPartShape")
        {
            let name = match direct_shape_entry(ctx, property) {
                Ok(Some(name)) => name,
                Ok(None) => continue,
                Err(error) if pipeline::costs_one_shape(&error) => {
                    jobs.refused.push((property, error));
                    continue;
                }
                Err(error) => {
                    jobs.stop = Some(error);
                    break;
                }
            };
            let Some(&entry) = entries_by_name.get(name.as_str()) else {
                continue;
            };
            if parse(property) {
                jobs.jobs.push(PayloadJob {
                    property,
                    name,
                    entry,
                });
            } else {
                jobs.passed.push(property);
            }
        }
        jobs
    }
}

pub(crate) fn stored_payload(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &[EntryRecord],
) -> Result<Option<ShapePayload>, CodecError> {
    let jobs = PayloadJobs::of(ctx, std::slice::from_ref(property), entries, |_| true);
    if let Some(error) = jobs
        .stop
        .or_else(|| jobs.refused.into_iter().next().map(|(_, error)| error))
    {
        return Err(error);
    }
    jobs.jobs.first().map(PayloadJob::parse).transpose()
}

pub(crate) fn direct_shape_entry(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<String>, CodecError> {
    let document = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "invalid exact-shape property XML {}: {error}",
                property.id
            ))
        })?;
    let root = document.root_element();
    if !matches!(root.tag_name().name(), "Property" | "_Property") {
        return Err(CodecError::malformed(format_args!(
            "exact-shape property {} has no property record root",
            property.id
        )));
    }
    let mut parts = root.children().filter(|node| node.has_tag_name("Part"));
    let Some(part) = parts.next() else {
        return Ok(None);
    };
    if parts.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "exact-shape property {} has multiple direct Part carriers",
            property.id
        )));
    }
    Ok(part
        .attribute("file")
        .filter(|file| !file.is_empty())
        .map(str::to_owned))
}

/// Carrier grammar counted by a census record. Empty payloads have no census.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CarrierCensusForm {
    /// Compact text shape-set grammar.
    Text,
    /// Binary shape-set grammar.
    Binary,
}

/// Machine-derived carrier and topology-family census for one exact shape payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CarrierCensusRecord {
    /// Stable census identity derived from the shape payload.
    pub(crate) id: String,
    /// Shape payload being counted.
    pub(crate) payload: String,
    /// `text` or `binary` carrier grammar.
    pub(crate) form: CarrierCensusForm,
    /// Grammar version declared by the shape-set header.
    pub(crate) topology_version: u8,
    /// Recursive 2D-curve family counts.
    pub(crate) curves_2d: BTreeMap<String, u64>,
    /// Recursive 3D-curve family counts.
    pub(crate) curves_3d: BTreeMap<String, u64>,
    /// Recursive surface-family counts.
    pub(crate) surfaces: BTreeMap<String, u64>,
    /// Topological shape-family counts.
    pub(crate) topology: BTreeMap<String, u64>,
    /// Standalone polygon carrier count.
    pub(crate) polygons_3d: u64,
    /// Polygon-on-triangulation carrier count.
    pub(crate) polygons_on_triangulations: u64,
    /// Triangulation carrier count.
    pub(crate) triangulations: u64,
}

fn census_of(
    ctx: &DecodeContext<'_>,
    payload: &ShapePayloadRecord,
) -> Result<Option<CarrierCensusRecord>, CodecError> {
    let Some(facts) = payload.payload.shape_set() else {
        return Ok(None);
    };
    let Some(version) = payload.payload.topology_version() else {
        return Ok(None);
    };
    let form = match payload.payload.form() {
        Some(BrepForm::Text) => CarrierCensusForm::Text,
        Some(BrepForm::Binary) => CarrierCensusForm::Binary,
        None => return Ok(None),
    };
    let families = facts.family_counts(ctx, "FreeCAD carrier surface census")?;
    let counts = facts.section_counts();
    Ok(Some(CarrierCensusRecord {
        id: native::native_child_id("carrier-census", &payload.id, "families"),
        payload: payload.id.clone(),
        form,
        topology_version: version,
        curves_2d: families.curves_2d,
        curves_3d: families.curves_3d,
        surfaces: families.surfaces,
        topology: families.topology,
        polygons_3d: cadmpeg_core::decode::u64_from_index(counts.polygons3d),
        polygons_on_triangulations: cadmpeg_core::decode::u64_from_index(
            counts.polygons_on_triangulations,
        ),
        triangulations: cadmpeg_core::decode::u64_from_index(counts.triangulations),
    }))
}

#[cfg(test)]
pub(crate) mod tests;
