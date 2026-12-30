// SPDX-License-Identifier: Apache-2.0
//! Versioned document structure and canonical arena ordering.

use crate::arenas::home::{
    declare_home_arenas, declare_home_merge, declare_home_rewrite, declare_home_zero, sorted_rows,
    ArenaRepeatedScan,
};
use crate::arenas::{drop_repeated_copies, Arena, DifferingCopies, RepeatedId};
use crate::brep::Topology;
use crate::provenance::SourceMeta;
use crate::report::check::ValidationCoverage;
use crate::report::CensusKey;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::serde_erase::json;
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::hash::Hash;

#[cfg(test)]
use crate::brep::{CurveWire, SurfaceWire};
#[cfg(test)]
use crate::ids::{CurveId, SurfaceId};
#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(test)]
use serde::ser::{SerializeMap, SerializeSeq, SerializeStruct};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use cadmpeg_core::decode::{ArenaClass, ContentScope, DecodeContext, Omissions};
use cadmpeg_core::CodecError;

use crate::appearance::{Appearance, AppearanceBinding};
use crate::attributes::SourceAttribute;
use crate::design::state_chain::{ArenaChains, Cycles};
use crate::drawings::Drawing;
use crate::geometry::{pcurve::Pcurve, Curve, ProceduralCurve, ProceduralSurface, Surface};
use crate::native::unknown::NativeUnknownRecord;
use crate::native::Native;
use crate::products::{Occurrence, ProductDefinition};
use crate::subd::SubdSurface;
use crate::tessellation::Tessellation;
use crate::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use crate::units::{CanonicalUnitsWire, Tolerances};
use crate::up_axis::UpAxis;

#[doc(hidden)]
pub mod census;
#[doc(hidden)]
pub mod design_records;
mod design_references;
pub(crate) mod legacy;
#[doc(hidden)]
pub mod native_view;
mod occurrence_references;
pub(crate) mod one_zero;

struct UnknownProjection<T>(T);

impl<T: Borrow<NativeUnknownRecord>> Serialize for UnknownProjection<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.borrow().serialize(serializer)
    }
}

impl<T: crate::arena_records::RecordWeight> crate::arena_records::RecordWeight
    for UnknownProjection<T>
{
    const HEAVY: bool = T::HEAVY;

    fn weight(&self) -> usize {
        self.0.weight()
    }
}

/// Every neutral arena with its [`ArenaClass`] token (`model`, `design`, or
/// `process`) and its home token, the [`CadIr`] field that holds it
/// (`geometry`, `model`, `design`, or `process`).
///
/// Consumers that need the class match `$class:ident` after the type; every
/// other consumer goes through [`arena_registry!`] or
/// [`every_arena_registry!`], which drop the class token. A consumer reaches
/// an arena of a document as `ir.$home.$field`. The arenas of the `design`
/// and `process` homes follow every other, so the canonical index of every
/// other arena does not depend on them.
#[doc(hidden)]
#[macro_export]
macro_rules! classified_arena_registry {
    ($macro:ident) => {
        $crate::document::classified_arena_registry! { @entries [$macro] }
    };
    (@entries [$($target:tt)+] $($prefix:ident)?) => {
        $crate::brep::with_geometry_arenas! {
            [$($target)+] [$($prefix;)?]
            assets: $crate::assets::Asset, model, model, "Embedded and externally referenced document resources.", [];
            product_definitions: ProductDefinition, model, model, "Product definition arena.", [];
            occurrences: Occurrence, model, model, "Product occurrence arena.", [];
            drawings: Drawing, model, model, "Drawing set, sheet, template, view, group, and clip arena.", [];
            tessellations: Tessellation, model, model, "Tessellation arena.", [];
            appearances: Appearance, model, model, "Appearance arena.", [];
            appearance_bindings: AppearanceBinding, model, model, "Appearance binding arena.", [];
            attributes: SourceAttribute, model, model, "Attribute arena.", [];
            pmi: $crate::pmi::PmiAnnotation, model, model, "Product-manufacturing information arena.", [];
            presentation_layers: $crate::presentation::PresentationLayer, model, model, "Presentation layer arena.", [];
            physical_materials: $crate::physics::PhysicalMaterial, model, model, "Physical material arena.", [];
            mass_properties: $crate::physics::MassProperties, model, model, "Mass property arena.", [];
            rigid_bodies: $crate::physics::RigidBody, model, model, "Rigid body arena.", [];
            colliders: $crate::physics::Collider, model, model, "Collider arena.", [];
            articulations: $crate::physics::Articulation, model, model, "Articulation arena.", [];
            physics_scenes: $crate::physics::PhysicsScene, model, model, "Physics scene arena.", [];
            solver_settings: $crate::physics::solver::SolverSettings, model, model, "Solver settings arena.", [];
            declared_measures: $crate::declared_measures::DeclaredMeasure, model, model, "Declared measure arena.", [];
            point_clouds: $crate::point_cloud::PointCloud, model, model, "Point cloud arena.", [];
            saved_views: $crate::views::SavedView, model, model, "Saved view arena.", [];
            scopes: $crate::design::scope::DesignScope, design, design, "The design scopes, one per product definition that has a design.", [];
            containers: $crate::design::container::Container, design, design, "The ordered and unordered containers of the scopes' histories.", [];
            features: $crate::design::feature::Feature, design, design, "The features of the scopes' histories.", [];
            sketches: $crate::design::ops::sketch::Sketch, design, design, "The planar sketches.", [];
            sketch_entities: $crate::design::ops::sketch::SketchEntity<$crate::design::ops::sketch::Planar>, design, design, "The entities of the planar sketches.", [];
            sketch_constraints: $crate::design::ops::sketch::SketchConstraint<$crate::design::ops::sketch::Planar>, design, design, "The constraints of the planar sketches.", [];
            spatial_sketches: $crate::design::ops::sketch::SpatialSketch, design, design, "The spatial sketches.", [];
            spatial_sketch_entities: $crate::design::ops::sketch::SketchEntity<$crate::design::ops::sketch::Spatial>, design, design, "The entities of the spatial sketches.", [];
            spatial_sketch_constraints: $crate::design::ops::sketch::SketchConstraint<$crate::design::ops::sketch::Spatial>, design, design, "The constraints of the spatial sketches.", [];
            parameters: $crate::design::parameter::DesignParameter, design, design, "The design parameters.", [];
            spreadsheets: $crate::design::spreadsheet::Spreadsheet, design, design, "The sheets that own some of the design parameters.", [];
            sheet_metal_rules: $crate::design::ops::sheet_metal::SheetMetalRule, design, design, "The sheet-metal defaults that several features and bodies share.", [];
            programs: $crate::design::program::ParameterProgram, design, design, "The parameter programs.", [];
            configurations: $crate::design::configuration::DesignConfiguration, design, design, "The configurations of the scopes.", [];
            arrangements: $crate::design::configuration::Arrangement, design, design, "The arrangements of the scopes' occurrences.", [];
            publications: $crate::design::configuration::Publication, design, design, "The publications: named entry points into the scopes.", [];
            evaluations: $crate::design::evaluation::Evaluation, design, design, "The evaluations: the states of the scopes other than their current states, and aliases of current states.", [];
            welds: $crate::design::weld::Weld, design, design, "The welds of the scopes.", [];
            cable_routes: $crate::design::route::CableRoute, design, design, "The cable routes of the scopes.", [];
            motion_studies: $crate::design::motion::MotionStudy, design, design, "The motion studies of the scopes.", [];
            motion_traces: $crate::design::motion::MotionTrace, design, design, "The curves that points trace under a motion.", [];
            contact_sets: $crate::design::motion::ContactSet, design, design, "The contact sets of the scopes.", [];
            configuration_rules: $crate::design::configuration_rules::ConfigurationRules, design, design, "The conditional configuration rules, one list per scope that has rules.", [];
            setups: $crate::process::setup::Setup, process, process, "The setups: placements of workpieces on a machine.", [];
            operations: $crate::process::operation::Operation, process, process, "The operations and modifiers of the setups.", [];
            features: $crate::process::feature::MachiningFeature, process, process, "The machining features.", [];
            groups: $crate::process::groups::ProcessGroup, process, process, "The groups that operations share for values and geometry.", [];
            tools: $crate::process::tool::Tool, process, process, "The tools.", [];
            presets: $crate::process::tool::Preset, process, process, "The tool presets.", [];
            machines: $crate::process::tool::Machine, process, process, "The machines.", [];
            programs: $crate::process::setup::Program, process, process, "The NC programs.", [];
            parameters: $crate::process::groups::ProcessParameter, process, process, "The process parameters.", [];
            toolpaths: $crate::process::toolpath::Toolpath, process, process, "The toolpaths: the evaluations of the operations.", [];
            states: $crate::process::state::ProcessState, process, process, "The process states: stored workpiece geometry along the process.", [];
        }
    };
}
#[doc(hidden)]
pub use classified_arena_registry;

/// Every neutral arena of the `geometry` and `model` homes with its home
/// token, without its class token.
///
/// The records of the `design` and `process` homes have no identity rewrite,
/// so identity indexes, drafts, and validators read only these.
#[doc(hidden)]
#[macro_export]
macro_rules! arena_registry {
    ($macro:ident) => {
        $crate::document::classified_arena_registry! {
            @entries [$crate::document::strip_v11_homes] $macro
        }
    };
}
#[doc(hidden)]
pub use arena_registry;

/// Every neutral arena of every home with its home token, without its class
/// token.
#[doc(hidden)]
#[macro_export]
macro_rules! every_arena_registry {
    ($macro:ident) => {
        $crate::document::classified_arena_registry! {
            @entries [$crate::document::strip_arena_class] $macro
        }
    };
}
#[doc(hidden)]
pub use every_arena_registry;

