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

trait CarrierSlot {
    type Id: PartialEq + Clone + std::fmt::Display;
    type Cache;
    const NOUN: &'static str;

    fn is_stated(solved: &Self::Cache) -> bool;
    fn unknown() -> Self::Cache;
    fn state(&mut self) -> CarrierState<'_, Self::Id, Self::Cache>;
    fn set_procedural(&mut self, construction: Self::Id, cache: Option<Self::Cache>);
}

enum CarrierState<'a, Id, Solved> {
    Procedural {
        construction: &'a Id,
        has_cache: bool,
    },
    Solved(&'a mut Solved),
}

macro_rules! impl_carrier_slot {
    ($geometry:ty, $id:ty, $solved:ident, $noun:literal) => {
        impl CarrierSlot for $geometry {
            type Id = $id;
            type Cache = $solved;
            const NOUN: &'static str = $noun;

            fn is_stated(solved: &Self::Cache) -> bool {
                solved.is_stated()
            }
            fn unknown() -> Self::Cache {
                $solved::Unknown { record: None }
            }
            fn state(&mut self) -> CarrierState<'_, Self::Id, Self::Cache> {
                match self {
                    Self::Procedural {
                        construction,
                        cache,
                    } => CarrierState::Procedural {
                        construction,
                        has_cache: cache.is_some(),
                    },
                    Self::Solved(solved) => CarrierState::Solved(solved),
                }
            }
            fn set_procedural(&mut self, construction: Self::Id, cache: Option<Self::Cache>) {
                *self = Self::Procedural {
                    construction,
                    cache,
                };
            }
        }
    };
}

impl_carrier_slot!(
    SurfaceGeometry,
    ProceduralSurfaceId,
    SolvedSurfaceGeometry,
    "surface"
);
impl_carrier_slot!(
    CurveGeometry,
    ProceduralCurveId,
    SolvedCurveGeometry,
    "curve"
);

fn attach_carrier<G: CarrierSlot>(
    carrier_id: &impl std::fmt::Display,
    geometry: &mut G,
    construction_id: &G::Id,
    fitted: bool,
) -> Result<(), ProceduralCarrierError> {
    let noun = G::NOUN;
    let cache = match geometry.state() {
        CarrierState::Procedural {
            construction,
            has_cache: false,
        } if construction == construction_id => {
            if fitted {
                return Err(ProceduralCarrierError::new(format!(
                    "direct procedural {noun} {carrier_id} cannot carry a solved-cache tolerance"
                )));
            }
            return Ok(());
        }
        CarrierState::Procedural { construction, .. } => {
            return Err(ProceduralCarrierError::new(format!(
                "{noun} {carrier_id} is already owned by procedural construction {construction}"
            )));
        }
        CarrierState::Solved(solved) => std::mem::replace(solved, G::unknown()),
    };
    geometry.set_procedural(
        construction_id.clone(),
        (fitted || G::is_stated(&cache)).then_some(cache),
    );
    Ok(())
}

impl Surface {
    /// Make `procedural` the construction of this carrier. Its solved geometry
    /// becomes the construction's cache. Geometry that is not stated is no
    /// cache, except where the construction states the fit of one: that cache
    /// stays `Unknown`.
    pub fn attach(&mut self, procedural: &ProceduralSurface) -> Result<(), ProceduralCarrierError> {
        attach_carrier(
            &self.id,
            &mut self.geometry,
            &procedural.id,
            procedural.cache_fit_tolerance().is_some(),
        )
    }
}

