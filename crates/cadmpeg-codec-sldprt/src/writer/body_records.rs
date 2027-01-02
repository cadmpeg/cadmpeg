// SPDX-License-Identifier: Apache-2.0
//! The geometry records that the topology of a body uses.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::{CurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::queries::body_reach::{BodyIndex, ReachedIds, UsedRecord};
use cadmpeg_parasolid::xt::encode::{CarrierId, NamedCarriers};

pub(super) struct BodyRecords<'a> {
    geometry: &'a Topology,
    by_body: HashMap<&'a BodyId, ReachedIds<'a>>,
}

impl<'a> BodyRecords<'a> {
    pub(super) fn new(geometry: &'a Topology) -> Self {
        let index = BodyIndex::new(geometry);
        let named = NamedCarriers::new(geometry);
        let constructions = constructions(geometry);
        let by_body = geometry
            .bodies
            .iter()
            .map(|body| {
                let mut reached = written_records(&index, &named, &body.id);
                let built = reached.iter().filter_map(|id| constructions.get(id));
                let built = built.copied().collect::<Vec<_>>();
                reached.extend(built);
                (&body.id, reached)
            })
            .collect();
        Self { geometry, by_body }
    }

    /// Whether the records of `body` include `record`.
    pub(super) fn uses(&self, body: &BodyId, record: &str) -> bool {
        self.by_body
            .get(body)
            .is_some_and(|reached| reached.contains(record))
    }

    pub(super) fn subset(&self, selected: &[BodyId]) -> Result<Topology, CodecError> {
        let mut ids = ReachedIds::default();
        for body in selected {
            ids.extend(self.by_body.get(body).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "configuration references missing body {}",
                    body.as_str()
                ))
            })?);
        }
        Ok(self.geometry.subset(|id| ids.contains(id)))
    }
}

/// The construction of each procedural carrier.
fn constructions(geometry: &Topology) -> HashMap<&str, &str> {
    let surfaces = geometry
        .surfaces
        .iter()
        .filter_map(|row| match &row.geometry {
            SurfaceGeometry::Procedural { construction, .. } => {
                Some((row.id.as_str(), construction.as_str()))
            }
            SurfaceGeometry::Solved(_) => None,
        });
    let curves = geometry
        .curves
        .iter()
        .filter_map(|row| match &row.geometry {
            CurveGeometry::Procedural { construction, .. } => {
                Some((row.id.as_str(), construction.as_str()))
            }
            CurveGeometry::Solved(_) => None,
        });
    surfaces.chain(curves).collect()
}

fn written_records<'a>(
    index: &BodyIndex<'a>,
    named: &NamedCarriers<'a>,
    body: &'a BodyId,
) -> ReachedIds<'a> {
    let mut reached = ReachedIds::default();
    let mut carriers = BTreeSet::new();
    index.walk(UsedRecord::Body(body), |record| {
        match record {
            UsedRecord::Surface(id) => {
                carriers.insert(CarrierId::Surface(id));
            }
            UsedRecord::Curve(id) => {
                carriers.insert(CarrierId::Curve(id));
            }
            _ => {}
        }
        reached.insert(record.as_str())
    });
    named.extend(&mut carriers);
    for carrier in carriers {
        let start = match carrier {
            CarrierId::Surface(id) => UsedRecord::Surface(id),
            CarrierId::Curve(id) => UsedRecord::Curve(id),
        };
        index.walk(start, |record| reached.insert(record.as_str()));
    }
    reached
}