#[doc(hidden)]
#[macro_export]
macro_rules! strip_arena_class {
    ($target:ident; $($field:ident: $ty:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        $target! { $($field: $ty, $home, $doc, [$($attribute),*] $(, [$($schema_attr),*])?;)* }
    };
}
#[doc(hidden)]
pub use strip_arena_class;

#[doc(hidden)]
#[macro_export]
macro_rules! strip_v11_homes {
    (@keep $target:ident [$($kept:tt)*]) => {
        $target! { $($kept)* }
    };
    (@keep $target:ident [$($kept:tt)*] $field:ident: $ty:ty, $class:ident, design, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        $crate::document::strip_v11_homes! { @keep $target [$($kept)*] $($rest)* }
    };
    (@keep $target:ident [$($kept:tt)*] $field:ident: $ty:ty, $class:ident, process, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        $crate::document::strip_v11_homes! { @keep $target [$($kept)*] $($rest)* }
    };
    (@keep $target:ident [$($kept:tt)*] $field:ident: $ty:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        $crate::document::strip_v11_homes! { @keep $target [$($kept)* $field: $ty, $home, $doc, [$($attribute),*] $(, [$($schema_attr),*])?;] $($rest)* }
    };
    ($target:ident; $($entries:tt)*) => {
        $crate::document::strip_v11_homes! { @keep $target [] $($entries)* }
    };
}
#[doc(hidden)]
pub use strip_v11_homes;

/// A registered arena's name: its JSON key, qualified by its home in the
/// `design` and `process` homes, where the key alone also names an arena of
/// another home.
#[doc(hidden)]
#[macro_export]
macro_rules! arena_label {
    ($field:ident, design) => {
        concat!("design.", stringify!($field))
    };
    ($field:ident, process) => {
        concat!("process.", stringify!($field))
    };
    ($field:ident, $home:ident) => {
        stringify!($field)
    };
}
#[doc(hidden)]
pub use arena_label;

/// A registered arena's [`ArenaName`].
macro_rules! arena_name {
    ($field:ident, $class:ident, $home:ident) => {
        $crate::document::ArenaName::registered(
            $crate::document::arena_label!($field, $home),
            stringify!($field),
            $crate::document::arena_class!($class),
            $crate::document::arena_home!($home),
        )
    };
}
pub(crate) use arena_name;

/// Maps a registry class token to its [`ArenaClass`]; any other token fails
/// to compile.
macro_rules! arena_class {
    (model) => {
        cadmpeg_core::decode::ArenaClass::Model
    };
    (design) => {
        cadmpeg_core::decode::ArenaClass::Design
    };
    (process) => {
        cadmpeg_core::decode::ArenaClass::Process
    };
}
pub(crate) use arena_class;

/// Maps a registry home token to its [`ArenaHome`]; any other token fails to
/// compile.
macro_rules! arena_home {
    (geometry) => {
        $crate::document::ArenaHome::Geometry
    };
    (model) => {
        $crate::document::ArenaHome::Model
    };
    (design) => {
        $crate::document::ArenaHome::Design
    };
    (process) => {
        $crate::document::ArenaHome::Process
    };
}
pub(crate) use arena_home;

/// The [`CadIr`] field that holds a neutral arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArenaHome {
    /// [`CadIr::geometry`], the current geometry.
    Geometry,
    /// [`CadIr::model`], the model-class records.
    Model,
    /// [`CadIr::design`].
    Design,
    /// [`CadIr::process`].
    Process,
}

impl ArenaHome {
    /// Every home, in wire order.
    pub const ALL: [Self; 4] = [Self::Geometry, Self::Model, Self::Design, Self::Process];

    /// The home whose JSON key is `key`.
    #[must_use]
    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|home| home.as_str() == key)
    }

    /// The document's JSON key for this home.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Geometry => "geometry",
            Self::Model => "model",
            Self::Design => "design",
            Self::Process => "process",
        }
    }
}

impl fmt::Display for ArenaHome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Splits the registry by home token and declares [`Model`] from the `model` arenas, [`Design`] from the
/// `design` arenas, and [`Process`] from the `process` arenas.
macro_rules! declare_homes {
    (@split [$($model:tt)*] [$($design:tt)*] [$($process:tt)*] $field:ident: $ty:ty, geometry, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        declare_homes! { @split [$($model)*] [$($design)*] [$($process)*] $($rest)* }
    };
    (@split [$($model:tt)*] [$($design:tt)*] [$($process:tt)*] $field:ident: $ty:ty, model, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        declare_homes! { @split [$($model)* $field: $ty, model, $doc, [$($attribute),*] $(, [$($schema_attr),*])?;] [$($design)*] [$($process)*] $($rest)* }
    };
    (@split [$($model:tt)*] [$($design:tt)*] [$($process:tt)*] $field:ident: $ty:ty, design, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        declare_homes! { @split [$($model)*] [$($design)* $field: $ty, design, $doc, [$($attribute),*] $(, [$($schema_attr),*])?;] [$($process)*] $($rest)* }
    };
    (@split [$($model:tt)*] [$($design:tt)*] [$($process:tt)*] $field:ident: $ty:ty, process, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?; $($rest:tt)*) => {
        declare_homes! { @split [$($model)*] [$($design)*] [$($process)* $field: $ty, process, $doc, [$($attribute),*] $(, [$($schema_attr),*])?;] $($rest)* }
    };
    (@split [$($model:tt)*] [$($design:tt)*] [$($process:tt)*]) => {
        impl_record_weights! {
            $($model)*
            $($design)*
            $($process)*
        }
        declare_model! { $($model)* }
        declare_model_wire! { $($model)* }
        declare_design! { $($design)* }
        declare_process! { $($process)* }
    };
    ($($entries:tt)*) => {
        declare_homes! { @split [] [] [] $($entries)* }
    };
}

fn state_delta_weight(delta: &crate::design::evaluation::StateDelta) -> usize {
    let counts = [
        delta.records.entity_count(),
        delta.removed.len(),
        delta.names.len(),
        delta.owners.len(),
        delta.members.len(),
        delta.instance_bodies.len(),
        delta.poses.len(),
    ];
    let mut total = 1usize;
    for n in counts {
        let Some(next) = total.checked_add(n) else {
            return crate::arena_records::INTRA_PARALLEL_WEIGHT;
        };
        total = next;
    }
    total
}

macro_rules! impl_record_weights {
    (@heavy $ty:ty) => {
        impl crate::arena_records::RecordWeight for $ty {
            const HEAVY: bool = true;

            fn weight(&self) -> usize {
                self.content
                    .as_ref()
                    .map_or(1, |c| state_delta_weight(&c.delta))
            }
        }
    };
    (@one evaluations, $ty:ty) => {
        impl_record_weights!(@heavy $ty);
    };
    (@one states, $ty:ty) => {
        impl_record_weights!(@heavy $ty);
    };
    (@one $other:ident, $ty:ty) => {
        impl crate::arena_records::RecordWeight for $ty {
            const HEAVY: bool = false;
        }
    };
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        $(impl_record_weights!(@one $field, $ty);)*
    };
}

macro_rules! declare_model {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        /// Product structure, presentation, physics, assets, drawings, and PMI, connected by typed IDs.
        #[derive(Debug, Clone, Default)]
        pub struct Model {
            $(
                #[doc = $doc]
                pub $field: Vec<$ty>,
            )*
        }

        /// Two models are equal when they hold the same records.
        impl PartialEq for Model {
            fn eq(&self, other: &Self) -> bool {
                true $(&& self.$field == other.$field)*
            }
        }

        declare_home_arenas!(Model, $($field: $ty;)*);
        declare_home_zero!(Model, {$($field,)*});
        declare_home_rewrite!(Model, $($field: $ty;)*);

        impl Model {
            declare_home_merge!("model");

            /// Snapshots the `Model` arenas a design projection can mutate.
            /// Bulk arenas such as tessellations, point clouds, and embedded
            /// assets are not cloned.
            pub(crate) fn snapshot_for_projection(&self) -> ProjectionModelSnapshot {
                ProjectionModelSnapshot {
                    product_definitions: self.product_definitions.clone(),
                    occurrences: self.occurrences.clone(),
                    appearance_bindings: self.appearance_bindings.clone(),
                    attributes: self.attributes.clone(),
                    pmi: self.pmi.clone(),
                }
            }

            /// Restores the mutable arenas captured by
            /// [`Self::snapshot_for_projection`].
            pub(crate) fn restore_projection(&mut self, snapshot: ProjectionModelSnapshot) {
                self.product_definitions = snapshot.product_definitions;
                self.occurrences = snapshot.occurrences;
                self.appearance_bindings = snapshot.appearance_bindings;
                self.attributes = snapshot.attributes;
                self.pmi = snapshot.pmi;
            }
        }
    };
}

/// Snapshot of the `Model` arenas a design projection can mutate.
pub(crate) struct ProjectionModelSnapshot {
    product_definitions: Vec<ProductDefinition>,
    occurrences: Vec<Occurrence>,
    appearance_bindings: Vec<AppearanceBinding>,
    attributes: Vec<SourceAttribute>,
    pmi: Vec<crate::pmi::PmiAnnotation>,
}

