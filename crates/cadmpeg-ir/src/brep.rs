// SPDX-License-Identifier: Apache-2.0
//! The current geometry of a document: B-rep topology, its carriers, and
//! subdivision surfaces.

use crate::topology::ChildLists;
use std::collections::HashMap;

use cadmpeg_core::decode::extend_unique;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{ser::SerializeStruct, Deserialize, Deserializer, Serialize, Serializer};

use crate::arenas::home::{
    declare_home_arenas, declare_home_merge, declare_home_rewrite, declare_home_zero, sorted_rows,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{
    pcurve::Pcurve, Curve, CurveGeometry, ProceduralCurve, ProceduralCurveRow, ProceduralSurface,
    ProceduralSurfaceRow, Surface, SurfaceGeometry,
};
use crate::identity_hash::FastBuildHasher;
use crate::ids::{BodyId, CurveId, ProceduralCurveId, ProceduralSurfaceId, ShellId, SurfaceId};
use crate::subd::SubdSurface;
use crate::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};

mod owners;
pub mod procedural;
pub mod wire_body;

/// Calls `$target` with the arenas of [`Topology`] and, after them, `$rest`:
/// each with its class token and its home token, as
/// [`classified_arena_registry!`](crate::document::classified_arena_registry)
/// states every arena.
#[doc(hidden)]
#[macro_export]
macro_rules! with_geometry_arenas {
    ([$($target:tt)+] [$($prefix:ident;)?] $($rest:tt)*) => {
        $($target)+! {
            $($prefix;)?
            bodies: Body, model, geometry, "Body arena.", [];
            regions: Region, model, geometry, "Region arena.", [];
            shells: Shell, model, geometry, "Shell arena.", [];
            faces: Face, model, geometry, "Face arena.", [];
            loops: Loop, model, geometry, "Loop arena.", [];
            coedges: Coedge, model, geometry, "Coedge arena.", [];
            edges: Edge, model, geometry, "Edge arena.", [];
            vertices: Vertex, model, geometry, "Vertex arena.", [];
            points: Point, model, geometry, "Point arena.", [];
            surfaces: Surface, model, geometry, "Surface arena.", [], [cfg_attr(feature = "schema", schemars(with = "Vec<Surface>"))];
            curves: Curve, model, geometry, "Curve arena.", [], [cfg_attr(feature = "schema", schemars(with = "Vec<Curve>"))];
            subds: SubdSurface, model, geometry, "Subdivision surface arena.", [];
            pcurves: Pcurve, model, geometry, "Pcurve arena.", [];
            procedural_surfaces: ProceduralSurface, model, geometry, "Procedural surface arena.", [], [cfg_attr(feature = "schema", schemars(with = "Vec<ProceduralSurface>"))];
            procedural_curves: ProceduralCurve, model, geometry, "Procedural curve arena.", [], [cfg_attr(feature = "schema", schemars(with = "Vec<ProceduralCurve>"))];
            $($rest)*
        }
    };
}
#[doc(hidden)]
pub use with_geometry_arenas;

struct SolvedGeometryWire<'a, T>(&'a T);

impl<T: Serialize> Serialize for SolvedGeometryWire<'_, T> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("Geometry", 2)?;
        state.serialize_field("kind", "solved")?;
        state.serialize_field("value", self.0)?;
        state.end()
    }
}

pub(crate) struct SurfaceWire<'a>(pub(crate) &'a Surface);

impl Serialize for SurfaceWire<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        CarrierWire {
            name: "Surface",
            len: 3,
            id: &self.0.id,
            geometry: &self.0.geometry,
            solved_cache: self.0.geometry.solved_cache(),
            parameter_range: None::<&()>,
            source_object: self.0.source_object.as_ref(),
        }
        .serialize(serializer)
    }
}

struct CarrierWire<'a, Id, G, C, R, O> {
    name: &'static str,
    len: usize,
    id: &'a Id,
    geometry: &'a G,
    solved_cache: Option<&'a C>,
    parameter_range: Option<&'a R>,
    source_object: Option<&'a O>,
}

