// SPDX-License-Identifier: Apache-2.0
//! The link of a carrier to the construction that defines it, and indexed
//! admission of such links at explicit append-only model boundaries.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;

use super::{ProceduralCarrierError, Topology};
use crate::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use crate::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};

impl Surface {
    /// Make `procedural` the construction of this carrier. Its solved geometry
    /// becomes the construction's cache. Geometry that is not stated is no
    /// cache, except where the construction states the fit of one: that cache
    /// stays `Unknown`.
    pub fn attach(&mut self, procedural: &ProceduralSurface) -> Result<(), ProceduralCarrierError> {
        let fitted = procedural.cache_fit_tolerance().is_some();
        let cache = match &mut self.geometry {
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } if *construction == procedural.id => {
                if fitted {
                    return Err(ProceduralCarrierError::new(format!(
                        "direct procedural surface {} cannot carry a solved-cache tolerance",
                        self.id
                    )));
                }
                return Ok(());
            }
            SurfaceGeometry::Procedural { construction, .. } => {
                return Err(ProceduralCarrierError::new(format!(
                    "surface {} is already owned by procedural construction {construction}",
                    self.id
                )));
            }
            SurfaceGeometry::Solved(solved) => {
                std::mem::replace(solved, SolvedSurfaceGeometry::Unknown { record: None })
            }
        };
        self.geometry = SurfaceGeometry::Procedural {
            construction: procedural.id.clone(),
            cache: (fitted || cache.is_stated()).then_some(cache),
        };
        Ok(())
    }
}

impl Curve {
    /// Make `procedural` the construction of this carrier. Its solved geometry
    /// becomes the construction's cache. Geometry that is not stated is no
    /// cache, except where the construction states the fit of one: that cache
    /// stays `Unknown`.
    pub fn attach(&mut self, procedural: &ProceduralCurve) -> Result<(), ProceduralCarrierError> {
        let fitted = procedural.cache_fit_tolerance().is_some();
        let cache = match &mut self.geometry {
            CurveGeometry::Procedural {
                construction,
                cache: None,
            } if *construction == procedural.id => {
                if fitted {
                    return Err(ProceduralCarrierError::new(format!(
                        "direct procedural curve {} cannot carry a solved-cache tolerance",
                        self.id
                    )));
                }
                return Ok(());
            }
            CurveGeometry::Procedural { construction, .. } => {
                return Err(ProceduralCarrierError::new(format!(
                    "curve {} is already owned by procedural construction {construction}",
                    self.id
                )));
            }
            CurveGeometry::Solved(solved) => {
                std::mem::replace(solved, SolvedCurveGeometry::Unknown { record: None })
            }
        };
        self.geometry = CurveGeometry::Procedural {
            construction: procedural.id.clone(),
            cache: (fitted || cache.is_stated()).then_some(cache),
        };
        Ok(())
    }
}

#[derive(Default)]
struct FamilyIndex {
    owners: HashMap<String, usize>,
    constructions: HashSet<String>,
    associations: HashMap<String, Vec<usize>>,
    carrier_count: usize,
    construction_count: usize,
}

impl FamilyIndex {
    /// Index the carriers and constructions appended since the last call.
    /// `carrier` reads a carrier's owner identity and construction.
    fn sync<'text, C, P>(
        &mut self,
        carriers: &'text [C],
        carrier: impl Fn(&'text C) -> (&'text str, Option<&'text str>),
        constructions: &'text [P],
        construction: impl Fn(&'text P) -> &'text str,
    ) -> Result<(), CodecError> {
        let (Some(new_carriers), Some(new_constructions)) = (
            carriers.get(self.carrier_count..),
            constructions.get(self.construction_count..),
        ) else {
            return Err(CodecError::malformed(
                "procedural admission arenas must only append",
            ));
        };
        for (slot, appended) in (self.carrier_count..).zip(new_carriers) {
            let (owner, construction) = carrier(appended);
            self.owners.entry(owner.to_owned()).or_insert(slot);
            if let Some(construction) = construction {
                self.associate(construction, slot);
            }
        }
        for appended in new_constructions {
            self.constructions.insert(construction(appended).to_owned());
        }
        self.carrier_count = carriers.len();
        self.construction_count = constructions.len();
        Ok(())
    }

    fn associate(&mut self, construction: &str, slot: usize) {
        self.associations
            .entry(construction.to_owned())
            .or_default()
            .push(slot);
    }

    fn owner<'text>(
        &self,
        noun: &str,
        owner: &str,
        construction: &str,
        owner_at: impl Fn(usize) -> &'text str,
    ) -> Result<usize, ProceduralCarrierError> {
        owner_slot(
            noun,
            owner,
            construction,
            self.constructions.contains(construction),
            || match self.associations.get(construction).and_then(|group| {
                group
                    .iter()
                    .map(|&slot| owner_at(slot))
                    .find(|&other| owner != other)
            }) {
                Some(other) => Err(other),
                None => Ok(self.owners.get(owner).copied()),
            },
        )
    }
}