macro_rules! declare_design {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        /// The design class's arenas: scopes, containers, features, sketches,
        /// parameters, spreadsheets, programs, configurations, arrangements,
        /// publications, and evaluations, and the names of the current
        /// geometry.
        ///
        /// A scope shares the id of its product definition; the design arenas
        /// are a namespace of their own.
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[serde(deny_unknown_fields)]
        pub struct Design {
            $(
                #[doc = $doc]
                pub $field: Vec<$ty>,
            )*
            /// The names of the entities of the current geometry.
            pub names: crate::design::names::NameTable,
        }

        declare_home_arenas!(Design, $($field: $ty;)*);
        declare_home_zero!(Design, {$($field,)* names});

        /// Every design arena borrowed in canonical identity order.
        #[derive(Serialize)]
        pub(crate) struct SortedDesign<'a> {
            $(#[serde(serialize_with = "crate::arena_records::records")] $field: Vec<&'a $ty>,)*
            names: &'a crate::design::names::NameTable,
        }

        /// The JSON of a [`Design`] whose arenas are in canonical identity
        /// order.
        #[derive(Serialize)]
        #[serde(rename = "Design")]
        struct DesignWriteWire<'a> {
            $(#[serde(serialize_with = "crate::arena_records::records")] $field: &'a Vec<$ty>,)*
            names: &'a crate::design::names::NameTable,
        }

        impl Design {
            fn write_wire(&self) -> DesignWriteWire<'_> {
                DesignWriteWire {
                    $($field: &self.$field,)*
                    names: &self.names,
                }
            }
        }

        impl Design {
            pub(crate) const READ_FIELDS: &'static [&'static str] = &[$(stringify!($field),)* "names"];

            pub(crate) fn append(&mut self, mut other: Self) {
                self.append_arenas(&mut other);
                self.names.entries_mut().append(other.names.entries_mut());
            }

            #[doc(hidden)]
            pub fn is_empty(&self) -> bool {
                $(self.$field.is_empty() &&)* self.names.entries().is_empty()
            }

            pub(crate) fn sorted(&self) -> SortedDesign<'_> {
                SortedDesign {
                    $($field: sorted_rows(&self.$field, |value| value),)*
                    names: &self.names,
                }
            }

            pub(crate) fn repro_select(&self, ids: &std::collections::BTreeSet<String>) -> Self {
                let mut selected = self.repro_select_arenas(ids);
                selected.names = self
                    .names
                    .entries()
                    .iter()
                    .filter(|(entity, _)| ids.contains(entity.id()))
                    .map(|(entity, entry)| (entity.clone(), entry.clone()))
                    .collect::<BTreeMap<_, _>>()
                    .into();
                selected
            }
        }
    };
}

macro_rules! declare_process {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        /// The process class's arenas: setups, operations, machining
        /// features, groups, tools, presets, machines, programs, parameters,
        /// toolpaths, and process states.
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[serde(deny_unknown_fields)]
        pub struct Process {
            $(
                #[doc = $doc]
                pub $field: Vec<$ty>,
            )*
        }

        declare_home_arenas!(Process, $($field: $ty;)*);
        declare_home_zero!(Process, {$($field,)*});

        /// Every process arena borrowed in canonical identity order.
        #[derive(Serialize)]
        pub(crate) struct SortedProcess<'a> {
            $(#[serde(serialize_with = "crate::arena_records::records")] $field: Vec<&'a $ty>,)*
        }

        /// The JSON of a [`Process`] whose arenas are in canonical identity
        /// order.
        #[derive(Serialize)]
        #[serde(rename = "Process")]
        struct ProcessWriteWire<'a> {
            $(#[serde(serialize_with = "crate::arena_records::records")] $field: &'a Vec<$ty>,)*
        }

        impl Process {
            fn write_wire(&self) -> ProcessWriteWire<'_> {
                ProcessWriteWire {
                    $($field: &self.$field,)*
                }
            }
        }

        impl Process {
            pub(crate) const READ_FIELDS: &'static [&'static str] = &[$(stringify!($field)),*];

            pub(crate) fn append(&mut self, mut other: Self) {
                self.append_arenas(&mut other);
            }

            #[doc(hidden)]
            pub fn is_empty(&self) -> bool {
                $(self.$field.is_empty() &&)* true
            }

            pub(crate) fn sorted(&self) -> SortedProcess<'_> {
                SortedProcess {
                    $($field: sorted_rows(&self.$field, |value| value),)*
                }
            }

            pub(crate) fn repro_select(&self, ids: &std::collections::BTreeSet<String>) -> Self {
                self.repro_select_arenas(ids)
            }
        }
    };
}

/// Methods that walk every neutral arena of a document, in registry order.
macro_rules! declare_document_arenas {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        impl<'a> Arenas<'a> {
            pub fn identity_at(
                self,
                kind: crate::schema::EntityKind,
                index: usize,
            ) -> Option<&'a str> {
                $(if kind == <$ty as crate::schema::ArenaRecord>::KIND {
                    return self
                        .$home
                        .$field
                        .get(index)
                        .map(crate::schema::ArenaRecord::record_identity);
                })*
                None
            }

            pub(crate) fn entity_count(self) -> usize {
                self.geometry.entity_count()
                    + self.model.entity_count()
                    + self.design.entity_count()
                    + self.process.entity_count()
            }
        }

        impl CadIr {
            pub(crate) fn record_text(&self, home: &str, field: &str, id: &str) -> Option<String> {
                use crate::schema::ArenaRecord;
                $(if home == stringify!($home) && field == stringify!($field) {
                    let copies: Vec<&$ty> = self.$home.$field
                        .iter()
                        .filter(|entity| entity.record_identity() == id)
                        .collect();
                    return (!copies.is_empty()).then(|| crate::arenas::record_text(&copies));
                })*
                None
            }

            pub(crate) fn remove_records(&mut self, home: &str, field: &str, id: &str) -> usize {
                use crate::schema::ArenaRecord;
                $(if home == stringify!($home) && field == stringify!($field) {
                    let before = self.$home.$field.len();
                    self.$home.$field.retain(|entity| entity.record_identity() != id);
                    return before - self.$home.$field.len();
                })*
                0
            }

            pub(crate) fn copies_of(&self, id: &str) -> usize {
                let mut copies = 0;
                $({
                    let arena = crate::arenas::Arena::Home {
                        home: stringify!($home),
                        field: stringify!($field),
                    };
                    if arena.identifies() {
                        copies += crate::arenas::records(&self.$home.$field, id).len();
                    }
                })*
                for records in self
                    .native
                    .0
                    .values()
                    .flat_map(|namespace| namespace.arenas().values())
                {
                    let start = records.partition_point(|record| record.id() < id);
                    copies += records[start..]
                        .iter()
                        .take_while(|record| record.id() == id)
                        .count();
                }
                copies
            }

            pub(crate) fn remove_ids(
                &mut self,
                arena: &crate::arenas::Arena,
                ids: &std::collections::BTreeSet<String>,
            ) -> std::collections::BTreeMap<String, usize> {
                use crate::schema::ArenaRecord;
                let mut removed = std::collections::BTreeMap::new();
                let crate::arenas::Arena::Home { home, field } = arena else {
                    return self.native.remove_ids(arena, ids);
                };
                $(if *home == stringify!($home) && *field == stringify!($field) {
                    self.$home.$field.retain(|entity| {
                        let id = entity.record_identity();
                        if ids.contains(id) {
                            *removed.entry(id.to_owned()).or_insert(0) += 1;
                            false
                        } else {
                            true
                        }
                    });
                })*
                removed
            }

            pub(crate) fn rewrite_records(
                &mut self,
                arena: &crate::arenas::Arena,
                id: &str,
                rewrite: &mut dyn FnMut(&mut serde_json::Value) -> bool,
            ) -> bool {
                let crate::arenas::Arena::Home { home, field } = arena else {
                    return false;
                };
                $(if *home == stringify!($home) && *field == stringify!($field) {
                    let records = crate::arenas::records_mut(&mut self.$home.$field, id);
                    let mut rewritten: Vec<$ty> = Vec::with_capacity(records.len());
                    for entity in records.iter() {
                        let Ok(mut value) = crate::hash::finite_json::to_json_value(entity) else {
                            return false;
                        };
                        if !rewrite(&mut value) {
                            return false;
                        }
                        let Ok(entity) = cadmpeg_core::serde_erase::from_json_value(&value) else {
                            return false;
                        };
                        rewritten.push(entity);
                    }
                    for (record, entity) in records.iter_mut().zip(rewritten) {
                        *record = entity;
                    }
                    return true;
                })*
                false
            }
        }
    };
}

macro_rules! assert_entity_schemas {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        const _: fn() = || {
            fn assert_schema<T: crate::schema::EntitySchema>() {}
            $(assert_schema::<$ty>();)*
        };
    };
}

macro_rules! assert_arena_records {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        const _: fn() = || {
            fn assert_record<T: crate::schema::ArenaRecord>() {}
            $(assert_record::<$ty>();)*
        };
    };
}