impl<Id: Serialize, G: Serialize, C: Serialize, R: Serialize, O: Serialize> Serialize
    for CarrierWire<'_, Id, G, C, R, O>
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct(self.name, self.len)?;
        state.serialize_field("id", self.id)?;
        match self.solved_cache {
            Some(cache) => state.serialize_field("geometry", &SolvedGeometryWire(cache))?,
            None => state.serialize_field("geometry", self.geometry)?,
        }
        if let Some(range) = self.parameter_range {
            state.serialize_field("parameter_range", range)?;
        }
        if let Some(source_object) = self.source_object {
            state.serialize_field("source_object", source_object)?;
        }
        state.end()
    }
}

impl crate::arena_records::RecordWeight for SurfaceWire<'_> {
    const HEAVY: bool = false;

    fn weight(&self) -> usize {
        use crate::geometry::SolvedSurfaceGeometry;
        let n = match &self.0.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(n))
            | SurfaceGeometry::Procedural {
                cache: Some(SolvedSurfaceGeometry::Nurbs(n)),
                ..
            } => n
                .u_count()
                .checked_mul(n.v_count())
                .unwrap_or(crate::arena_records::INTRA_PARALLEL_WEIGHT * 32),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(p))
            | SurfaceGeometry::Procedural {
                cache: Some(SolvedSurfaceGeometry::Polygonal(p)),
                ..
            } => p
                .vertices()
                .len()
                .checked_add(p.triangles().len())
                .unwrap_or(crate::arena_records::INTRA_PARALLEL_WEIGHT * 32),
            _ => 0,
        };
        1 + n / 32
    }
}

pub(crate) struct CurveWire<'a>(pub(crate) &'a Curve);

impl crate::arena_records::RecordWeight for CurveWire<'_> {
    const HEAVY: bool = false;

    fn weight(&self) -> usize {
        use crate::geometry::SolvedCurveGeometry;
        let n = match &self.0.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(n))
            | CurveGeometry::Procedural {
                cache: Some(SolvedCurveGeometry::Nurbs(n)),
                ..
            } => n.pole_count(),
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(p))
            | CurveGeometry::Procedural {
                cache: Some(SolvedCurveGeometry::Polyline(p)),
                ..
            } => p.point_count(),
            _ => 0,
        };
        1 + n / 32
    }
}

impl Serialize for CurveWire<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        CarrierWire {
            name: "Curve",
            len: 4,
            id: &self.0.id,
            geometry: &self.0.geometry,
            solved_cache: self.0.geometry.solved_cache(),
            parameter_range: self.0.parameter_range.as_ref(),
            source_object: self.0.source_object.as_ref(),
        }
        .serialize(serializer)
    }
}

pub(crate) trait ProceduralWireCarrier: procedural::ProceduralCarrier {
    /// The [`crate::arena_records::RecordWeight`] of one construction.
    fn row_weight(_procedural: &Self::Construction) -> usize {
        1
    }
    fn serialize_row<S: Serializer>(
        owner: Self::Id,
        procedural: &Self::Construction,
        serializer: S,
    ) -> Result<S::Ok, S::Error>;
}

/// Program text in one unit of record weight.
const PROGRAM_BYTES_PER_WEIGHT: usize = 128;

impl ProceduralWireCarrier for Surface {
    /// A T-spline row writes its whole program, so rows that hold large ones
    /// go to chunks of their own, and a chunk's text stays bounded.
    fn row_weight(procedural: &ProceduralSurface) -> usize {
        match procedural.definition() {
            ProceduralSurfaceDefinition::TSpline { construction } => {
                let program = construction.subtransform().inline();
                1 + (program.program.as_str().len() + program.values.as_str().len())
                    / PROGRAM_BYTES_PER_WEIGHT
            }
            _ => 1,
        }
    }
    fn serialize_row<S: Serializer>(
        owner: SurfaceId,
        procedural: &ProceduralSurface,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        ProceduralSurfaceRow::new(owner, procedural).serialize(serializer)
    }
}