/// The slot of the carrier that takes a new construction. `exists` states that
/// the model already holds the construction. `carriers` returns the slot of the
/// carrier with the identity `owner`, or else the identity of another carrier
/// that the construction already owns.
pub(super) fn owner_slot<'text>(
    noun: &str,
    owner: &str,
    construction: &str,
    exists: bool,
    carriers: impl FnOnce() -> Result<Option<usize>, &'text str>,
) -> Result<usize, ProceduralCarrierError> {
    if exists {
        return Err(ProceduralCarrierError::new(format!(
            "procedural {noun} construction {construction} already exists"
        )));
    }
    let slot = carriers().map_err(|other| {
        ProceduralCarrierError::new(format!(
            "procedural {noun} construction {construction} already owns {noun} {other}"
        ))
    })?;
    slot.ok_or_else(|| {
        ProceduralCarrierError::new(format!(
            "procedural {noun} {construction} references missing {noun} {owner}"
        ))
    })
}

/// Owned indexes for a scope that only appends carriers and constructions.
/// Existing carrier identities, construction references, and arena order must
/// remain unchanged. Each accepted attachment updates its indexed ownership.
/// Discard this index before moving the model or replacing, removing, or reordering arena entries.
#[derive(Default)]
pub struct ProceduralIndex {
    model: Option<*const Topology>,
    curves: FamilyIndex,
    surfaces: FamilyIndex,
}

impl ProceduralIndex {
    fn bind(&mut self, model: &Topology) -> Result<(), CodecError> {
        if self
            .model
            .is_some_and(|previous| !std::ptr::eq(previous, model))
        {
            return Err(CodecError::malformed(
                "procedural admission belongs to another model",
            ));
        }
        self.model = Some(model);
        Ok(())
    }

    /// Admit one curve attachment.
    pub fn add_curve(
        &mut self,
        geometry: &mut Topology,
        owner: &CurveId,
        procedural: ProceduralCurve,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.bind(geometry)?;
        self.curves.sync(
            &geometry.curves,
            |carrier| {
                (
                    carrier.id.as_str(),
                    carrier
                        .geometry
                        .procedural_construction()
                        .map(ProceduralCurveId::as_str),
                )
            },
            &geometry.procedural_curves,
            |procedural| procedural.id.as_str(),
        )?;
        let slot =
            match self
                .curves
                .owner("curve", owner.as_str(), procedural.id.as_str(), |slot| {
                    geometry.curves[slot].id.as_str()
                }) {
                Ok(slot) => slot,
                Err(error) => return Ok(Err(error)),
            };
        if geometry.curves[slot].id.as_str() != owner.as_str() {
            return Err(CodecError::malformed("procedural admission prefix changed"));
        }
        let associated = geometry.curves[slot]
            .geometry
            .procedural_construction()
            .is_some();
        let result = geometry.attach_procedural_curve(slot, procedural);
        if result.is_ok() {
            let construction = geometry
                .procedural_curves
                .last()
                .ok_or_else(|| {
                    CodecError::malformed("procedural attachment appended no construction")
                })?
                .id
                .as_str();
            if !associated {
                self.curves.associate(construction, slot);
            }
            self.curves.constructions.insert(construction.to_owned());
            self.curves.construction_count = geometry.procedural_curves.len();
        }
        Ok(result)
    }

