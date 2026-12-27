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
    declare_home_arenas, declare_home_rewrite, declare_home_zero, sorted_rows, EntityRewrite,
    ModelRewriteError,
};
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
        let mut state = serializer.serialize_struct("Surface", 3)?;
        state.serialize_field("id", &self.0.id)?;
        match self.0.geometry.solved_cache() {
            Some(cache) => state.serialize_field("geometry", &SolvedGeometryWire(cache))?,
            None => state.serialize_field("geometry", &self.0.geometry)?,
        }
        if let Some(source_object) = &self.0.source_object {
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
        let mut state = serializer.serialize_struct("Curve", 4)?;
        state.serialize_field("id", &self.0.id)?;
        match self.0.geometry.solved_cache() {
            Some(cache) => state.serialize_field("geometry", &SolvedGeometryWire(cache))?,
            None => state.serialize_field("geometry", &self.0.geometry)?,
        }
        if let Some(range) = &self.0.parameter_range {
            state.serialize_field("parameter_range", range)?;
        }
        if let Some(source_object) = &self.0.source_object {
            state.serialize_field("source_object", source_object)?;
        }
        state.end()
    }
}

struct ProceduralSurfaceWire<'a> {
    owner: Option<&'a SurfaceId>,
    procedural: &'a ProceduralSurface,
}

impl Serialize for ProceduralSurfaceWire<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let owner = self.owner.ok_or_else(|| {
            <S::Error as serde::ser::Error>::custom(format_args!(
                "procedural surface {} has no unique owning surface",
                self.procedural.id
            ))
        })?;
        ProceduralSurfaceRow::new(owner.clone(), self.procedural).serialize(serializer)
    }
}

impl crate::arena_records::RecordWeight for ProceduralSurfaceWire<'_> {
    const HEAVY: bool = false;
}

struct ProceduralCurveWire<'a> {
    owner: Option<&'a CurveId>,
    procedural: &'a ProceduralCurve,
}

impl crate::arena_records::RecordWeight for ProceduralCurveWire<'_> {
    const HEAVY: bool = false;
}

impl Serialize for ProceduralCurveWire<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let owner = self.owner.ok_or_else(|| {
            <S::Error as serde::ser::Error>::custom(format_args!(
                "procedural curve {} has no unique owning curve",
                self.procedural.id
            ))
        })?;
        ProceduralCurveRow::new(owner.clone(), self.procedural).serialize(serializer)
    }
}