impl ProceduralWireCarrier for Curve {
    fn serialize_row<S: Serializer>(
        owner: CurveId,
        procedural: &ProceduralCurve,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        ProceduralCurveRow::new(owner, procedural).serialize(serializer)
    }
}

pub(crate) struct ProceduralWire<'a, C: ProceduralWireCarrier> {
    pub(crate) owner: Option<&'a C::Id>,
    pub(crate) procedural: &'a C::Construction,
}

impl<C: ProceduralWireCarrier> crate::arena_records::RecordWeight for ProceduralWire<'_, C> {
    const HEAVY: bool = false;

    fn weight(&self) -> usize {
        C::row_weight(self.procedural)
    }
}

impl<C: ProceduralWireCarrier> Serialize for ProceduralWire<'_, C> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let owner = self.owner.ok_or_else(|| {
            <S::Error as serde::ser::Error>::custom(procedural::missing_owner_message(
                C::NOUN,
                C::construction_id_str(C::construction_id(self.procedural)),
            ))
        })?;
        C::serialize_row(owner.clone(), self.procedural, serializer)
    }
}

macro_rules! model_write_type {
    (surfaces, $ty:ty, $l:lifetime) => { Vec<SurfaceWire<$l>> };
    (curves, $ty:ty, $l:lifetime) => { Vec<CurveWire<$l>> };
    (procedural_surfaces, $ty:ty, $l:lifetime) => { Vec<ProceduralWire<$l, Surface>> };
    (procedural_curves, $ty:ty, $l:lifetime) => { Vec<ProceduralWire<$l, Curve>> };
    ($field:ident, $ty:ty, $l:lifetime) => { &$l Vec<$ty> };
}

macro_rules! model_write_value {
    ($model:expr, surfaces) => {
        $model.surfaces.iter().map(SurfaceWire).collect()
    };
    ($model:expr, curves) => {
        $model.curves.iter().map(CurveWire).collect()
    };
    ($model:expr, procedural_surfaces) => {{
        if $model.procedural_surfaces.is_empty() {
            Vec::new()
        } else {
            let owners = $model.procedural_surface_owners();
            $model
                .procedural_surfaces
                .iter()
                .map(|procedural| ProceduralWire::<Surface> {
                    owner: owners.get(procedural.id.as_str()),
                    procedural,
                })
                .collect()
        }
    }};
    ($model:expr, procedural_curves) => {{
        if $model.procedural_curves.is_empty() {
            Vec::new()
        } else {
            let owners = $model.procedural_curve_owners();
            $model
                .procedural_curves
                .iter()
                .map(|procedural| ProceduralWire::<Curve> {
                    owner: owners.get(procedural.id.as_str()),
                    procedural,
                })
                .collect()
        }
    }};
    ($model:expr, $field:ident) => {
        &$model.$field
    };
}

macro_rules! model_read_type {
    (procedural_surfaces, $ty:ty) => { Vec<ProceduralSurfaceRow> };
    (procedural_curves, $ty:ty) => { Vec<ProceduralCurveRow> };
    ($field:ident, $ty:ty) => { Vec<$ty> };
}

macro_rules! model_read_value {
    ($wire:expr, procedural_surfaces) => {
        Vec::new()
    };
    ($wire:expr, procedural_curves) => {
        Vec::new()
    };
    ($wire:expr, $field:ident) => {
        std::mem::take(&mut $wire.$field)
    };
}

macro_rules! sorted_model_type {
    (surfaces, $ty:ty, $l:lifetime) => { Vec<SurfaceWire<$l>> };
    (curves, $ty:ty, $l:lifetime) => { Vec<CurveWire<$l>> };
    (procedural_surfaces, $ty:ty, $l:lifetime) => { Vec<ProceduralWire<$l, Surface>> };
    (procedural_curves, $ty:ty, $l:lifetime) => { Vec<ProceduralWire<$l, Curve>> };
    ($field:ident, $ty:ty, $l:lifetime) => { Vec<&$l $ty> };
}

