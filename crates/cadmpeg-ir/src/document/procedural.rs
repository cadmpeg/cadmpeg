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

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::geometry::Surface {}
    impl Sealed for crate::geometry::Curve {}
    impl Sealed for crate::geometry::ProceduralSurface {}
    impl Sealed for crate::geometry::ProceduralCurve {}
}

/// A carrier (`Surface` or `Curve`) paired with its procedural construction.
pub trait ProceduralCarrier: sealed::Sealed + Sized + 'static {
    /// Carrier identity type.
    type Id: Clone + Eq;
    /// Procedural construction type.
    type Construction: Clone;
    /// Procedural construction identity type.
    type ConstructionId: Eq;

    /// Singular noun used in error messages (`"surface"` or `"curve"`).
    const NOUN: &'static str;
    /// Slot in [`ProceduralIndex`].
    const FAMILY: usize;

    /// Identity of this carrier.
    fn id(&self) -> &Self::Id;
    /// String form of a carrier identity.
    fn id_str(id: &Self::Id) -> &str;
    /// Procedural construction referenced by this carrier, if any.
    fn procedural_construction(&self) -> Option<&Self::ConstructionId>;
    /// Identity of `construction`.
    fn construction_id(construction: &Self::Construction) -> &Self::ConstructionId;
    /// String form of a construction identity.
    fn construction_id_str(id: &Self::ConstructionId) -> &str;
    /// Carriers in `topology`.
    fn carriers(topology: &Topology) -> &[Self];
    /// Constructions in `topology`.
    fn constructions(topology: &Topology) -> &[Self::Construction];
    /// Mutable carrier and construction arenas in `topology`.
    fn carriers_and_constructions_mut(
        topology: &mut Topology,
    ) -> (&mut Vec<Self>, &mut Vec<Self::Construction>);
    /// Attach `procedural` to this carrier.
    fn attach(&mut self, procedural: &Self::Construction) -> Result<(), ProceduralCarrierError>;
}

/// A procedural construction paired with its owning carrier type.
pub trait ProceduralConstruction: sealed::Sealed + Clone + 'static {
    /// Carrier type that owns this construction.
    type Carrier: ProceduralCarrier<Construction = Self>;
}

impl ProceduralConstruction for ProceduralSurface {
    type Carrier = Surface;
}

impl ProceduralConstruction for ProceduralCurve {
    type Carrier = Curve;
}

impl ProceduralCarrier for Surface {
    type Id = SurfaceId;
    type Construction = ProceduralSurface;
    type ConstructionId = ProceduralSurfaceId;

    const NOUN: &'static str = "surface";
    const FAMILY: usize = 0;

    fn id(&self) -> &SurfaceId {
        &self.id
    }
    fn id_str(id: &SurfaceId) -> &str {
        id.as_str()
    }
    fn procedural_construction(&self) -> Option<&ProceduralSurfaceId> {
        self.geometry.procedural_construction()
    }
    fn construction_id(construction: &ProceduralSurface) -> &ProceduralSurfaceId {
        &construction.id
    }
    fn construction_id_str(id: &ProceduralSurfaceId) -> &str {
        id.as_str()
    }
    fn carriers(topology: &Topology) -> &[Self] {
        &topology.surfaces
    }
    fn constructions(topology: &Topology) -> &[ProceduralSurface] {
        &topology.procedural_surfaces
    }
    fn carriers_and_constructions_mut(
        topology: &mut Topology,
    ) -> (&mut Vec<Self>, &mut Vec<ProceduralSurface>) {
        (&mut topology.surfaces, &mut topology.procedural_surfaces)
    }
    fn attach(&mut self, procedural: &ProceduralSurface) -> Result<(), ProceduralCarrierError> {
        Surface::attach(self, procedural)
    }
}

impl ProceduralCarrier for Curve {
    type Id = CurveId;
    type Construction = ProceduralCurve;
    type ConstructionId = ProceduralCurveId;

    const NOUN: &'static str = "curve";
    const FAMILY: usize = 1;