macro_rules! declare_arena_name {
    ($($field:ident: $ty:ty, $class:ident, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        /// Name of a registered neutral arena.
        ///
        /// Values use the `arena_registry!` field names so a new arena is
        /// counted and diffed under its declared wire key. An arena of the
        /// `design` home is named `design.<key>`, since its key alone also
        /// names an arena of the `model` home.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct ArenaName {
            name: &'static str,
            key: &'static str,
            class: ArenaClass,
            home: ArenaHome,
        }

        impl ArenaName {
            /// Every registered arena, in registry order.
            pub const ALL: &'static [Self] = &[$(arena_name!($field, $class, $home)),*];

            pub(crate) const fn registered(name: &'static str, key: &'static str, class: ArenaClass, home: ArenaHome) -> Self {
                Self { name, key, class, home }
            }

            /// The arena's name: its JSON key, qualified by its home in the
            /// `design` home.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                self.name
            }

            /// The arena's JSON object key inside its home.
            #[must_use]
            pub const fn key(self) -> &'static str {
                self.key
            }

            /// The class of the records this arena holds.
            #[must_use]
            pub const fn class(self) -> ArenaClass {
                self.class
            }

            /// The document field that holds this arena.
            #[must_use]
            pub const fn home(self) -> ArenaHome {
                self.home
            }

            /// Parse an arena name.
            #[must_use]
            pub fn parse(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|arena| arena.as_str() == name)
            }
        }

        impl ArenaName {
            /// The kind of the records in the arena `field` of the home `home`.
            #[must_use]
            pub fn record_kind(home: &str, field: &str) -> Option<crate::schema::EntityKind> {
                $(if home == stringify!($home) && field == stringify!($field) {
                    return Some(<$ty as crate::schema::ArenaRecord>::KIND);
                })*
                None
            }
        }

        impl<'a> Arenas<'a> {
            pub(crate) fn seeds_of(self, class: ArenaClass) -> Vec<crate::arenas::Seed> {
                let mut seeds = Vec::new();
                $(if arena_class!($class) == class {
                    seeds.extend(self.$home.$field.iter().map(|record| crate::arenas::Seed {
                        arena: crate::arenas::Arena::Home { home: stringify!($home), field: stringify!($field) },
                        id: crate::schema::ArenaRecord::record_identity(record).to_owned(),
                    }));
                })*
                seeds
            }

            pub(crate) fn record_ids(self) -> BTreeMap<ArenaName, (crate::schema::EntityKind, std::collections::BTreeSet<&'a str>)> {
                let mut ids = BTreeMap::new();
                $(ids.insert(
                    arena_name!($field, $class, $home),
                    (
                        <$ty as crate::schema::ArenaRecord>::KIND,
                        self.$home.$field.iter().map(crate::schema::ArenaRecord::record_identity).collect(),
                    ),
                );)*
                ids
            }

            pub(crate) fn unwritable(self) -> Vec<(crate::arenas::Seed, crate::hash::finite_json::CanonicalJsonError)> {
                let mut unwritable = Vec::new();
                $(for record in &self.$home.$field {
                    if let Some(refusal) = crate::hash::canonical_refusal(record) {
                        unwritable.push((
                            crate::arenas::Seed {
                                arena: crate::arenas::Arena::Home { home: stringify!($home), field: stringify!($field) },
                                id: crate::schema::ArenaRecord::record_identity(record).to_owned(),
                            },
                            refusal,
                        ));
                    }
                })*
                unwritable
            }

            pub(crate) fn populated_arena(self, class: ArenaClass) -> Option<ArenaName> {
                $(if arena_class!($class) == class && !self.$home.$field.is_empty() {
                    return Some(arena_name!($field, $class, $home));
                })*
                None
            }

            pub(crate) fn populated_arenas(self, class: ArenaClass) -> Vec<ArenaName> {
                let mut arenas = Vec::new();
                $(if arena_class!($class) == class && !self.$home.$field.is_empty() {
                    arenas.push(arena_name!($field, $class, $home));
                })*
                arenas
            }

            pub(crate) fn identities_of(self, class: ArenaClass) -> std::collections::HashSet<&'a str> {
                let mut ids = std::collections::HashSet::new();
                $(if arena_class!($class) == class
                    && <$ty as crate::schema::ArenaRecord>::KIND != crate::schema::EntityKind::DesignScope
                {
                    ids.extend(self.$home.$field.iter().map(crate::schema::ArenaRecord::record_identity));
                })*
                ids
            }

            pub(crate) fn naming(
                self,
                scope: ContentScope,
                targets: &std::collections::HashSet<&str>,
            ) -> std::collections::BTreeSet<ArenaName> {
                let mut arenas = std::collections::BTreeSet::new();
                $(if scope.holds(arena_class!($class)) {
                    let arena = crate::arenas::Arena::Home { home: stringify!($home), field: stringify!($field) };
                    if self.$home.$field.iter().any(|record| {
                        crate::arenas::Holder::of(
                            &arena,
                            crate::schema::ArenaRecord::record_identity(record),
                            record,
                            |text| targets.get(text).copied(),
                        )
                        .is_some()
                    }) {
                        arenas.insert(arena_name!($field, $class, $home));
                    }
                })*
                arenas
            }

        }

        impl fmt::Display for ArenaName {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl AsRef<str> for ArenaName {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
    };
}

/// The IR schema version this build produces and accepts.
pub const IR_VERSION: &str = "11";

/// The current IR wire version. Every value writes [`IR_VERSION`].
/// Deserialization refuses any other version.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IrVersion;

macro_rules! count_arenas {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        [$(stringify!($field)),*].len()
    };
}

#[doc(hidden)]
pub const MODEL_ARENA_COUNT: usize = arena_registry!(count_arenas);

#[doc(hidden)]
pub fn arena_lengths(ir: &CadIr) -> [usize; MODEL_ARENA_COUNT] {
    macro_rules! lengths {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {[$(ir.$home.$field.len()),*]};
    }
    arena_registry!(lengths)
}

#[doc(hidden)]
pub fn truncate_arenas(ir: &mut CadIr, lengths: &[usize; MODEL_ARENA_COUNT]) {
    let mut lengths = lengths.iter().copied();
    macro_rules! truncate {
        ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {{
            $(
                if let Some(length) = lengths.next() {
                    ir.$home.$field.truncate(length);
                }
            )*
        }};
    }
    arena_registry!(truncate);
}

arena_registry!(assert_entity_schemas);
every_arena_registry!(assert_arena_records);
every_arena_registry!(declare_document_arenas);
classified_arena_registry!(declare_arena_name);

/// Declares the CADIR wire form of [`Model`] from the arenas the wire carries:
/// its serializer, its reader, its schema, and its digest view.
macro_rules! declare_model_wire {
    ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
        #[cfg(feature = "schema")]
        impl JsonSchema for Model {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                "Model".into()
            }

            fn schema_id() -> std::borrow::Cow<'static, str> {
                concat!(module_path!(), "::Model").into()
            }

            fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
                let mut schema = ModelReadWire::json_schema(generator);
                schema.ensure_object().remove("additionalProperties");
                schema.ensure_object().insert(
                    "description".into(),
                    "Product structure, presentation, physics, assets, drawings, and PMI, connected by typed IDs.".into(),
                );
                schema
            }
        }

        #[derive(Serialize)]
        struct ModelWriteWire<'a> {
            $(
                $(#[$attribute])*
                #[serde(serialize_with = "crate::arena_records::records")]
                $field: &'a Vec<$ty>,
            )*
        }

        #[derive(Deserialize)]
        #[cfg_attr(feature = "schema", derive(JsonSchema))]
        #[cfg_attr(feature = "schema", schemars(rename = "Model"))]
        #[serde(deny_unknown_fields)]
        struct ModelReadWire {
            $(
                $(#[$attribute])*
                $($(#[$schema_attr])*)?
                #[doc = $doc]
                $field: Vec<$ty>,
            )*
        }

        impl ModelReadWire {
            fn into_model(self) -> Model {
                Model {
                    $($field: self.$field,)*
                }
            }
        }

        impl Model {
            fn deserialize_direct<'de, D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let wire = ModelReadWire::deserialize(deserializer)?;
                Ok(wire.into_model())
            }

            fn serialize_direct<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                if !self.is_finalized() {
                    return self.sorted().serialize(serializer);
                }
                ModelWriteWire {
                    $($field: &self.$field,)*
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

        impl Serialize for Model {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                cadmpeg_core::serde_erase::serialize_with(serializer, |adapter| {
                    self.serialize_erased(adapter)
                })
            }
        }

        impl<'de> Deserialize<'de> for Model {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let wire = ModelReadWire::deserialize(deserializer)?;
                Ok(wire.into_model())
            }
        }

        impl Model {
            pub(crate) const READ_FIELDS: &'static [&'static str] = &[$(stringify!($field)),*];
        }

        /// Every model arena the wire carries, borrowed in canonical identity
        /// order.
        #[derive(Serialize)]
        pub(crate) struct SortedModel<'a> {
            $($(#[$attribute])* #[serde(serialize_with = "crate::arena_records::records")] $field: Vec<&'a $ty>,)*
        }

        impl Model {
            pub(crate) fn sorted(&self) -> SortedModel<'_> {
                SortedModel { $($field: sorted_rows(&self.$field, |value| value),)* }
            }
        }
    };
}

every_arena_registry!(declare_homes);

#[cfg(test)]
pub(crate) struct GeometrySnapshot<'a> {
    geometry: &'a Topology,
    tessellations: &'a [Tessellation],
    kind: &'a str,
    curves: ProceduralCurveRows<'a>,
    surfaces: ProceduralSurfaceRows<'a>,
}

#[cfg(test)]
struct SurfaceRows<'a>(&'a [Surface]);

#[cfg(test)]
impl Serialize for SurfaceRows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for surface in self.0 {
            sequence.serialize_element(&SurfaceWire(surface))?;
        }
        sequence.end()
    }
}

#[cfg(test)]
struct CurveRows<'a>(&'a [Curve]);

#[cfg(test)]
impl Serialize for CurveRows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for curve in self.0 {
            sequence.serialize_element(&CurveWire(curve))?;
        }
        sequence.end()
    }
}

#[cfg(test)]
struct ProceduralSurfaceRows<'a>(Vec<(Option<&'a SurfaceId>, &'a ProceduralSurface)>);

#[cfg(test)]
impl Serialize for ProceduralSurfaceRows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Row<'a> {
            owner: &'a SurfaceId,
            procedural: &'a ProceduralSurface,
        }
        impl Serialize for Row<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut state = serializer.serialize_struct("ProceduralSurfaceRow", 4)?;
                state.serialize_field("id", &self.procedural.id)?;
                state.serialize_field("surface", self.owner)?;
                state.serialize_field("definition", self.procedural.definition())?;
                if let Some(bounds) = self.procedural.record_bounds() {
                    state.serialize_field("record_bounds", &bounds)?;
                }
                state.end()
            }
        }
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for &(owner, procedural) in &self.0 {
            let owner = owner.ok_or_else(|| {
                serde::ser::Error::custom(format_args!(
                    "procedural surface {} has no unique owning surface",
                    procedural.id
                ))
            })?;
            sequence.serialize_element(&Row { owner, procedural })?;
        }
        sequence.end()
    }
}

#[cfg(test)]
struct ProceduralCurveRows<'a>(Vec<(Option<&'a CurveId>, &'a ProceduralCurve)>);