macro_rules! sorted_model_value {
    ($model:expr, surfaces) => {
        sorted_rows(&$model.surfaces, |value| SurfaceWire(value))
    };
    ($model:expr, curves) => {
        sorted_rows(&$model.curves, |value| CurveWire(value))
    };
    ($model:expr, procedural_surfaces) => {
        if $model.procedural_surfaces.is_empty() {
            Vec::new()
        } else {
            let owners = $model.procedural_surface_owners();
            sorted_rows(&$model.procedural_surfaces, |procedural| ProceduralWire::<
                Surface,
            > {
                owner: owners.get(procedural.id.as_str()),
                procedural,
            })
        }
    };
    ($model:expr, procedural_curves) => {
        if $model.procedural_curves.is_empty() {
            Vec::new()
        } else {
            let owners = $model.procedural_curve_owners();
            sorted_rows(&$model.procedural_curves, |procedural| ProceduralWire::<
                Curve,
            > {
                owner: owners.get(procedural.id.as_str()),
                procedural,
            })
        }
    };
    ($model:expr, $field:ident) => {
        sorted_rows(&$model.$field, |value| value)
    };
}

macro_rules! declare_topology {
    ($($field:ident: $ty:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        /// The current geometry: B-rep topology, its carriers, and
        /// subdivision surfaces, each arena sorted by identity.
        #[derive(Debug, Clone, Default, PartialEq, cadmpeg_derive::StructuralOrd)]
        pub struct Topology {
            $(
                #[doc = $doc]
                pub $field: Vec<$ty>,
            )*
        }

        $(impl crate::arena_records::RecordWeight for $ty {
            const HEAVY: bool = false;
        })*

        declare_home_arenas!(Topology, $($field: $ty;)*);
        declare_home_zero!(Topology, {$($field,)*});
        declare_home_rewrite!(Topology, $($field: $ty;)*);

        impl crate::schema::rewrite::typed::RewriteIdentities for Topology {
            fn visit_identity_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                self.visit_typed_references(ctx, &mut |id, _| visitor(id))
            }
            fn visit_typed_references(&self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, visitor: &mut dyn FnMut(&str, crate::schema::rewrite::typed::ReferenceKind) -> Result<(), cadmpeg_core::CodecError>) -> Result<(), cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("nested topology references")?;
                let mut local = std::collections::HashSet::new();
                $(for entity in &self.$field {local.insert((entity.id.as_str(), <$ty as crate::schema::EntitySchema>::KIND));})*
                $(self.$field.visit_typed_references(ctx, &mut |id, kind| match kind {
                    crate::schema::rewrite::typed::ReferenceKind::Arena(arena) if local.contains(&(id, arena)) => Ok(()),
                    _ => visitor(id, kind),
                })?;)*
                Ok(())
            }
            fn rewrite_identities(self, ctx: &cadmpeg_core::decode::DecodeContext<'_>, map: &mut crate::schema::rewrite::typed::IdentityMap<'_>) -> Result<Self,cadmpeg_core::CodecError> {
                let _depth = ctx.enter_nested("nested topology identities")?;
                Ok(Self {$($field: self.$field.rewrite_identities(ctx,map)?,)*})
            }
        }

        #[cfg(feature = "schema")]
        impl JsonSchema for Topology {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                "Topology".into()
            }

            fn schema_id() -> std::borrow::Cow<'static, str> {
                concat!(module_path!(), "::Topology").into()
            }

            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                let mut schema = TopologyReadWire::json_schema(generator);
                schema.ensure_object().remove("additionalProperties");
                schema.ensure_object().insert(
                    "description".into(),
                    "The current geometry: B-rep topology, its carriers, and subdivision surfaces.".into(),
                );
                schema
            }
        }

        #[derive(Serialize)]
        struct TopologyWriteWire<'a> {
            $(
                $(#[$attribute])*
                #[serde(serialize_with = "crate::arena_records::records")]
                $field: model_write_type!($field, $ty, 'a),
            )*
        }

        #[derive(Default, Deserialize)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[cfg_attr(feature = "schema", schemars(rename = "Topology"))]
        #[serde(deny_unknown_fields)]
        pub(crate) struct TopologyReadWire {
            $(
                $(#[$attribute])*
                $($(#[$schema_attr])*)?
                #[doc = $doc]
                pub(crate) $field: model_read_type!($field, $ty),
            )*
        }

        impl Topology {
            pub(crate) fn deserialize_direct<'de, D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                cadmpeg_core::absent_key::deserialize_admitted(
                    deserializer,
                    |wire: TopologyReadWire| {
                        Self::from_read_wire(wire, &mut |_, _, error| Err(error))
                    },
                )
            }

            pub(crate) const READ_FIELDS: &'static [&'static str] = &[$(stringify!($field)),*];

            pub(crate) fn from_read_wire<E>(
                mut wire: TopologyReadWire,
                refused: &mut dyn FnMut(&str, &str, String) -> Result<(), E>,
            ) -> Result<Self, E> {
                let procedural_surfaces = std::mem::take(&mut wire.procedural_surfaces);
                let procedural_curves = std::mem::take(&mut wire.procedural_curves);
                let mut topology = Self {
                    $($field: model_read_value!(wire, $field),)*
                };
                let mut admission = procedural::ProceduralIndex::new(&topology);
                for wire in procedural_surfaces {
                    let (owner, procedural) = wire.into_parts();
                    let id = procedural.id.as_str().to_owned();
                    let attached = admission.add(&mut topology, &owner, procedural);
                    if let Some(error) = procedural::refusal(attached) {
                        refused("procedural_surfaces", &id, error)?;
                    }
                }
                for wire in procedural_curves {
                    let (owner, procedural) = wire.into_parts();
                    let id = procedural.id.as_str().to_owned();
                    let attached = admission.add(&mut topology, &owner, procedural);
                    if let Some(error) = procedural::refusal(attached) {
                        refused("procedural_curves", &id, error)?;
                    }
                }
                Ok(topology)
            }
        }

        impl Topology {
            pub(crate) fn serialize_direct<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                if !self.is_finalized() {
                    return self.sorted().serialize(serializer);
                }
                TopologyWriteWire {
                    $($field: model_write_value!(self, $field),)*
                }
                .serialize(serializer)
            }

            fn serialize_erased(
                &self,
                serializer: cadmpeg_core::serde_erase::SerAdapter<'_>,
            ) -> Result<(), cadmpeg_core::serde_erase::SerError> {
                self.serialize_direct(serializer)
            }
        }

        impl Serialize for Topology {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                cadmpeg_core::serde_erase::serialize_with(serializer, |adapter| {
                    self.serialize_erased(adapter)
                })
            }
        }

        impl<'de> Deserialize<'de> for Topology {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                Topology::deserialize_direct(deserializer)
            }
        }
        /// Every topology arena borrowed in canonical identity order.
        #[derive(Serialize)]
        pub(crate) struct SortedTopology<'a> {
            $($(#[$attribute])* #[serde(serialize_with = "crate::arena_records::records")] $field: sorted_model_type!($field, $ty, 'a),)*
        }

        impl Topology {
            pub(crate) fn sorted(&self) -> SortedTopology<'_> {
                SortedTopology { $($field: sorted_model_value!(self, $field),)* }
            }

            /// The identity of each record, arena by arena.
            #[doc(hidden)]
            pub fn identities(&self) -> impl Iterator<Item = &str> {
                std::iter::empty()
                    $(.chain(self.$field.iter().map(crate::schema::ArenaRecord::record_identity)))*
            }

            #[doc(hidden)]
            pub fn visit_projected_records<'a>(
                &'a self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                mut wanted: impl FnMut(&str) -> bool,
                mut visit: impl FnMut(
                    &'a str,
                    Result<serde_json::Value, cadmpeg_core::CodecError>,
                ) -> Result<(), cadmpeg_core::CodecError>,
            ) -> Result<(), cadmpeg_core::CodecError> {
                $(for record in &self.$field {
                    let id = crate::schema::ArenaRecord::record_identity(record);
                    if wanted(id) {
                        visit(
                            id,
                            crate::schema::structural::project(
                                ctx,
                                record,
                                "annotated delta record projection",
                            ),
                        )?;
                    }
                })*
                Ok(())
            }

            declare_home_merge!("topology");
        }
    };
}