    /// Admit one surface attachment.
    pub fn add_surface(
        &mut self,
        geometry: &mut Topology,
        owner: &SurfaceId,
        procedural: ProceduralSurface,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.bind(geometry)?;
        self.surfaces.sync(
            &geometry.surfaces,
            |carrier| {
                (
                    carrier.id.as_str(),
                    carrier
                        .geometry
                        .procedural_construction()
                        .map(ProceduralSurfaceId::as_str),
                )
            },
            &geometry.procedural_surfaces,
            |procedural| procedural.id.as_str(),
        )?;
        let slot =
            match self
                .surfaces
                .owner("surface", owner.as_str(), procedural.id.as_str(), |slot| {
                    geometry.surfaces[slot].id.as_str()
                }) {
                Ok(slot) => slot,
                Err(error) => return Ok(Err(error)),
            };
        if geometry.surfaces[slot].id.as_str() != owner.as_str() {
            return Err(CodecError::malformed("procedural admission prefix changed"));
        }
        let associated = geometry.surfaces[slot]
            .geometry
            .procedural_construction()
            .is_some();
        let result = geometry.attach_procedural_surface(slot, procedural);
        if result.is_ok() {
            let construction = geometry
                .procedural_surfaces
                .last()
                .ok_or_else(|| {
                    CodecError::malformed("procedural attachment appended no construction")
                })?
                .id
                .as_str();
            if !associated {
                self.surfaces.associate(construction, slot);
            }
            self.surfaces.constructions.insert(construction.to_owned());
            self.surfaces.construction_count = geometry.procedural_surfaces.len();
        }
        Ok(result)
    }
}

/// Append-only admission bound to one decode context.
pub struct ProceduralAdmission {
    index: ProceduralIndex,
}

impl ProceduralAdmission {
    /// Start an index for one model. Each family indexes on first use.
    pub fn new(model: &Topology) -> Self {
        Self {
            index: ProceduralIndex {
                model: Some(model),
                ..ProceduralIndex::default()
            },
        }
    }
    /// Admit one attachment while preserving the append-only prefix.
    pub fn add_curve(
        &mut self,
        model: &mut Topology,
        owner: &CurveId,
        procedural: ProceduralCurve,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.index.add_curve(model, owner, procedural)
    }
    /// Admit one attachment while preserving the append-only prefix.
    pub fn add_surface(
        &mut self,
        model: &mut Topology,
        owner: &SurfaceId,
        procedural: ProceduralSurface,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.index.add_surface(model, owner, procedural)
    }
}

impl Topology {
    /// Attach an owned batch using one index. Semantic rejection keeps
    /// the accepted prefix, as repeated single attachments do.
    pub fn add_procedural_curves(
        &mut self,
        rows: Vec<(CurveId, ProceduralCurve)>,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        let mut admission = ProceduralAdmission::new(self);
        for (owner, procedural) in rows {
            if let Err(error) = admission.add_curve(self, &owner, procedural)? {
                return Ok(Err(error));
            }
        }
        Ok(Ok(()))
    }
    /// Attach an owned batch using one index. Semantic rejection keeps
    /// the accepted prefix, as repeated single attachments do.
    pub fn add_procedural_surfaces(
        &mut self,
        rows: Vec<(SurfaceId, ProceduralSurface)>,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        let mut admission = ProceduralAdmission::new(self);
        for (owner, procedural) in rows {
            if let Err(error) = admission.add_surface(self, &owner, procedural)? {
                return Ok(Err(error));
            }
        }
        Ok(Ok(()))
    }
}

/// The text of an attachment that is refused.
pub(super) fn refusal(
    attached: Result<Result<(), ProceduralCarrierError>, CodecError>,
) -> Option<String> {
    match attached {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(error.to_string()),
        Err(error) => Some(error.to_string()),
    }
}

#[cfg(test)]
mod tests;