    fn id(&self) -> &CurveId {
        &self.id
    }
    fn id_str(id: &CurveId) -> &str {
        id.as_str()
    }
    fn procedural_construction(&self) -> Option<&ProceduralCurveId> {
        self.geometry.procedural_construction()
    }
    fn construction_id(construction: &ProceduralCurve) -> &ProceduralCurveId {
        &construction.id
    }
    fn construction_id_str(id: &ProceduralCurveId) -> &str {
        id.as_str()
    }
    fn carriers(topology: &Topology) -> &[Self] {
        &topology.curves
    }
    fn constructions(topology: &Topology) -> &[ProceduralCurve] {
        &topology.procedural_curves
    }
    fn carriers_and_constructions_mut(
        topology: &mut Topology,
    ) -> (&mut Vec<Self>, &mut Vec<ProceduralCurve>) {
        (&mut topology.curves, &mut topology.procedural_curves)
    }
    fn attach(&mut self, procedural: &ProceduralCurve) -> Result<(), ProceduralCarrierError> {
        Curve::attach(self, procedural)
    }
}

/// Owned indexes for a scope that only appends carriers and constructions.
/// Existing carrier identities, construction references, and arena order must
/// remain unchanged. Each accepted attachment updates its indexed ownership.
/// Discard this index before moving the model or replacing, removing, or reordering arena entries.
#[derive(Default)]
pub struct ProceduralIndex {
    model: Option<*const Topology>,
    families: [FamilyIndex; 2],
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

    /// Admit one procedural carrier attachment.
    pub fn add<P: ProceduralConstruction>(
        &mut self,
        geometry: &mut Topology,
        owner: &<P::Carrier as ProceduralCarrier>::Id,
        procedural: P,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.add_carrier::<P::Carrier>(geometry, owner, procedural)
    }

    fn add_carrier<C: ProceduralCarrier>(
        &mut self,
        geometry: &mut Topology,
        owner: &C::Id,
        procedural: C::Construction,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.bind(geometry)?;
        let family = &mut self.families[C::FAMILY];
        family.sync(
            C::carriers(geometry),
            |carrier| {
                (
                    C::id_str(carrier.id()),
                    carrier
                        .procedural_construction()
                        .map(C::construction_id_str),
                )
            },
            C::constructions(geometry),
            |construction| C::construction_id_str(C::construction_id(construction)),
        )?;
        let slot = match family.owner(
            C::NOUN,
            C::id_str(owner),
            C::construction_id_str(C::construction_id(&procedural)),
            |slot| C::id_str(C::carriers(geometry)[slot].id()),
        ) {
            Ok(slot) => slot,
            Err(error) => return Ok(Err(error)),
        };
        if C::id_str(C::carriers(geometry)[slot].id()) != C::id_str(owner) {
            return Err(CodecError::malformed("procedural admission prefix changed"));
        }
        let associated = C::carriers(geometry)[slot]
            .procedural_construction()
            .is_some();
        let result = geometry.attach_procedural::<C>(slot, procedural);
        if result.is_ok() {
            let construction = C::constructions(geometry).last().ok_or_else(|| {
                CodecError::malformed("procedural attachment appended no construction")
            })?;
            let construction = C::construction_id_str(C::construction_id(construction));
            let family = &mut self.families[C::FAMILY];
            if !associated {
                family.associate(construction, slot);
            }
            family.constructions.insert(construction.to_owned());
            family.construction_count = C::constructions(geometry).len();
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
    pub fn add<P: ProceduralConstruction>(
        &mut self,
        model: &mut Topology,
        owner: &<P::Carrier as ProceduralCarrier>::Id,
        procedural: P,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        self.index.add(model, owner, procedural)
    }
}

impl Topology {
    /// Attach an owned batch using one index. Semantic rejection keeps
    /// the accepted prefix, as repeated single attachments do.
    pub fn add_procedural_batch<P: ProceduralConstruction>(
        &mut self,
        rows: Vec<(<P::Carrier as ProceduralCarrier>::Id, P)>,
    ) -> Result<Result<(), ProceduralCarrierError>, CodecError> {
        let mut admission = ProceduralAdmission::new(self);
        for (owner, procedural) in rows {
            if let Err(error) = admission.add(self, &owner, procedural)? {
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