with_geometry_arenas! { [declare_topology] [] }

/// Failure to attach a procedural construction to its sole carrier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ProceduralCarrierError {
    message: String,
}

impl ProceduralCarrierError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Procedural construction identities mapped to their unique owner. An owner
/// is what the caller holds of a carrier: its identity, its record, or its
/// place in a table.
pub struct ProceduralOwners<'a, Owner> {
    owners: HashMap<&'a str, Option<Owner>, FastBuildHasher>,
}

impl<'a, Owner: Copy> ProceduralOwners<'a, Owner> {
    /// Collects the claims of carriers on constructions. A construction that
    /// two claims name has no owner.
    #[must_use]
    pub fn from_claims(claims: impl IntoIterator<Item = (&'a str, Owner)>) -> Self {
        let mut owners = HashMap::default();
        extend_unique(&mut owners, claims);
        Self { owners }
    }

    /// Returns the unique owner of `construction`, absent when no claim or
    /// more than one claim names it.
    #[must_use]
    pub fn get(&self, construction: &str) -> Option<Owner> {
        self.owners.get(construction).copied().flatten()
    }
}

impl<'a, Id> ProceduralOwners<'a, &'a Id> {
    /// Returns the unique owning carrier of every construction that `carriers`
    /// names.
    #[must_use]
    pub fn of<C: procedural::ProceduralCarrier<Id = Id>>(carriers: &'a [C]) -> Self {
        Self::from_claims(carriers.iter().filter_map(|carrier| {
            let construction = carrier.procedural_construction()?;
            Some((C::construction_id_str(construction), carrier.id()))
        }))
    }
}