#[cfg(test)]
impl Serialize for ProceduralCurveRows<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Row<'a> {
            owner: &'a CurveId,
            procedural: &'a ProceduralCurve,
        }
        impl Serialize for Row<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut state = serializer.serialize_struct("ProceduralCurveRow", 3)?;
                state.serialize_field("id", &self.procedural.id)?;
                state.serialize_field("curve", self.owner)?;
                state.serialize_field("definition", self.procedural.definition())?;
                state.end()
            }
        }
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for &(owner, procedural) in &self.0 {
            let owner = owner.ok_or_else(|| {
                serde::ser::Error::custom(format_args!(
                    "procedural curve {} has no unique owning curve",
                    procedural.id
                ))
            })?;
            sequence.serialize_element(&Row { owner, procedural })?;
        }
        sequence.end()
    }
}

#[cfg(test)]
impl Serialize for GeometrySnapshot<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let geometry = self.geometry;
        let mut map = serializer.serialize_map(Some(16))?;
        map.serialize_entry("bodies", &geometry.bodies)?;
        map.serialize_entry("coedges", &geometry.coedges)?;
        map.serialize_entry("curves", &CurveRows(&geometry.curves))?;
        map.serialize_entry("edges", &geometry.edges)?;
        map.serialize_entry("faces", &geometry.faces)?;
        map.serialize_entry("kind", self.kind)?;
        map.serialize_entry("loops", &geometry.loops)?;
        map.serialize_entry("pcurves", &geometry.pcurves)?;
        map.serialize_entry("points", &geometry.points)?;
        map.serialize_entry("procedural_curves", &self.curves)?;
        map.serialize_entry("procedural_surfaces", &self.surfaces)?;
        map.serialize_entry("regions", &geometry.regions)?;
        map.serialize_entry("shells", &geometry.shells)?;
        map.serialize_entry("surfaces", &SurfaceRows(&geometry.surfaces))?;
        map.serialize_entry("tessellations", self.tessellations)?;
        map.serialize_entry("vertices", &geometry.vertices)?;
        map.end()
    }
}

macro_rules! stored_iter {
    ($ir:expr, $iter:ident, $as:ident $(, $m:ident)?) => {{
        let evaluations = $ir.design.evaluations.$iter().filter_map(|evaluation| {
            let id = evaluation.id.as_str();
            let content = evaluation.content.$as()?;
            Some(("evaluations", id, &$($m)? content.delta))
        });
        let states = $ir.process.states.$iter().filter_map(|state| {
            let id = state.id.as_str();
            let content = state.content.$as()?;
            Some(("states", id, &$($m)? content.delta))
        });
        evaluations.chain(states)
    }};
}

pub(crate) fn stored_deltas(
    ir: &CadIr,
) -> impl Iterator<Item = (&'static str, &str, &crate::design::evaluation::StateDelta)> {
    stored_iter!(ir, iter, as_ref)
}

pub(crate) fn stored_deltas_mut(
    ir: &mut CadIr,
) -> impl Iterator<
    Item = (
        &'static str,
        &str,
        &mut crate::design::evaluation::StateDelta,
    ),
> {
    stored_iter!(ir, iter_mut, as_mut, mut)
}

impl Topology {
    #[must_use]
    #[cfg(test)]
    pub(crate) fn geometry_snapshot<'a>(
        &'a self,
        model: &'a Model,
        kind: &'a str,
    ) -> GeometrySnapshot<'a> {
        let curves = if self.procedural_curves.is_empty() {
            Vec::new()
        } else {
            let owners = self.procedural_curve_owners();
            self.procedural_curves
                .iter()
                .map(|procedural| (owners.get(procedural.id.as_str()), procedural))
                .collect()
        };
        let surfaces = if self.procedural_surfaces.is_empty() {
            Vec::new()
        } else {
            let owners = self.procedural_surface_owners();
            self.procedural_surfaces
                .iter()
                .map(|procedural| (owners.get(procedural.id.as_str()), procedural))
                .collect()
        };
        GeometrySnapshot {
            geometry: self,
            tessellations: &model.tessellations,
            kind,
            curves: ProceduralCurveRows(curves),
            surfaces: ProceduralSurfaceRows(surfaces),
        }
    }
}

impl CensusKey {
    /// Key for a registered arena.
    #[must_use]
    pub const fn arena(name: ArenaName) -> Self {
        Self::named(name.as_str())
    }
}

impl From<ArenaName> for CensusKey {
    fn from(name: ArenaName) -> Self {
        Self::arena(name)
    }
}

pub(crate) fn check_ir_version<E: serde::de::Error>(
    version: Option<&serde_json::Value>,
) -> Result<(), E> {
    if version.and_then(serde_json::Value::as_str) != Some(IR_VERSION) {
        return Err(E::custom(legacy::unsupported_version(version)));
    }
    Ok(())
}

impl Serialize for IrVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(IR_VERSION)
    }
}

impl<'de> Deserialize<'de> for IrVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let version = serde_json::Value::deserialize(deserializer)?;
        check_ir_version(Some(&version))?;
        Ok(Self)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for IrVersion {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "IrVersion".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        ir_version_schema(generator)
    }
}

#[cfg(feature = "schema")]
fn ir_version_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "description": "The current IR wire version.",
        "type": "string",
        "const": IR_VERSION
    })
}

#[derive(Debug, Clone, Copy)]
#[doc(hidden)]
pub struct Arenas<'a> {
    pub geometry: &'a Topology,
    pub model: &'a Model,
    pub design: &'a Design,
    pub process: &'a Process,
}

/// A versioned CAD document.
///
/// Construct with [`CadIr::empty`], populate the arenas, then call
/// [`CadIr::finalize`] and `validate_neutral`. Validation produces a
/// [`crate::report::check::ValidationReport`] separate from the document.
///
/// `geometry` holds the current geometry and `model` the rest of the
/// format-neutral graph. `native` retains typed format-specific product data
/// without changing that graph's semantics. Entity IDs are unique within each
/// resolved state and among records outside topology. `ir_version` is a
/// serialized constant checked by the read adapter. Validation reports records
/// in classes excluded by [`scope`](Self::scope), and the CADIR writer refuses them.
#[derive(Debug, Clone, PartialEq)]
pub struct CadIr {
    /// Closed fragment of a larger document.
    pub fragment: bool,
    pub(crate) scope: ContentScope,
    pub(crate) omitted: Omissions,
    /// Source-container metadata.
    pub source: Option<SourceMeta>,
    /// Document-wide tolerances.
    pub tolerances: Tolerances,
    /// The axis that points up in the source document, when the source states one.
    pub up_axis: Option<UpAxis>,
    /// The current geometry.
    pub geometry: Topology,
    /// Product structure, presentation, physics, assets, drawings, and PMI.
    pub model: Model,
    /// The design layer.
    pub design: Design,
    /// The manufacturing process.
    pub process: Process,
    /// Per-format native namespaces, each an arena map.
    pub native: Native,
}

impl crate::one_zero::OneZero for CadIr {
    fn one_zero(&mut self) {
        let Self {
            fragment: _,
            scope: _,
            omitted: _,
            source: _,
            tolerances,
            up_axis: _,
            geometry,
            model,
            design,
            process,
            native: _,
        } = self;
        crate::one_zero::OneZero::one_zero(tolerances);
        crate::one_zero::OneZero::one_zero(geometry);
        crate::one_zero::OneZero::one_zero(model);
        crate::one_zero::OneZero::one_zero(design);
        crate::one_zero::OneZero::one_zero(process);
    }
}

/// A breach of the scope rules of §2.1, the detail of a part 10 finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeViolation {
    /// The scope holds `held` and excludes `required`, which `held`
    /// requires.
    Unmet {
        /// The held class.
        held: ArenaClass,
        /// The class it requires.
        required: ArenaClass,
    },
    /// `arena` holds a record and the scope excludes its class.
    Populated {
        /// The arena.
        arena: ArenaName,
    },
    /// The scope excludes `class`, and `arena`, an arena of another class,
    /// holds a record that references it.
    Referenced {
        /// The excluded class.
        class: ArenaClass,
        /// The arena that holds the reference.
        arena: ArenaName,
    },
}

impl fmt::Display for ScopeViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unmet { held, required } => write!(
                f,
                "the document's scope holds {held} but excludes {required}, which {held} requires"
            ),
            Self::Populated { arena } => write!(
                f,
                "the document's scope excludes {} but {} arena `{arena}` holds records",
                arena.class(),
                arena.class()
            ),
            Self::Referenced { class, arena } => write!(
                f,
                "the document's scope excludes {class} but {} arena `{arena}` holds a reference into it",
                arena.class()
            ),
        }
    }
}

/// A CAD document in the neutral intermediate representation.
#[derive(Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
struct CadIrWriteWire<'a> {
    /// The IR wire version of the document.
    ir_version: IrVersion,
    /// Whether the document is a closed fragment of a larger document.
    fragment: bool,
    /// The classes the document holds.
    scope: ContentScope,
    /// The products the decode skipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    omitted: Option<&'a Omissions>,
    /// Source-container metadata.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a SourceMeta>,
    /// The units of every quantity in the document.
    units: CanonicalUnitsWire,
    /// Document-wide tolerances.
    tolerances: &'a Tolerances,
    /// The axis that points up in the source document, when the source states one.
    #[serde(skip_serializing_if = "Option::is_none")]
    up_axis: Option<UpAxis>,
    /// The current geometry.
    #[serde(serialize_with = "Topology::serialize_direct")]
    geometry: &'a Topology,
    /// Product structure, presentation, physics, assets, drawings, and PMI.
    #[serde(serialize_with = "Model::serialize_direct")]
    model: &'a Model,
    /// The design layer.
    #[cfg_attr(feature = "schema", schemars(with = "Design"))]
    design: DesignWrite<'a>,
    /// The manufacturing process.
    #[cfg_attr(feature = "schema", schemars(with = "Process"))]
    process: ProcessWrite<'a>,
    /// Per-format native namespaces, each an arena map.
    #[cfg_attr(feature = "schema", schemars(with = "Native"))]
    native: NativeWrite<'a>,
}