impl Curve {
    /// Make `procedural` the construction of this carrier. Its solved geometry
    /// becomes the construction's cache. Geometry that is not stated is no
    /// cache, except where the construction states the fit of one: that cache
    /// stays `Unknown`.
    pub fn attach(&mut self, procedural: &ProceduralCurve) -> Result<(), ProceduralCarrierError> {
        attach_carrier(
            &self.id,
            &mut self.geometry,
            &procedural.id,
            procedural.cache_fit_tolerance().is_some(),
        )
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
    /// Start an index for one model. Each family indexes on first use.
    #[must_use]
    pub fn new(model: &Topology) -> Self {
        Self {
            model: Some(model),
            ..Self::default()
        }
    }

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
        add_family(
            &mut self.curves,
            owner.as_str(),
            &mut geometry.curves,
            &mut geometry.procedural_curves,
            procedural,
        )
    }

    /// Admit one surface attachment.
    pub fn add_surface(
        &mut self,
        geometry: &mut Topology,
        owner: &SurfaceId,
        procedural: ProceduralSurface,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.bind(geometry)?;
        add_family(
            &mut self.surfaces,
            owner.as_str(),
            &mut geometry.surfaces,
            &mut geometry.procedural_surfaces,
            procedural,
        )
    }
}

trait ProceduralEntry: Sized {
    type Construction;
    const NOUN: &'static str;
    fn carrier_ids(&self) -> (&str, Option<&str>);
    fn construction_id(construction: &Self::Construction) -> &str;
    fn attach(&mut self, construction: &Self::Construction) -> Result<(), ProceduralCarrierError>;
}

macro_rules! impl_procedural_entry {
    ($carrier:ty, $construction:ty, $id:ty, $noun:literal) => {
        impl ProceduralEntry for $carrier {
            type Construction = $construction;
            const NOUN: &'static str = $noun;
            fn carrier_ids(&self) -> (&str, Option<&str>) {
                (
                    self.id.as_str(),
                    self.geometry.procedural_construction().map(<$id>::as_str),
                )
            }
            fn construction_id(construction: &Self::Construction) -> &str {
                construction.id.as_str()
            }
            fn attach(
                &mut self,
                construction: &Self::Construction,
            ) -> Result<(), ProceduralCarrierError> {
                self.attach(construction)
            }
        }
    };
}

impl_procedural_entry!(Curve, ProceduralCurve, ProceduralCurveId, "curve");
impl_procedural_entry!(Surface, ProceduralSurface, ProceduralSurfaceId, "surface");

fn add_family<C: ProceduralEntry>(
    index: &mut FamilyIndex,
    owner: &str,
    carriers: &mut [C],
    constructions: &mut Vec<C::Construction>,
    procedural: C::Construction,
) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
    index.sync(carriers, C::carrier_ids, constructions, C::construction_id)?;
    let slot = match index.owner(C::NOUN, owner, C::construction_id(&procedural), |slot| {
        carriers[slot].carrier_ids().0
    }) {
        Ok(slot) => slot,
        Err(error) => return Ok(Err(error)),
    };
    if carriers[slot].carrier_ids().0 != owner {
        return Err(CodecError::malformed("procedural admission prefix changed"));
    }
    let associated = carriers[slot].carrier_ids().1.is_some();
    let result = carriers[slot].attach(&procedural);
    if result.is_ok() {
        constructions.push(procedural);
        let construction = C::construction_id(constructions.last().ok_or_else(|| {
            CodecError::malformed("procedural attachment appended no construction")
        })?);
        if !associated {
            index.associate(construction, slot);
        }
        index.constructions.insert(construction.to_owned());
        index.construction_count = constructions.len();
    }
    Ok(result)
}

impl Topology {
    /// Attach an owned batch using one index. Semantic rejection keeps
    /// the accepted prefix, as repeated single attachments do.
    pub fn add_procedural_curves(
        &mut self,
        rows: Vec<(CurveId, ProceduralCurve)>,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        let mut admission = ProceduralIndex::new(self);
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
        let mut admission = ProceduralIndex::new(self);
        for (owner, procedural) in rows {
            if let Err(error) = admission.add_surface(self, &owner, procedural)? {
                return Ok(Err(error));
            }
        }
        Ok(Ok(()))
    }
}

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