/// Every carrier that states each procedural construction as its own, in the
/// order of `carriers`. A sound model lists one carrier for each construction.
pub fn procedural_carriers<C: procedural::ProceduralCarrier>(
    carriers: &[C],
) -> HashMap<&str, Vec<&C>, FastBuildHasher> {
    let mut by_construction = HashMap::<&str, Vec<&C>, FastBuildHasher>::default();
    for carrier in carriers {
        if let Some(construction) = carrier.procedural_construction() {
            by_construction
                .entry(C::construction_id_str(construction))
                .or_default()
                .push(carrier);
        }
    }
    by_construction
}

impl Topology {
    /// Adds `surface`, a cage that the source holds as an object of its own,
    /// with the body, region, and shell that hold it (§5.6): the shell's
    /// `members` list the cage and nothing else, and the body is a solid where
    /// every edge of the cage borders two of its faces and a sheet otherwise.
    /// Returns the body, for the caller to state the object's display name,
    /// colour, and visibility.
    pub fn push_cage_object(
        &mut self,
        surface: SubdSurface,
        body: crate::ids::BodyId,
        region: crate::ids::RegionId,
        shell: crate::ids::ShellId,
    ) -> &mut Body {
        let kind = if surface.cage.is_closed() {
            crate::topology::BodyKind::Solid
        } else {
            crate::topology::BodyKind::Sheet
        };
        let mut cage_shell = Shell::new(shell.clone(), region.clone());
        cage_shell.members.push(crate::topology::ShellMember::Subd {
            id: surface.id.clone(),
        });
        self.subds.push(surface);
        self.shells.push(cage_shell);
        self.regions
            .push(Region::new(region, body.clone(), vec![shell]));
        let index = self.bodies.len();
        self.bodies.push(Body::new(body, kind));
        &mut self.bodies[index]
    }