enum DesignWrite<'a> {
    Direct(&'a Design),
    Sorted(Box<SortedDesign<'a>>),
}

impl Serialize for DesignWrite<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Direct(design) => design.write_wire().serialize(serializer),
            Self::Sorted(design) => design.serialize(serializer),
        }
    }
}

enum ProcessWrite<'a> {
    Direct(&'a Process),
    Sorted(Box<SortedProcess<'a>>),
}

impl Serialize for ProcessWrite<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Direct(process) => process.write_wire().serialize(serializer),
            Self::Sorted(process) => process.serialize(serializer),
        }
    }
}

#[derive(Clone, Copy)]
enum NativeText<'a, 'input> {
    Records,
    Stored(crate::hash::finite_json::admission::CanonicalAdmission<'a, 'input>),
}

enum NativeWrite<'a> {
    Records(&'a Native),
    SortedRecords(crate::native::SortedNative<'a>),
    Pretty(crate::native::pretty::PrettyNative<'a, 'a>),
}

impl Serialize for NativeWrite<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Records(native) => native.serialize(serializer),
            Self::SortedRecords(native) => native.serialize(serializer),
            Self::Pretty(native) => native.serialize(serializer),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CadIrReadWire {
    #[serde(
        default,
        rename = "ir_version",
        deserialize_with = "deserialize_ir_version"
    )]
    ir_version: Option<serde_json::Value>,
    fragment: bool,
    scope: ContentScope,
    #[serde(default)]
    omitted: Omissions,
    #[serde(default, deserialize_with = "deserialize_source")]
    source: Option<SourceMeta>,
    #[serde(rename = "units")]
    _units: CanonicalUnitsWire,
    tolerances: Tolerances,
    #[serde(default, deserialize_with = "deserialize_up_axis")]
    up_axis: Option<UpAxis>,
    #[serde(deserialize_with = "Topology::deserialize_direct")]
    geometry: Topology,
    #[serde(deserialize_with = "Model::deserialize_direct")]
    model: Model,
    design: Design,
    process: Process,
    native: Native,
}

impl CadIr {
    /// Visits every typed identity reference in `geometry` and `model` without
    /// serializing to JSON.
    #[doc(hidden)]
    pub fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        use crate::schema::rewrite::typed::RewriteIdentities;
        macro_rules! visit_arenas {
            ($($field:ident: $ty:ty, $home:ident, $doc:literal, [$($attribute:meta),*] $(, [$($schema_attr:meta),*])?;)*) => {
                $(self.$home.$field.visit_identity_references(ctx, visitor)?;)*
            };
        }
        arena_registry!(visit_arenas);
        Ok(())
    }

    pub(crate) fn serialize_erased(
        &self,
        serializer: cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError> {
        self.serialize_wire(serializer, NativeText::Records)
    }

    pub(crate) fn serialize_pretty_erased(
        &self,
        serializer: cadmpeg_core::serde_erase::SerAdapter<'_>,
        admission: crate::hash::finite_json::admission::CanonicalAdmission<'_, '_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError> {
        self.serialize_wire(serializer, NativeText::Stored(admission))
    }

    fn serialize_wire(
        &self,
        serializer: cadmpeg_core::serde_erase::SerAdapter<'_>,
        native: NativeText<'_, '_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError> {
        CadIrWriteWire {
            ir_version: IrVersion,
            fragment: self.fragment,
            scope: self.scope,
            omitted: (!self.omitted.is_empty()).then_some(&self.omitted),
            source: self.source.as_ref(),
            units: CanonicalUnitsWire::default(),
            tolerances: &self.tolerances,
            up_axis: self.up_axis,
            geometry: &self.geometry,
            model: &self.model,
            design: if self.design.is_finalized() {
                DesignWrite::Direct(&self.design)
            } else {
                DesignWrite::Sorted(Box::new(self.design.sorted()))
            },
            process: if self.process.is_finalized() {
                ProcessWrite::Direct(&self.process)
            } else {
                ProcessWrite::Sorted(Box::new(self.process.sorted()))
            },
            native: match native {
                NativeText::Records if self.native.is_finalized() => {
                    NativeWrite::Records(&self.native)
                }
                NativeText::Records => NativeWrite::SortedRecords(self.native.sorted()),
                NativeText::Stored(admission) => {
                    NativeWrite::Pretty(crate::native::pretty::PrettyNative {
                        ctx: admission.context().map(|(ctx, _)| ctx),
                        native: &self.native,
                    })
                }
            },
        }
        .serialize(serializer)
    }
}

impl Serialize for CadIr {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        cadmpeg_core::serde_erase::serialize_with(serializer, |adapter| {
            self.serialize_erased(adapter)
        })
    }
}

impl<'de> Deserialize<'de> for CadIr {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = CadIrReadWire::deserialize(deserializer)?;
        check_ir_version(wire.ir_version.as_ref())?;
        wire.check_arena_order().map_err(serde::de::Error::custom)?;
        wire.admit()
    }
}

impl CadIr {
    /// Parses a document that another document was projected into: each
    /// arena keeps the order and the repeated ids the projection states, so
    /// a reproduction of an arena-order finding still reproduces it.
    ///
    /// # Errors
    ///
    /// Where `value` is not a document of this IR version.
    #[doc(hidden)]
    pub fn from_projection(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let wire: CadIrReadWire = json::from_value(value)?;
        check_ir_version(wire.ir_version.as_ref())?;
        wire.admit()
    }
}

impl CadIrReadWire {
    fn admit<E: serde::de::Error>(self) -> Result<CadIr, E> {
        self.admit_state_chains().map_err(E::custom)?;
        Ok(self.into())
    }

    fn check_arena_order(&self) -> Result<(), String> {
        let unordered = [
            (
                "geometry",
                self.geometry.unordered_arena().map(str::to_owned),
            ),
            ("model", self.model.unordered_arena().map(str::to_owned)),
            ("design", self.design.unordered_arena().map(str::to_owned)),
            ("process", self.process.unordered_arena().map(str::to_owned)),
            ("native", self.native.unordered_arena()),
        ];
        match unordered
            .into_iter()
            .find_map(|(home, arena)| Some((home, arena?)))
        {
            Some((home, arena)) => Err(format!(
                "`{home}.{arena}` states its records out of id order or states an id twice"
            )),
            None => Ok(()),
        }
    }

    fn admit_state_chains(&self) -> Result<(), String> {
        admit_state_chains(&self.design, &self.process, Cycles::Refuse)
    }
}

pub(crate) fn check_state_chain_limit(
    ir: &CadIr,
    limits: &cadmpeg_core::decode::ResourceLimits,
) -> Result<(), cadmpeg_core::CodecError> {
    let (result, refusal) = crate::design::read::with_limits(limits, || {
        admit_state_chains(&ir.design, &ir.process, Cycles::End)
    });
    if let Some(limit) = refusal {
        return Err(cadmpeg_core::CodecError::ResourceLimit(limit));
    }
    result.map_err(cadmpeg_core::CodecError::malformed)
}

pub(crate) fn admit_state_chains(
    design: &Design,
    process: &Process,
    cycles: Cycles,
) -> Result<(), String> {
    let evaluations = ArenaChains::of_evaluations(&design.evaluations);
    evaluations.admit("evaluation", cycles)?;
    ArenaChains::of_process_states(&process.states, &evaluations).admit("process state", cycles)
}