macro_rules! model_write_type {
    (surfaces, $ty:ty, $l:lifetime) => { Vec<SurfaceWire<$l>> };
    (curves, $ty:ty, $l:lifetime) => { Vec<CurveWire<$l>> };
    (procedural_surfaces, $ty:ty, $l:lifetime) => { Vec<ProceduralSurfaceWire<$l>> };
    (procedural_curves, $ty:ty, $l:lifetime) => { Vec<ProceduralCurveWire<$l>> };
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
                .map(|procedural| ProceduralSurfaceWire {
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
                .map(|procedural| ProceduralCurveWire {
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
    (procedural_surfaces, $ty:ty, $l:lifetime) => { Vec<ProceduralSurfaceWire<$l>> };
    (procedural_curves, $ty:ty, $l:lifetime) => { Vec<ProceduralCurveWire<$l>> };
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
            sorted_rows(&$model.procedural_surfaces, |procedural| {
                ProceduralSurfaceWire {
                    owner: owners.get(procedural.id.as_str()),
                    procedural,
                }
            })
        }
    };
    ($model:expr, procedural_curves) => {
        if $model.procedural_curves.is_empty() {
            Vec::new()
        } else {
            let owners = $model.procedural_curve_owners();
            sorted_rows(&$model.procedural_curves, |procedural| {
                ProceduralCurveWire {
                    owner: owners.get(procedural.id.as_str()),
                    procedural,
                }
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
                let _depth = ctx.enter_nested("nested topology references")?;
                let mut local = std::collections::HashSet::new();
                $(for entity in &self.$field {local.insert(entity.id.as_str());})*
                $(self.$field.visit_identity_references(ctx, &mut |id| if local.contains(id) {Ok(())} else {visitor(id)})?;)*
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
                let wire = TopologyReadWire::deserialize(deserializer)?;
                Self::from_read_wire(wire, &mut |_, _, error| Err(error))
                    .map_err(serde::de::Error::custom)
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
                let mut admission = procedural::ProceduralAdmission::new(&topology);
                for wire in procedural_surfaces {
                    let (owner, procedural) = wire.into_parts();
                    let id = procedural.id.as_str().to_owned();
                    let attached = admission.add_surface(&mut topology, &owner, procedural);
                    if let Some(error) = procedural::refusal(attached) {
                        refused("procedural_surfaces", &id, error)?;
                    }
                }
                for wire in procedural_curves {
                    let (owner, procedural) = wire.into_parts();
                    let id = procedural.id.as_str().to_owned();
                    let attached = admission.add_curve(&mut topology, &owner, procedural);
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
                let wire = TopologyReadWire::deserialize(deserializer)?;
                Topology::from_read_wire(wire, &mut |_, _, error| Err(error))
                    .map_err(serde::de::Error::custom)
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

            pub(crate) fn identities(&self) -> Vec<&str> {
                let mut ids = Vec::new();
                $(ids.extend(self.$field.iter().map(crate::schema::ArenaRecord::record_identity));)*
                ids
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

            /// Appends every arena of `other` onto the matching arena of this
            /// topology, each record as it is.
            pub fn append(&mut self, mut other: Self) {
                self.append_arenas(&mut other);
            }

            pub(crate) fn repro_select(&self, ids: &std::collections::BTreeSet<String>) -> Self {
                self.repro_select_arenas(ids)
            }

            /// Append every arena of `other` onto the matching arena of this
            /// topology, passing each entity through `rewrite`.
            ///
            /// One entity is handed to `rewrite` at a time, which bounds a
            /// rewriting caller's transient storage by the largest single
            /// entity rather than by the whole topology.
            #[doc(hidden)]
            pub fn extend_rewritten<R: EntityRewrite>(
                &mut self, mut other: Self, rewrite: &mut R,
            ) -> Result<(), ModelRewriteError<R::Error>> {
                self.extend_rewritten_arenas(&mut other, rewrite)
            }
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

/// Procedural construction identities mapped to their unique owning carrier.
pub struct ProceduralOwners<'a, Id> {
    owners: HashMap<&'a str, Option<&'a Id>, FastBuildHasher>,
}

impl<'a, Id> ProceduralOwners<'a, Id> {
    fn collect(carriers: impl Iterator<Item = (&'a str, &'a Id)>) -> Self {
        let mut owners = HashMap::default();
        extend_unique(&mut owners, carriers);
        Self { owners }
    }

    /// Returns the unique carrier that owns `construction`, absent when more
    /// than one carrier claims it.
    #[must_use]
    pub fn get(&self, construction: &str) -> Option<&'a Id> {
        self.owners.get(construction).copied().flatten()
    }
}

impl<'a> ProceduralOwners<'a, SurfaceId> {
    /// Returns the unique owning surface of every construction that
    /// `surfaces` names.
    #[must_use]
    pub fn of_surfaces(surfaces: &'a [Surface]) -> Self {
        Self::collect(surfaces.iter().filter_map(|surface| {
            let construction = surface.geometry.procedural_construction()?;
            Some((construction.as_str(), &surface.id))
        }))
    }
}

impl<'a> ProceduralOwners<'a, CurveId> {
    /// Returns the unique owning curve of every construction that `curves`
    /// names.
    #[must_use]
    pub fn of_curves(curves: &'a [Curve]) -> Self {
        Self::collect(curves.iter().filter_map(|curve| {
            let construction = curve.geometry.procedural_construction()?;
            Some((construction.as_str(), &curve.id))
        }))
    }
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

    /// Returns the unique surface that carries `construction`.
    #[must_use]
    pub fn procedural_surface_owner(
        &self,
        construction: &ProceduralSurfaceId,
    ) -> Option<&SurfaceId> {
        let mut owners = self
            .surfaces
            .iter()
            .filter(|surface| surface.geometry.procedural_construction() == Some(construction));
        let owner = &owners.next()?.id;
        owners.next().is_none().then_some(owner)
    }

    /// Returns the unique curve that carries `construction`.
    #[must_use]
    pub fn procedural_curve_owner(&self, construction: &ProceduralCurveId) -> Option<&CurveId> {
        let mut owners = self
            .curves
            .iter()
            .filter(|curve| curve.geometry.procedural_construction() == Some(construction));
        let owner = &owners.next()?.id;
        owners.next().is_none().then_some(owner)
    }

    /// Returns the unique owning surface of every procedural surface construction.
    ///
    /// Each lookup equals [`Model::procedural_surface_owner`].
    #[must_use]
    pub fn procedural_surface_owners(&self) -> ProceduralOwners<'_, SurfaceId> {
        ProceduralOwners::of_surfaces(&self.surfaces)
    }

    /// Returns the unique owning curve of every procedural curve construction.
    ///
    /// Each lookup equals [`Model::procedural_curve_owner`].
    #[must_use]
    pub fn procedural_curve_owners(&self) -> ProceduralOwners<'_, CurveId> {
        ProceduralOwners::of_curves(&self.curves)
    }

    /// Attach a procedural surface to its owning carrier.
    pub fn add_procedural_surface(
        &mut self,
        owner: &SurfaceId,
        procedural: ProceduralSurface,
    ) -> Result<(), ProceduralCarrierError> {
        let index = procedural::owner_slot(
            "surface",
            owner.as_str(),
            procedural.id.as_str(),
            self.procedural_surfaces
                .iter()
                .any(|existing| existing.id.as_str() == procedural.id.as_str()),
            || {
                let mut owner_index = None;
                for (index, carrier) in self.surfaces.iter().enumerate() {
                    let is_owner = carrier.id.as_str() == owner.as_str();
                    if owner_index.is_none() && is_owner {
                        owner_index = Some(index);
                    }
                    if !is_owner
                        && match carrier.geometry.procedural_construction() {
                            Some(construction) => construction.as_str() == procedural.id.as_str(),
                            None => false,
                        }
                    {
                        return Err(carrier.id.as_str());
                    }
                }
                Ok(owner_index)
            },
        )?;
        self.attach_procedural_surface(index, procedural)
    }

    fn attach_procedural_surface(
        &mut self,
        index: usize,
        procedural: ProceduralSurface,
    ) -> Result<(), ProceduralCarrierError> {
        self.surfaces[index].attach(&procedural)?;
        self.procedural_surfaces.push(procedural);
        Ok(())
    }

    /// Append a new surface with the construction that defines it. The model
    /// holds neither identity yet.
    pub fn add_constructed_surface(
        &mut self,
        mut surface: Surface,
        procedural: ProceduralSurface,
    ) -> Result<(), ProceduralCarrierError> {
        surface.attach(&procedural)?;
        self.surfaces.push(surface);
        self.procedural_surfaces.push(procedural);
        Ok(())
    }

    /// Attach a procedural curve to its owning carrier.
    pub fn add_procedural_curve(
        &mut self,
        owner: &CurveId,
        procedural: ProceduralCurve,
    ) -> Result<(), ProceduralCarrierError> {
        let index = procedural::owner_slot(
            "curve",
            owner.as_str(),
            procedural.id.as_str(),
            self.procedural_curves
                .iter()
                .any(|existing| existing.id.as_str() == procedural.id.as_str()),
            || {
                let mut owner_index = None;
                for (index, carrier) in self.curves.iter().enumerate() {
                    let is_owner = carrier.id.as_str() == owner.as_str();
                    if owner_index.is_none() && is_owner {
                        owner_index = Some(index);
                    }
                    if !is_owner
                        && match carrier.geometry.procedural_construction() {
                            Some(construction) => construction.as_str() == procedural.id.as_str(),
                            None => false,
                        }
                    {
                        return Err(carrier.id.as_str());
                    }
                }
                Ok(owner_index)
            },
        )?;
        self.attach_procedural_curve(index, procedural)
    }

    fn attach_procedural_curve(
        &mut self,
        index: usize,
        procedural: ProceduralCurve,
    ) -> Result<(), ProceduralCarrierError> {
        self.curves[index].attach(&procedural)?;
        self.procedural_curves.push(procedural);
        Ok(())
    }

    /// Append a new curve with the construction that defines it. The model
    /// holds neither identity yet.
    pub fn add_constructed_curve(
        &mut self,
        mut curve: Curve,
        procedural: ProceduralCurve,
    ) -> Result<(), ProceduralCarrierError> {
        curve.attach(&procedural)?;
        self.curves.push(curve);
        self.procedural_curves.push(procedural);
        Ok(())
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
}