    /// Returns the unique carrier that carries `construction`.
    #[must_use]
    pub fn procedural_owner<C: procedural::ProceduralCarrier>(
        &self,
        construction: &C::ConstructionId,
    ) -> Option<&C::Id> {
        let mut owners = C::carriers(self)
            .iter()
            .filter(|carrier| carrier.procedural_construction() == Some(construction));
        let owner = owners.next()?.id();
        owners.next().is_none().then_some(owner)
    }

    /// Returns the unique surface that carries `construction`.
    #[must_use]
    pub fn procedural_surface_owner(
        &self,
        construction: &ProceduralSurfaceId,
    ) -> Option<&SurfaceId> {
        self.procedural_owner::<Surface>(construction)
    }

    /// Returns the unique curve that carries `construction`.
    #[must_use]
    pub fn procedural_curve_owner(&self, construction: &ProceduralCurveId) -> Option<&CurveId> {
        self.procedural_owner::<Curve>(construction)
    }

    /// Returns the unique owning surface of every procedural surface construction.
    ///
    /// Each lookup equals [`Model::procedural_surface_owner`].
    #[must_use]
    pub fn procedural_surface_owners(&self) -> ProceduralOwners<'_, &SurfaceId> {
        ProceduralOwners::of(&self.surfaces)
    }

    /// Returns the unique owning curve of every procedural curve construction.
    ///
    /// Each lookup equals [`Model::procedural_curve_owner`].
    #[must_use]
    pub fn procedural_curve_owners(&self) -> ProceduralOwners<'_, &CurveId> {
        ProceduralOwners::of(&self.curves)
    }

    /// Attach a procedural construction to its owning carrier.
    pub fn add_procedural<C: procedural::ProceduralCarrier>(
        &mut self,
        owner: &C::Id,
        procedural: C::Construction,
    ) -> Result<(), ProceduralCarrierError> {
        let owner_id = C::id_str(owner);
        let construction_id = C::construction_id_str(C::construction_id(&procedural));
        let index = procedural::owner_slot(
            C::NOUN,
            owner_id,
            construction_id,
            C::constructions(self).iter().any(|existing| {
                C::construction_id_str(C::construction_id(existing)) == construction_id
            }),
            || {
                let mut owner_index = None;
                for (index, carrier) in C::carriers(self).iter().enumerate() {
                    let is_owner = C::id_str(carrier.id()) == owner_id;
                    if owner_index.is_none() && is_owner {
                        owner_index = Some(index);
                    }
                    if !is_owner
                        && carrier
                            .procedural_construction()
                            .is_some_and(|construction| {
                                C::construction_id_str(construction) == construction_id
                            })
                    {
                        return Err(C::id_str(carrier.id()));
                    }
                }
                Ok(owner_index)
            },
        )?;
        self.attach_procedural::<C>(index, procedural)
    }

    pub(crate) fn attach_procedural<C: procedural::ProceduralCarrier>(
        &mut self,
        index: usize,
        procedural: C::Construction,
    ) -> Result<(), ProceduralCarrierError> {
        let (carriers, constructions) = C::carriers_and_constructions_mut(self);
        carriers[index].attach(&procedural)?;
        constructions.push(procedural);
        Ok(())
    }

    /// Append a new carrier with the construction that defines it. The model
    /// holds neither identity yet.
    pub fn add_constructed<C: procedural::ProceduralCarrier>(
        &mut self,
        mut carrier: C,
        procedural: C::Construction,
    ) -> Result<(), ProceduralCarrierError> {
        carrier.attach(&procedural)?;
        let (carriers, constructions) = C::carriers_and_constructions_mut(self);
        carriers.push(carrier);
        constructions.push(procedural);
        Ok(())
    }

    /// Attach a procedural surface to its owning carrier.
    pub fn add_procedural_surface(
        &mut self,
        owner: &SurfaceId,
        procedural: ProceduralSurface,
    ) -> Result<(), ProceduralCarrierError> {
        self.add_procedural::<Surface>(owner, procedural)
    }

    /// Attach a procedural curve to its owning carrier.
    pub fn add_procedural_curve(
        &mut self,
        owner: &CurveId,
        procedural: ProceduralCurve,
    ) -> Result<(), ProceduralCarrierError> {
        self.add_procedural::<Curve>(owner, procedural)
    }
}