impl From<CadIrReadWire> for CadIr {
    fn from(wire: CadIrReadWire) -> Self {
        Self {
            fragment: wire.fragment,
            scope: wire.scope,
            omitted: wire.omitted,
            source: wire.source,
            tolerances: wire.tolerances,
            up_axis: wire.up_axis,
            geometry: wire.geometry,
            model: wire.model,
            design: wire.design,
            process: wire.process,
            native: wire.native,
        }
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for CadIr {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "CadIr".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::CadIr").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        CadIrWriteWire::json_schema(generator)
    }
}

impl CadIr {
    /// Appends staged neutral and native records, then admits the combined document.
    ///
    /// The admission callback can only read the document. On `Err`, every arena
    /// and feature-parent relation returns to its preceding state. Existing
    /// geometry and native payloads are not cloned. Source metadata and document
    /// tolerances are unchanged.
    ///
    /// ```compile_fail
    /// use cadmpeg_ir::{CadIr, document::{Model, Topology}, native::Native};
    /// let mut ir = CadIr::empty();
    /// ir.try_append(Topology::default(), Model::default(), Native::default(), |candidate| {
    ///     candidate.geometry.points.clear();
    ///     Ok(Ok::<(), ()>(()))
    /// });
    /// ```
    #[doc(hidden)]
    pub fn try_append<T, E>(
        &mut self,
        geometry: Topology,
        model: Model,
        native: Native,
        admit: impl FnOnce(&Self) -> Result<Result<T, E>, CodecError>,
    ) -> Result<Result<T, E>, CodecError> {
        let native_lengths = (!native.0.is_empty()).then(|| {
            self.native
                .0
                .iter()
                .map(|(format, namespace)| {
                    let arenas = namespace
                        .arenas()
                        .iter()
                        .map(|(arena, records)| (arena.to_owned(), records.len()))
                        .collect::<BTreeMap<_, _>>();
                    (format.to_owned(), arenas)
                })
                .collect::<BTreeMap<_, _>>()
        });
        let saved = arena_lengths(self);
        self.geometry.append(geometry);
        self.model.append(model);
        for (format, mut namespace) in native.0 {
            match self.native.0.entry(format) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(namespace);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let destination = entry.get_mut().arenas_mut();
                    for (arena, mut records) in std::mem::take(namespace.arenas_mut()) {
                        match destination.entry(arena) {
                            std::collections::btree_map::Entry::Vacant(entry) => {
                                entry.insert(records);
                            }
                            std::collections::btree_map::Entry::Occupied(mut entry) => {
                                entry.get_mut().append(&mut records);
                            }
                        }
                    }
                }
            }
        }
        let result = admit(self);
        if !result.as_ref().is_ok_and(Result::is_ok) {
            truncate_arenas(self, &saved);
            if let Some(lengths) = &native_lengths {
                self.native.0.retain(|format, namespace| {
                    let Some(arenas) = lengths.get(format) else {
                        return false;
                    };
                    namespace.arenas_mut().retain(|arena, records| {
                        let Some(length) = arenas.get(arena) else {
                            return false;
                        };
                        records.truncate(*length);
                        true
                    });
                    true
                });
            }
        }
        result
    }

    /// Deserialize the reserved `unknowns` arena for `format`.
    pub fn native_unknowns(
        &self,
        format: &str,
    ) -> Result<Vec<NativeUnknownRecord>, crate::native::NativeConvertError> {
        self.native_unknowns_iter(format).collect()
    }

    /// Deserialize the reserved `unknowns` arena for `format` one record at a
    /// time.
    ///
    /// Retained source populations reach hundreds of thousands of records, so a
    /// caller that rebuilds the arena — reducing it for hashing, say — should
    /// consume this rather than [`native_unknowns`](Self::native_unknowns) and
    /// convert each record before the next is read, which keeps the typed
    /// population and the rebuilt one from ever coexisting.
    pub fn native_unknowns_iter<'a>(
        &'a self,
        format: &str,
    ) -> impl Iterator<Item = Result<NativeUnknownRecord, crate::native::NativeConvertError>> + 'a
    {
        self.native
            .namespace_any(format)
            .into_iter()
            .flat_map(|namespace| namespace.arena_iter_as("unknowns"))
    }

    /// Replace the reserved `unknowns` arena for `format`.
    #[doc(hidden)]
    pub fn set_native_unknowns(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: &str,
        records: &[NativeUnknownRecord],
    ) -> Result<(), crate::native::NativeConvertError> {
        self.set_native_unknowns_from(ctx, format, records.iter())
    }

    /// Replace the reserved `unknowns` arena for `format` one record at a time.
    ///
    /// A caller that derives its product references from a larger population
    /// should derive them inside the iterator: each reference is serialized as
    /// it is produced, so the derived population is never resident alongside the
    /// arena built from it.
    /// Duplicate identities are refused before the document changes.
    ///
    /// Only the reserved product projection can enter through this route.
    ///
    /// ```compile_fail
    /// use cadmpeg_ir::CadIr;
    /// let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    /// let raw = cadmpeg_core::json!({"id": "test:native:unknown#0", "extra": true});
    /// CadIr::empty().set_native_unknowns_from(&ctx, "test", [raw]).unwrap();
    /// ```
    #[doc(hidden)]
    pub fn set_native_unknowns_from<T: Borrow<NativeUnknownRecord>, I: IntoIterator<Item = T>>(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: &str,
        records: I,
    ) -> Result<(), crate::native::NativeConvertError> {
        let codec = crate::native::namespace_codec(format)?;
        let records = crate::native::arena_from(
            ctx,
            records.into_iter().map(|record| {
                Ok::<_, crate::native::NativeConvertError>(UnknownProjection(record))
            }),
        )?;

        for pair in records.windows(2) {
            if pair[0].id() == pair[1].id() {
                return Err(crate::native::NativeConvertError::InvalidCollection(
                    format!("duplicate native unknown record {}", pair[0].id()),
                ));
            }
        }

        self.native
            .namespace_any_mut(codec)
            .arenas_mut()
            .insert(cadmpeg_core::nonblank_literal!("unknowns"), records);
        Ok(())
    }

    /// Construct an empty document with default tolerances and full scope.
    ///
    /// Fixtures and in-progress assembly use this constructor. Decoders that
    /// have classified source metadata use [`Self::decoded`].
    pub fn empty() -> Self {
        Self {
            fragment: false,
            scope: ContentScope::full(),
            omitted: Omissions::new(),
            source: None,
            tolerances: Tolerances::default(),
            up_axis: None,
            geometry: Topology::default(),
            model: Model::default(),
            design: Design::default(),
            process: Process::default(),
            native: Native::default(),
        }
    }

    /// Construct a decoded document with classified source metadata.
    ///
    /// The document holds full scope until the sealed decode wrapper records
    /// the scope the backend delivered.
    pub fn decoded(source: SourceMeta) -> Self {
        Self {
            source: Some(source),
            ..Self::empty()
        }
    }

    /// IR schema version emitted by serialization and accepted on deserialize.
    pub fn ir_version(&self) -> &str {
        IR_VERSION
    }

    /// The classes whose neutral arenas this document holds.
    #[must_use]
    pub const fn scope(&self) -> ContentScope {
        self.scope
    }

    /// Declare which neutral arena classes the document holds. A scope
    /// that breaks a rule of §2.1 is set as given; validation reports each
    /// [`ScopeViolation`].
    pub fn set_scope(&mut self, scope: ContentScope) {
        self.scope = scope;
    }

    /// The products this document does not hold because its decode skipped
    /// them (§2.1).
    #[must_use]
    pub const fn omitted(&self) -> &Omissions {
        &self.omitted
    }

    /// The products this document does not hold, to edit.
    pub fn omitted_mut(&mut self) -> &mut Omissions {
        &mut self.omitted
    }

    /// Every breach of the scope rules of §2.1, in this order: the held
    /// class whose required class the scope excludes; for each excluded
    /// class, each of its arenas that holds a record; and for each excluded
    /// class, each arena of a held class that holds a reference into it. A
    /// record references a class where it names the id of a record of that
    /// class; a model record also references the design class where it reads
    /// it (§2.1). Arenas follow registry order.
    #[must_use]
    pub fn scope_violations(&self) -> Vec<ScopeViolation> {
        let scope = self.scope;
        let arenas = self.arenas();
        let excluded: Vec<ArenaClass> = ArenaClass::ALL
            .into_iter()
            .filter(|class| !scope.holds(*class))
            .collect();
        let mut violations: Vec<ScopeViolation> = scope
            .unmet_requirement()
            .map(|unmet| ScopeViolation::Unmet {
                held: unmet.held,
                required: unmet.required,
            })
            .into_iter()
            .collect();
        for &class in &excluded {
            violations.extend(
                arenas
                    .populated_arenas(class)
                    .into_iter()
                    .map(|arena| ScopeViolation::Populated { arena }),
            );
        }
        for &class in &excluded {
            let targets = arenas.identities_of(class);
            let mut referencing = if targets.is_empty() {
                std::collections::BTreeSet::new()
            } else {
                arenas.naming(scope, &targets)
            };
            if class == ArenaClass::Design {
                referencing.extend(
                    design_references::holders(&self.model)
                        .into_iter()
                        .filter(|(arena, ids)| scope.holds(arena.class()) && !ids.is_empty())
                        .map(|(arena, _)| arena),
                );
            }
            violations.extend(
                ArenaName::ALL
                    .iter()
                    .filter(|arena| referencing.contains(*arena))
                    .map(|&arena| ScopeViolation::Referenced { class, arena }),
            );
        }
        violations
    }

    /// The first registered arena of `class` that holds a record.
    #[must_use]
    pub fn populated_arena(&self, class: ArenaClass) -> Option<ArenaName> {
        self.arenas().populated_arena(class)
    }

    #[doc(hidden)]
    pub const fn arenas(&self) -> Arenas<'_> {
        Arenas {
            geometry: &self.geometry,
            model: &self.model,
            design: &self.design,
            process: &self.process,
        }
    }

    /// Total number of admitted neutral entities across all arenas.
    #[must_use]
    pub fn entity_count(&self) -> usize {
        self.arenas().entity_count()
    }

    /// Returns whether any geometry carrier, tessellation, or point cloud was
    /// transferred into this document.
    #[must_use]
    pub fn has_transferred_geometry(&self) -> bool {
        self.geometry.has_transferred_geometry()
            || !self.model.tessellations.is_empty()
            || !self.model.point_clouds.is_empty()
    }

    /// Strict parser for tests that refuses any addition to the document.
    #[doc(hidden)]
    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        /// Every member but `ir_version` is skipped.
        #[derive(Deserialize)]
        struct VersionProbe {
            #[serde(default, deserialize_with = "deserialize_probe_version")]
            ir_version: Option<serde_json::Value>,
        }
        cadmpeg_core::named_optional_field!(
            deserialize_probe_version,
            serde_json::Value,
            "ir_version"
        );

        let probe = crate::bounds::read_json::<VersionProbe>(s)?;
        check_ir_version(probe.ir_version.as_ref())?;
        let wire = one_zero::from_str::<CadIrReadWire>(s).map_err(|error| {
            match legacy::omitted_arena_refusal(&error.to_string()) {
                Some(refusal) => serde::de::Error::custom(refusal),
                None => error,
            }
        })?;
        check_ir_version(wire.ir_version.as_ref())?;
        wire.check_arena_order().map_err(serde::de::Error::custom)?;
        wire.admit()
    }

    pub(crate) fn is_finalized(&self) -> bool {
        self.geometry.is_finalized()
            && self.model.is_finalized()
            && self.design.is_finalized()
            && self.process.is_finalized()
            && self.native.is_finalized()
    }

    pub(crate) fn repeated_ids(&mut self, differing: DifferingCopies) -> Vec<RepeatedId> {
        self.repeated_ids_on(differing, cadmpeg_core::parallelism())
    }

    pub(crate) fn repeated_ids_on(
        &mut self,
        differing: DifferingCopies,
        workers: usize,
    ) -> Vec<RepeatedId> {
        self.finalize_on(workers);
        let native_count = self
            .native
            .0
            .values()
            .flat_map(|ns| ns.arenas().values())
            .map(Vec::len)
            .sum::<usize>();
        if workers < 2 || cfg!(target_arch = "wasm32") || self.entity_count() + native_count < 4096
        {
            let mut repeated = self.geometry.repeated_ids("geometry", differing);
            repeated.extend(self.model.repeated_ids("model", differing));
            repeated.extend(self.design.repeated_ids("design", differing));
            repeated.extend(self.process.repeated_ids("process", differing));
            repeated.extend(self.native.repeated_ids(differing));
            return repeated;
        }
        let mut jobs: Vec<ArenaRepeatedScan<'_>> = Vec::new();
        self.geometry
            .queue_repeated_id_scans("geometry", differing, &mut jobs);
        self.model
            .queue_repeated_id_scans("model", differing, &mut jobs);
        self.design
            .queue_repeated_id_scans("design", differing, &mut jobs);
        self.process
            .queue_repeated_id_scans("process", differing, &mut jobs);
        for (format, namespace) in &mut self.native.0 {
            let codec = format.as_str().to_owned();
            for (arena, records) in namespace.arenas_mut() {
                if records.len() > 1 {
                    let codec = codec.clone();
                    let arena = arena.as_str().to_owned();
                    jobs.push((
                        records.len(),
                        Box::new(move || {
                            let mut repeated = Vec::new();
                            drop_repeated_copies(
                                records,
                                crate::native::NativeRecord::id,
                                &crate::arenas::Arena::Native { codec, arena },
                                differing,
                                &mut repeated,
                            );
                            repeated
                        }),
                    ));
                }
            }
        }
        let mut jobs = jobs.into_iter().enumerate().collect::<Vec<_>>();
        jobs.sort_by_key(|(_, (len, _))| std::cmp::Reverse(*len));
        let mut found = Schedule::at_once(workers).map_owned(jobs, |(at, (_, scan))| (at, scan()));
        found.sort_unstable_by_key(|(at, _)| *at);
        found
            .into_iter()
            .flat_map(|(_, repeated)| repeated)
            .collect()
    }

    pub(crate) fn ids_in_order(&self) -> bool {
        self.geometry.unordered_arena().is_none()
            && self.model.unordered_arena().is_none()
            && self.design.unordered_arena().is_none()
            && self.process.unordered_arena().is_none()
            && self.native.unordered_arena().is_none()
    }

    /// Leaves the design class out of the model (§2.1): states each model
    /// record without its references into the design class, and returns the
    /// ids of those records with the give-up seeds of the records whose own
    /// target is a design record.
    pub(crate) fn leave_design_out(&mut self) -> (Vec<String>, Vec<crate::arenas::Seed>) {
        let (kept, left_out) = design_references::leave_out(&mut self.model);
        let seeds = left_out
            .into_iter()
            .map(|(arena, id)| crate::arenas::Seed {
                arena: crate::arenas::Arena::Home {
                    home: arena.home().as_str(),
                    field: arena.key(),
                },
                id,
            })
            .collect();
        (kept, seeds)
    }

    /// Sort geometry, model, design, process, native, and unknown-record
    /// arenas by identity.
    pub fn finalize(&mut self) {
        self.finalize_on(cadmpeg_core::parallelism());
    }

    fn finalize_on(&mut self, workers: usize) {
        let native_count = || {
            self.native
                .0
                .values()
                .flat_map(|ns| ns.arenas().values())
                .map(Vec::len)
                .sum::<usize>()
        };
        if workers < 2
            || cfg!(target_arch = "wasm32")
            || self.entity_count() + native_count() < 4096
        {
            self.geometry.finalize();
            self.model.finalize();
            self.design.finalize();
            self.process.finalize();
            self.native.finalize();
            return;
        }

        let mut jobs = Vec::new();
        self.geometry.queue_sorts(&mut jobs);
        self.model.queue_sorts(&mut jobs);
        self.design.queue_sorts(&mut jobs);
        self.process.queue_sorts(&mut jobs);
        for ns in self.native.0.values_mut() {
            for rows in ns.arenas_mut().values_mut().filter(|rows| rows.len() > 1) {
                jobs.push((
                    rows.len(),
                    Box::new(move || crate::native::sort_records(rows)),
                ));
            }
        }
        jobs.sort_unstable_by_key(|(len, _)| std::cmp::Reverse(*len));
        Schedule::at_once(workers).map_owned(jobs, |(_, sort)| sort());
    }

    /// Releases this document's arenas across worker threads when the
    /// document is large enough to benefit from parallel teardown.
    pub fn drop_parallel(self) {
        self.drop_parallel_with(Vec::new());
    }

    /// Releases this document's arenas together with each teardown task in
    /// `extras` across worker threads when large enough to benefit.
    #[doc(hidden)]
    pub fn drop_parallel_with(self, extras: Vec<Box<dyn FnOnce() + Send>>) {
        let workers = cadmpeg_core::parallelism();
        let native_count: usize = self
            .native
            .0
            .values()
            .flat_map(|ns| ns.arenas().values())
            .map(Vec::len)
            .sum();
        let small_doc = self
            .entity_count()
            .checked_add(native_count)
            .is_some_and(|n| n < 4096)
            && self.design.evaluations.len() < 16
            && self.process.states.len() < 16;
        if workers <= 1 || cfg!(target_arch = "wasm32") || (small_doc && extras.is_empty()) {
            drop(self);
            for extra in extras {
                extra();
            }
            return;
        }
        let Self {
            fragment: _,
            scope: _,
            omitted,
            source,
            tolerances: _,
            up_axis: _,
            geometry,
            model,
            mut design,
            mut process,
            mut native,
        } = self;
        let mut tasks: Vec<Box<dyn FnOnce() + Send>> = Vec::with_capacity(extras.len() + 8);
        tasks.push(Box::new(move || drop(geometry)));
        tasks.extend(extras);
        let eval_len = design.evaluations.len();
        if eval_len >= workers * 2 && eval_len >= 16 {
            let chunk = eval_len.div_ceil(workers);
            let mut rest = std::mem::take(&mut design.evaluations);
            while rest.len() > chunk {
                let tail = rest.split_off(rest.len() - chunk);
                tasks.push(Box::new(move || drop(tail)));
            }
            if !rest.is_empty() {
                tasks.push(Box::new(move || drop(rest)));
            }
        }
        let state_len = process.states.len();
        if state_len >= workers * 2 && state_len >= 16 {
            let chunk = state_len.div_ceil(workers);
            let mut rest = std::mem::take(&mut process.states);
            while rest.len() > chunk {
                let tail = rest.split_off(rest.len() - chunk);
                tasks.push(Box::new(move || drop(tail)));
            }
            if !rest.is_empty() {
                tasks.push(Box::new(move || drop(rest)));
            }
        }
        if !design.is_empty() {
            tasks.push(Box::new(move || drop(design)));
        }
        if !process.is_empty() {
            tasks.push(Box::new(move || drop(process)));
        }
        tasks.push(Box::new(move || drop(model)));
        for ns in native.0.values_mut() {
            for records in ns.arenas_mut().values_mut() {
                if records.len() >= 1024 {
                    let arena = std::mem::take(records);
                    tasks.push(Box::new(move || drop(arena)));
                }
            }
        }
        if !native.is_empty() {
            tasks.push(Box::new(move || drop(native)));
        }
        tasks.push(Box::new(move || drop(source)));
        drop(omitted);
        Schedule::at_once(workers).map_owned(tasks, |job| job());
    }

    /// Count arena rows and native loss tallies without running validation.
    pub fn census(&self) -> BTreeMap<CensusKey, usize> {
        census::count(crate::document::native_view::NativeView::new(self, None))
    }
}