impl Topology {
    /// Every face of `shell` the document states, the faces whose
    /// [`Face::shell`] names it, in arena order. For reference walks.
    pub fn stated_shell_faces<'a, 'b>(
        &'a self,
        shell: &'b ShellId,
    ) -> impl Iterator<Item = &'a Face> + use<'a, 'b> {
        self.faces.iter().filter(move |face| &face.shell == shell)
    }

    /// Every region of `body` the document states, the regions whose
    /// [`Region::body`] names it, in arena order. For reference walks.
    pub fn stated_body_regions<'a, 'b>(
        &'a self,
        body: &'b BodyId,
    ) -> impl Iterator<Item = &'a Region> + use<'a, 'b> {
        self.regions
            .iter()
            .filter(move |region| &region.body == body)
    }

    /// Every shell's faces and every body's regions, derived from the parent
    /// pointers in one pass over each arena.
    #[must_use]
    pub fn child_lists(&self) -> ChildLists<'_> {
        ChildLists::of(&self.bodies, &self.regions, &self.shells, &self.faces)
    }

    /// Identifiers of all region-through-pcurve topology records in this
    /// geometry (`regions`, `shells`, `faces`, `loops`, `coedges`, `edges`,
    /// `vertices`, and `pcurves`).
    pub fn topology_and_pcurve_ids(&self) -> impl Iterator<Item = &str> {
        self.regions
            .iter()
            .map(|record| record.id.as_str())
            .chain(self.shells.iter().map(|record| record.id.as_str()))
            .chain(self.faces.iter().map(|record| record.id.as_str()))
            .chain(self.loops.iter().map(|record| record.id.as_str()))
            .chain(self.coedges.iter().map(|record| record.id.as_str()))
            .chain(self.edges.iter().map(|record| record.id.as_str()))
            .chain(self.vertices.iter().map(|record| record.id.as_str()))
            .chain(self.pcurves.iter().map(|record| record.id.as_str()))
    }

    /// Returns whether any transferred geometric carrier is populated: points,
    /// vertices, edges, coedges, loops, faces, subds, pcurves, or a known
    /// solved or procedural surface or curve. Empty container records
    /// (`bodies`, `regions`, `shells`) alone do not count.
    #[must_use]
    pub fn has_transferred_geometry(&self) -> bool {
        use crate::geometry::procedural_curves::ProceduralCurveDefinition;
        use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

        !self.points.is_empty()
            || !self.vertices.is_empty()
            || !self.edges.is_empty()
            || !self.coedges.is_empty()
            || !self.loops.is_empty()
            || !self.faces.is_empty()
            || !self.subds.is_empty()
            || !self.pcurves.is_empty()
            || self.surfaces.iter().any(|surface| {
                surface
                    .geometry
                    .solved()
                    .is_some_and(|solved| !matches!(solved, SolvedSurfaceGeometry::Unknown { .. }))
            })
            || self.curves.iter().any(|curve| {
                curve
                    .geometry
                    .solved()
                    .is_some_and(|solved| !matches!(solved, SolvedCurveGeometry::Unknown { .. }))
            })
            || self.procedural_surfaces.iter().any(|surface| {
                !matches!(
                    surface.definition(),
                    ProceduralSurfaceDefinition::Unknown { .. }
                )
            })
            || self.procedural_curves.iter().any(|curve| {
                !matches!(
                    curve.definition(),
                    ProceduralCurveDefinition::Unknown { .. }
                )
            })
    }
}