impl Arena {
    /// The arena at `field` of `home`, where a document has one.
    #[must_use]
    pub fn home(home: &str, field: &str) -> Option<Self> {
        let home = ArenaHome::parse(home)?;
        ArenaName::ALL
            .iter()
            .find(|arena| arena.home() == home && arena.key() == field)
            .map(|arena| Self::Home {
                home: home.as_str(),
                field: arena.key(),
            })
    }

    /// The classes whose records the arena can hold.
    #[must_use]
    pub fn classes(&self) -> Vec<ArenaClass> {
        match self {
            Self::Home { home, field } => ArenaName::ALL
                .iter()
                .filter(|arena| arena.home().as_str() == *home && arena.key() == *field)
                .map(|arena| arena.class())
                .collect(),
            Self::Native { .. } => ArenaClass::ALL.to_vec(),
        }
    }
}

impl ValidationCoverage {
    /// The exclusions stated by the input document. Process data is optional
    /// at design depth.
    #[must_use]
    pub fn for_document(ir: &crate::CadIr) -> Self {
        let scope = ir.scope();
        let required = if scope.design {
            ContentScope::design()
        } else {
            ContentScope::full()
        };
        Self {
            excluded_classes: scope.missing_from(required).into_iter().collect(),
            omitted: ir.omitted().clone(),
            skipped_native: BTreeSet::new(),
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod drop_parallel_tests {
    use super::CadIr;
    use crate::ids::PointId;
    use crate::math::Point3;
    use crate::scalar::FinitePoint3;
    use crate::topology::Point;

    #[test]
    fn drop_parallel_releases_populated_document_and_extras() {
        struct Guard(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let mut ir = CadIr::empty();
        for i in 0..1024_usize {
            let pid = PointId::mint(format!("test:model:point#{i:04}")).unwrap();
            let pos =
                FinitePoint3::new(Point3::new(f64::from(u32::try_from(i).unwrap()), 0.0, 0.0))
                    .unwrap();
            ir.geometry.points.push(Point::new(pid, pos, None));
        }
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let extras: Vec<Box<dyn FnOnce() + Send>> = (0..4)
            .map(|_| {
                let guard = Guard(std::sync::Arc::clone(&dropped));
                let job: Box<dyn FnOnce() + Send> = Box::new(move || drop(guard));
                job
            })
            .collect();
        ir.drop_parallel_with(extras);
        assert_eq!(dropped.load(std::sync::atomic::Ordering::Relaxed), 4);
        CadIr::empty().drop_parallel();
    }
}

cadmpeg_core::named_optional_field!(deserialize_ir_version, serde_json::Value, "ir_version");
cadmpeg_core::named_optional_field!(deserialize_source, SourceMeta, "source");
cadmpeg_core::named_optional_field!(deserialize_up_axis, UpAxis, "up_axis");
