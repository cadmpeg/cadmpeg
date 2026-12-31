// SPDX-License-Identifier: Apache-2.0
//! Features, their definitions, and stored geometry.
//!
//! A feature holds one operation and the cleanup the source states for its
//! result. The operation vocabulary holds typed operations, `Unresolved` for
//! an operation known without its operands, `Native` for one whose meaning is
//! not established, and `Stored` for a feature defined by stored geometry.

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::configuration::FeatureStateOverride;
use super::construction::{kinds, Construction};
use super::dimension::Dimension;
use super::names::CodecName;
use super::names::NativeName;
use super::ops::assembly::{
    AssemblyContext, ComponentPattern, MirrorComponents, Place, PlaceSet, RigidGroup,
};
use super::ops::body::{
    Combine, DeleteBodies, DeleteFaces, Extract, Flex, Graft, MoveFaces, Pattern, ReplaceFaces,
    ReverseBodies, Split, TemplateInstance, TransformBodies,
};
use super::ops::datum::Datum;
use super::ops::dressup::{
    Chamfer, Decal, Dome, Draft, Emboss, EmbossEffect, Fillet, Hole, Offset, OffsetResult,
    ShellFeature, Thicken, Thread,
};
use super::ops::fabrication::{CellField, LivingHinge, PlateJoint};
use super::ops::shared::Joint;
use super::ops::sheet_metal::SheetMetal;
use super::ops::surface::{
    BoundaryFill, CurveFeature, Extend, Form, ImplicitSweep, Knit, MeshFeature, Patch, Unsew,
    UnsewFaces,
};
use super::ops::swept::{Extrude, HelicalSweep, Loft, Primitive, Revolve, Rib, Sweep};
use super::options::{Boolean, BooleanOp, NativeOptions, SolidOutput};
use super::selection::{DefinitionRef, SetSelection};
use crate::design::ids::SpreadsheetId;
use crate::design::ids::{FeatureId, ParameterId};
use crate::design::ids::{SketchId, SpatialSketchId};
use crate::ids::TessellationId;
use crate::ids::{BodyId, Identity, ProductDefinitionId};
use crate::scalar::{PositiveLength, PositiveReal};
use crate::transform::Transform;

/// A feature of a scope's history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Feature {
    /// The feature's identity.
    pub id: FeatureId,
    /// The feature's name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Whether the feature is suppressed, a literal or bound to a parameter.
    /// `None` means the source does not state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_suppressed"
    )]
    pub suppressed: Option<Dimension<bool>>,
    /// The feature's one operation and the cleanup of its result.
    pub definition: FeatureDefinition,
    /// The placement the source applies to the feature's own result after the
    /// operation, as a construction whose components can be bound.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement"
    )]
    pub placement: Option<Box<Construction<kinds::Frame>>>,
    /// The definition under which the source lists the feature, in a scope
    /// that spans several definitions. `None` in a scope that spans one, or
    /// where the decoder did not establish the owner.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_component"
    )]
    pub component: Option<ProductDefinitionId>,
    /// The feature in another scope that defines this one. `None` means the
    /// source states no such feature.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_driven_by"
    )]
    pub driven_by: Option<Driver>,
    /// The source states operation operands that this feature does not state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
    /// The feature's native record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(Feature, DesignFeature, id);

/// What a feature states beside its operation that has a part in its result.
/// A writer whose target holds only the operation refuses each one, or names
/// its loss.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BesideOperation<'a> {
    /// Operands of the operation that the document does not state.
    Unstated,
    /// A placement of the result after the operation.
    Placement,
    /// A feature of another scope that defines this one.
    DrivenBy,
    /// Participants in an assembly.
    Assembly,
    /// Whether redundant splitter boundaries are removed from the result.
    Refine(bool),
    /// The Boolean tolerance.
    FuzzyTolerance(&'a FuzzyTolerance),
}

impl Feature {
    /// What the feature states beside the operation of `definition`, its own
    /// or the one that applies in a configuration. Its suppression and the
    /// definition that lists it are not among them.
    pub fn beside_operation<'a>(
        &'a self,
        definition: &'a FeatureDefinition,
    ) -> impl Iterator<Item = BesideOperation<'a>> {
        let Self {
            id: _,
            name: _,
            suppressed: _,
            definition: _,
            placement,
            component: _,
            driven_by,
            unstated,
            native_ref: _,
        } = self;
        let FeatureDefinition {
            operation: _,
            assembly,
            refine,
            fuzzy_tolerance,
        } = definition;
        [
            unstated.map(|_| BesideOperation::Unstated),
            placement.as_ref().map(|_| BesideOperation::Placement),
            driven_by.as_ref().map(|_| BesideOperation::DrivenBy),
            assembly.as_ref().map(|_| BesideOperation::Assembly),
            refine.map(BesideOperation::Refine),
            fuzzy_tolerance
                .as_ref()
                .map(BesideOperation::FuzzyTolerance),
        ]
        .into_iter()
        .flatten()
    }

    /// Whether the feature asks for a treatment of its result that a kernel
    /// does not give by itself: the removal of splitter boundaries, or a
    /// Boolean tolerance of its own.
    #[must_use]
    pub fn treats_its_result(&self) -> bool {
        let tolerance = self.definition.fuzzy_tolerance.as_ref();
        self.definition.refine == Some(true)
            || tolerance.is_some_and(|tolerance| *tolerance != FuzzyTolerance::KernelDefault)
    }

    /// Whether the feature states that it is suppressed, as a literal.
    #[must_use]
    pub const fn is_suppressed(&self) -> bool {
        matches!(self.suppressed, Some(Dimension::Literal(true)))
    }

    /// Whether the feature is stateless (§5.4) by its own statement: it is
    /// suppressed, or its operation cannot change a state.
    /// [`CadIr::is_stateless`](crate::CadIr::is_stateless) also reads the
    /// configurations and the parameters.
    #[must_use]
    pub fn is_stateless(&self) -> bool {
        self.definition
            .stateless_where(self.is_suppressed().then_some(true))
    }

    /// The definition that applies where `states`, nearest first, are what
    /// the levels of a configuration state for the feature (§5.11).
    pub fn definition_under<'a>(
        &'a self,
        states: impl IntoIterator<Item = &'a FeatureStateOverride>,
    ) -> &'a FeatureDefinition {
        states
            .into_iter()
            .find_map(|state| state.definition.as_ref())
            .unwrap_or(&self.definition)
    }

    /// Whether the feature is suppressed under `states`: what the nearest
    /// states, else its own `suppressed`, where `bound` gives a parameter's
    /// Boolean value. `None` where the document states no suppression or does
    /// not give the value of the parameter.
    ///
    /// # Errors
    ///
    /// Returns the refusal of `bound`.
    pub fn suppressed_under<'a, E>(
        &self,
        states: impl IntoIterator<Item = &'a FeatureStateOverride>,
        bound: impl FnOnce(&ParameterId) -> Result<Option<bool>, E>,
    ) -> Result<Option<bool>, E> {
        if let Some(own) = states.into_iter().find_map(|state| state.suppressed) {
            return Ok(Some(own));
        }
        Ok(match &self.suppressed {
            None => None,
            Some(Dimension::Literal(value)) => Some(*value),
            Some(Dimension::Parameter(parameter)) => bound(parameter)?,
            Some(Dimension::Negated(parameter)) => bound(parameter)?.map(|value| !value),
        })
    }

    /// Whether the feature is stateless under `states` (§5.4, D34, D35): it
    /// is suppressed there, or the operation of the definition that applies
    /// there cannot change a state.
    ///
    /// # Errors
    ///
    /// Returns the refusal of `bound`.
    pub fn stateless_under<'a, E>(
        &'a self,
        states: impl Iterator<Item = &'a FeatureStateOverride> + Clone,
        bound: impl FnOnce(&ParameterId) -> Result<Option<bool>, E>,
    ) -> Result<bool, E> {
        let suppressed = self.suppressed_under(states.clone(), bound)?;
        Ok(self.definition_under(states).stateless_where(suppressed))
    }
}

/// The feature that defines a feature generated in another scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Driver {
    /// A feature of this document.
    Feature(FeatureId),
    /// A feature this document does not state, by the source's name.
    Native(NativeName),
}

/// A feature's one operation, the assembly context it runs in, and the
/// cleanup the source states for its result. On the wire it has no wrapper
/// level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct FeatureDefinition {
    /// The operation.
    pub operation: FeatureOperation,
    /// The participants of an assembly feature, which runs its operation in
    /// an assembly over them. `None` on every other feature.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_assembly"
    )]
    pub assembly: Option<AssemblyContext>,
    /// Whether redundant splitter boundaries are removed from the result.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_refine"
    )]
    pub refine: Option<bool>,
    /// The Boolean tolerance the feature carries.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fuzzy_tolerance"
    )]
    pub fuzzy_tolerance: Option<FuzzyTolerance>,
}

impl FeatureDefinition {
    /// Whether a feature of this definition is stateless (§5.4), where
    /// `suppressed` is what is known of its suppression: it is suppressed, or
    /// the operation cannot change a state.
    #[must_use]
    pub fn stateless_where(&self, suppressed: Option<bool>) -> bool {
        suppressed == Some(true) || self.operation.cannot_change_state()
    }
}

/// The Boolean tolerance a feature carries.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum FuzzyTolerance {
    /// The modeling kernel's default tolerance.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    KernelDefault,
    /// A tolerance determined from the participating shapes.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Automatic,
    /// A stated positive tolerance.
    Explicit(Dimension<PositiveLength>),
}

/// The operation of a feature: an arm per operation of the feature families
/// (§6.1 to §6.7), and the stored, unresolved, and native forms.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum FeatureOperation {
    /// A planar sketch: names the sketch record the feature owns.
    Sketch(SketchId),
    /// A spatial sketch: names the sketch record the feature owns.
    SpatialSketch(SpatialSketchId),
    /// A sheet: names the sheet record the feature owns.
    Spreadsheet(SpreadsheetId),
    /// A datum (§6.2).
    Datum(Box<Datum>),
    /// An extrusion (§6.3).
    Extrude(Box<Extrude>),
    /// A revolution (§6.3).
    Revolve(Box<Revolve>),
    /// A sweep (§6.3).
    Sweep(Box<Sweep>),
    /// A helical sweep (§6.3).
    HelicalSweep(Box<HelicalSweep>),
    /// A rib (§6.3).
    Rib(Box<Rib>),
    /// A primitive (§6.3).
    Primitive(Box<Primitive>),
    /// A loft (§6.3).
    Loft(Box<Loft>),
    /// A fillet (§6.4).
    Fillet(Box<Fillet>),
    /// A chamfer (§6.4).
    Chamfer(Box<Chamfer>),
    /// A shell (§6.4).
    Shell(Box<ShellFeature>),
    /// A draft (§6.4).
    Draft(Box<Draft>),
    /// A thicken (§6.4).
    Thicken(Box<Thicken>),
    /// An offset (§6.4).
    Offset(Box<Offset>),
    /// A hole (§6.4).
    Hole(Box<Hole>),
    /// A thread (§6.4).
    Thread(Box<Thread>),
    /// An emboss (§6.4).
    Emboss(Box<Emboss>),
    /// A dome (§6.4).
    Dome(Box<Dome>),
    /// A decal (§6.4).
    Decal(Box<Decal>),
    /// A pattern or mirror (§6.5).
    Pattern(Box<Pattern>),
    /// A template instance (§6.5).
    TemplateInstance(Box<TemplateInstance>),
    /// A combine (§6.5).
    Combine(Box<Combine>),
    /// A split (§6.5).
    Split(Box<Split>),
    /// A deletion of bodies (§6.5).
    DeleteBodies(Box<DeleteBodies>),
    /// A reversal of surface bodies (§6.5).
    ReverseBodies(Box<ReverseBodies>),
    /// An extraction (§6.5).
    Extract(Box<Extract>),
    /// A transformation of bodies (§6.5).
    TransformBodies(Box<TransformBodies>),
    /// A flex (§6.5).
    Flex(Box<Flex>),
    /// A field of repeated cells (§6.4).
    CellField(Box<CellField>),
    /// A living hinge (§6.4).
    LivingHinge(Box<LivingHinge>),
    /// A joint of plates (§6.4).
    PlateJoint(Box<PlateJoint>),
    /// A move of faces (§6.5).
    MoveFaces(Box<MoveFaces>),
    /// A deletion of faces (§6.5).
    DeleteFaces(Box<DeleteFaces>),
    /// A replacement of faces (§6.5).
    ReplaceFaces(Box<ReplaceFaces>),
    /// A graft (§6.5).
    Graft(Box<Graft>),
    /// A patch (§6.6).
    Patch(Box<Patch>),
    /// A knit (§6.6).
    Knit(Box<Knit>),
    /// An unsew (§6.6).
    Unsew(Box<Unsew>),
    /// An unsew of faces (§6.6).
    UnsewFaces(Box<UnsewFaces>),
    /// An extension (§6.6).
    Extend(Box<Extend>),
    /// An implicit-section sweep (§6.6).
    ImplicitSweep(Box<ImplicitSweep>),
    /// A boundary fill (§6.6).
    BoundaryFill(Box<BoundaryFill>),
    /// A wireframe curve (§6.6).
    Curve(Box<CurveFeature>),
    /// A subdivision form (§6.6).
    Form(Box<Form>),
    /// A sheet-metal feature (§6.6).
    SheetMetal(Box<SheetMetal>),
    /// A mesh feature (§6.6).
    Mesh(Box<MeshFeature>),
    /// A placement of one occurrence (§6.7).
    Place(Box<Place>),
    /// A placement of several occurrences in one feature (§6.7).
    PlaceSet(Box<PlaceSet>),
    /// A joint between two occurrences (§6.7).
    Joint(Box<Joint>),
    /// Occurrences held in their relative placement (§6.7).
    RigidGroup(Box<RigidGroup>),
    /// Components repeated along a layout (§6.7).
    ComponentPattern(Box<ComponentPattern>),
    /// Components mirrored across a plane (§6.7).
    MirrorComponents(Box<MirrorComponents>),
    /// A design feature whose removed volume is the volume a manufacturing
    /// operation machines.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    MaterialRemoval,
    /// A feature defined by stored geometry.
    Stored {
        /// The bodies the feature contributes, whose records are in the state
        /// after the feature. `None` states that the source stores no
        /// separate geometry for the feature.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_bodies"
        )]
        bodies: Option<Vec<BodyId>>,
        /// The tessellations a mesh import contributes.
        tessellations: Vec<TessellationId>,
        /// Where the geometry came from.
        origin: StoredOrigin,
        /// Options of the feature whose meaning or typed home is not
        /// established.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        native_options: NativeOptions,
        /// Options of the feature that have no design meaning.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        source_settings: NativeOptions,
    },
    /// An operation whose kind is known and whose typed form the decoder
    /// could not build.
    Unresolved {
        /// The operation's family.
        family: OperationFamily,
        /// Options read of the operation whose meaning or typed home is not
        /// established.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        native_options: NativeOptions,
        /// Options read of the operation that have no design meaning.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        source_settings: NativeOptions,
    },
    /// An operation whose complete meaning is not established.
    Native {
        /// The operation's kind, written `codec:kind`.
        kind: CodecName,
        /// The known effect of a non-modeling timeline item, if established.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_marker"
        )]
        marker: Option<TimelineMarker>,
        /// What the source states about the feature's geometry, including
        /// bodies, faces, edges, and sketches. An absent field means unknown.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_geometry"
        )]
        geometry: Option<NativeGeometry>,
        /// Options whose meaning is not established.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        native_options: NativeOptions,
        /// Options with no design meaning.
        #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
        source_settings: NativeOptions,
    },
}

/// What the source states about a native feature's geometric result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum NativeGeometry {
    /// The source states no geometry for the feature.
    None,
    /// The source states geometry for the feature that the decoder did not read.
    Unread,
}

/// The effect of a timeline item that does not construct or change bodies.
/// This does not identify an occurrence or resolve any native operands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum TimelineMarker {
    /// Displays an image as a modeling reference.
    ReferenceImage,
    /// Records creation of an assembly component without a resolved placement.
    ComponentCreation,
    /// Records fixing an occurrence in place.
    Grounding,
    /// Records a snapshot of occurrence positions.
    PositionCapture,
    /// Marks the part as a weldment, whose bodies the source groups into
    /// cut-list items.
    Weldment,
    /// Writes bodies to files of their own and changes none of them.
    BodyExport,
}

impl FeatureOperation {
    /// An operation kept as its source names it, with no marker, geometry
    /// statement, retained option, or setting.
    #[must_use]
    pub const fn native(kind: CodecName) -> Self {
        Self::Native {
            kind,
            marker: None,
            geometry: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }
    }

    /// An operation of which only the family is known.
    #[must_use]
    pub const fn unresolved(family: OperationFamily) -> Self {
        Self::Unresolved {
            family,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }
    }

    /// Whether the operation's kind cannot change a state (§5.4): a sketch,
    /// a sheet, a datum, a pattern whose instances are features of their
    /// own, a template instance, a decal, a mesh section, and an
    /// `Unresolved` operation of a family whose every operation is one of
    /// these.
    #[must_use]
    pub fn cannot_change_state(&self) -> bool {
        match self {
            Self::Sketch(_)
            | Self::SpatialSketch(_)
            | Self::Spreadsheet(_)
            | Self::Datum(_)
            | Self::TemplateInstance(_)
            | Self::Decal(_) => true,
            Self::Pattern(pattern) => {
                matches!(
                    pattern.instances,
                    super::ops::body::PatternInstances::Members(_)
                )
            }
            Self::Mesh(mesh) => matches!(mesh.kind, super::ops::surface::MeshKind::Section { .. }),
            Self::Unresolved { family, .. } => matches!(
                family,
                OperationFamily::Sketch
                    | OperationFamily::SpatialSketch
                    | OperationFamily::Spreadsheet
                    | OperationFamily::Datum
                    | OperationFamily::TemplateInstance
                    | OperationFamily::Decal
            ),
            _ => false,
        }
    }

    /// Whether the operation places or connects occurrences: a `Place`,
    /// `PlaceSet`, `Joint`, `RigidGroup`, `ComponentPattern`, or
    /// `MirrorComponents`, or an `Unresolved` operation of one of these
    /// families. A member of an unordered container with such an operation
    /// has no result of its own (§5.3).
    #[must_use]
    pub fn places_occurrences(&self) -> bool {
        matches!(
            self,
            Self::Place(_)
                | Self::PlaceSet(_)
                | Self::Joint(_)
                | Self::RigidGroup(_)
                | Self::ComponentPattern(_)
                | Self::MirrorComponents(_)
                | Self::Unresolved {
                    family: OperationFamily::Place
                        | OperationFamily::PlaceSet
                        | OperationFamily::Joint
                        | OperationFamily::RigidGroup
                        | OperationFamily::ComponentPattern
                        | OperationFamily::MirrorComponents,
                    ..
                }
        )
    }

    /// The operation's family discriminant, or `None` for `Stored` and
    /// `Native`.
    #[must_use]
    pub fn family(&self) -> Option<OperationFamily> {
        Some(match self {
            Self::Sketch(_) => OperationFamily::Sketch,
            Self::SpatialSketch(_) => OperationFamily::SpatialSketch,
            Self::Spreadsheet(_) => OperationFamily::Spreadsheet,
            Self::Datum(_) => OperationFamily::Datum,
            Self::Extrude(_) => OperationFamily::Extrude,
            Self::Revolve(_) => OperationFamily::Revolve,
            Self::Sweep(_) => OperationFamily::Sweep,
            Self::HelicalSweep(_) => OperationFamily::HelicalSweep,
            Self::Rib(_) => OperationFamily::Rib,
            Self::Primitive(_) => OperationFamily::Primitive,
            Self::Loft(_) => OperationFamily::Loft,
            Self::Fillet(_) => OperationFamily::Fillet,
            Self::Chamfer(_) => OperationFamily::Chamfer,
            Self::Shell(_) => OperationFamily::Shell,
            Self::Draft(_) => OperationFamily::Draft,
            Self::Thicken(_) => OperationFamily::Thicken,
            Self::Offset(_) => OperationFamily::Offset,
            Self::Hole(_) => OperationFamily::Hole,
            Self::Thread(_) => OperationFamily::Thread,
            Self::Emboss(_) => OperationFamily::Emboss,
            Self::Dome(_) => OperationFamily::Dome,
            Self::Decal(_) => OperationFamily::Decal,
            Self::Pattern(_) => OperationFamily::Pattern,
            Self::TemplateInstance(_) => OperationFamily::TemplateInstance,
            Self::Combine(_) => OperationFamily::Combine,
            Self::Split(_) => OperationFamily::Split,
            Self::DeleteBodies(_) => OperationFamily::DeleteBodies,
            Self::ReverseBodies(_) => OperationFamily::ReverseBodies,
            Self::Extract(_) => OperationFamily::Extract,
            Self::TransformBodies(_) => OperationFamily::TransformBodies,
            Self::Flex(_) => OperationFamily::Flex,
            Self::MoveFaces(_) => OperationFamily::MoveFaces,
            Self::DeleteFaces(_) => OperationFamily::DeleteFaces,
            Self::ReplaceFaces(_) => OperationFamily::ReplaceFaces,
            Self::Graft(_) => OperationFamily::Graft,
            Self::Patch(_) => OperationFamily::Patch,
            Self::Knit(_) => OperationFamily::Knit,
            Self::Unsew(_) => OperationFamily::Unsew,
            Self::UnsewFaces(_) => OperationFamily::UnsewFaces,
            Self::Extend(_) => OperationFamily::Extend,
            Self::ImplicitSweep(_) => OperationFamily::ImplicitSweep,
            Self::BoundaryFill(_) => OperationFamily::BoundaryFill,
            Self::Curve(_) => OperationFamily::Curve,
            Self::Form(_) => OperationFamily::Form,
            Self::SheetMetal(_) => OperationFamily::SheetMetal,
            Self::Mesh(_) => OperationFamily::Mesh,
            Self::Place(_) => OperationFamily::Place,
            Self::PlaceSet(_) => OperationFamily::PlaceSet,
            Self::Joint(_) => OperationFamily::Joint,
            Self::RigidGroup(_) => OperationFamily::RigidGroup,
            Self::ComponentPattern(_) => OperationFamily::ComponentPattern,
            Self::MirrorComponents(_) => OperationFamily::MirrorComponents,
            Self::CellField(_) => OperationFamily::CellField,
            Self::LivingHinge(_) => OperationFamily::LivingHinge,
            Self::PlateJoint(_) => OperationFamily::PlateJoint,
            Self::MaterialRemoval => OperationFamily::MaterialRemoval,
            Self::Unresolved { family, .. } => *family,
            Self::Stored { .. } | Self::Native { .. } => return None,
        })
    }

    /// The operation's variant name, derived from [`Self::family`] plus the
    /// variants without a single family.
    #[must_use]
    pub fn variant_name(&self) -> String {
        match self {
            Self::Stored { .. } => "Stored".to_owned(),
            Self::Unresolved { .. } => "Unresolved".to_owned(),
            Self::Native { .. } => "Native".to_owned(),
            other => other
                .family()
                .map_or_else(|| "Feature".to_owned(), |family| format!("{family:?}")),
        }
    }
}

/// Where a feature's stored geometry came from.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum StoredOrigin {
    /// Geometry the source holds as the feature's own content, with no record
    /// of where it came from.
    Base {},
    /// Geometry the source records as imported from a file.
    Imported {},
    /// A copy of geometry defined elsewhere in the source that keeps no link
    /// to it.
    Snapshot {},
    /// A frozen copy that keeps its link.
    Linked(Box<Link>),
}

/// The link of a frozen copy of geometry to the geometry it copies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Link {
    /// The linked entities. Its picks' contexts state the source definition,
    /// the assembly the link runs through, and the configuration each level
    /// reads, and its anchor the state it reads.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source"
    )]
    pub source: Option<SetSelection>,
    /// The source definition, and the configuration of it the link reads,
    /// only where `source` is absent or unread.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_document"
    )]
    pub document: Option<DefinitionRef>,
    /// A frozen placement of the copy.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub transform: Option<Transform>,
    /// The uniform factor the source stores as such, applied about the
    /// source definition's origin before `transform`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale"
    )]
    pub scale: Option<PositiveReal>,
    /// Whether the copy follows its source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_associative"
    )]
    pub associative: Option<bool>,
    /// The source's record of the link's health.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_state"
    )]
    pub state: Option<LinkState>,
    /// The native record that holds the link.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

/// The source's record of a link's associativity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum LinkState {
    /// The copy matches its source.
    Current,
    /// The source changed after the copy was made.
    OutOfDate,
    /// The source does not resolve.
    Broken,
    /// The copy does not follow its source.
    Locked,
}

/// The fieldless discriminant of [`FeatureOperation`], one variant per arm
/// except `Unresolved`, `Native`, and `Stored`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum OperationFamily {
    /// A planar sketch.
    Sketch,
    /// A spatial sketch.
    SpatialSketch,
    /// A sheet.
    Spreadsheet,
    /// A datum.
    Datum,
    /// An extrusion.
    Extrude,
    /// A revolution.
    Revolve,
    /// A sweep.
    Sweep,
    /// A helical sweep.
    HelicalSweep,
    /// A rib.
    Rib,
    /// A primitive.
    Primitive,
    /// A loft.
    Loft,
    /// A fillet.
    Fillet,
    /// A chamfer.
    Chamfer,
    /// A shell.
    Shell,
    /// A draft.
    Draft,
    /// A thicken.
    Thicken,
    /// An offset.
    Offset,
    /// A hole.
    Hole,
    /// A thread.
    Thread,
    /// An emboss.
    Emboss,
    /// A dome.
    Dome,
    /// A decal.
    Decal,
    /// A pattern or mirror.
    Pattern,
    /// A template instance.
    TemplateInstance,
    /// A combine.
    Combine,
    /// A split.
    Split,
    /// A deletion of bodies.
    DeleteBodies,
    /// A reversal of surface bodies.
    ReverseBodies,
    /// An extraction.
    Extract,
    /// A transformation of bodies.
    TransformBodies,
    /// A flex.
    Flex,
    /// A field of repeated cells.
    CellField,
    /// A living hinge.
    LivingHinge,
    /// A joint of plates.
    PlateJoint,
    /// A move of faces.
    MoveFaces,
    /// A deletion of faces.
    DeleteFaces,
    /// A replacement of faces.
    ReplaceFaces,
    /// A graft.
    Graft,
    /// A patch.
    Patch,
    /// A knit.
    Knit,
    /// An unsew.
    Unsew,
    /// An unsew of faces.
    UnsewFaces,
    /// An extension.
    Extend,
    /// An implicit-section sweep.
    ImplicitSweep,
    /// A boundary fill.
    BoundaryFill,
    /// A wireframe curve.
    Curve,
    /// A subdivision form.
    Form,
    /// A sheet-metal feature.
    SheetMetal,
    /// A mesh feature.
    Mesh,
    /// A placement of a component.
    Place,
    /// A placement of a set of components.
    PlaceSet,
    /// A joint.
    Joint,
    /// A rigid group.
    RigidGroup,
    /// A component pattern.
    ComponentPattern,
    /// A mirror of components.
    MirrorComponents,
    /// A material removal.
    MaterialRemoval,
}

cadmpeg_core::named_optional_field!(deserialize_assembly<T>, T, "assembly");
cadmpeg_core::named_optional_field!(deserialize_associative<T>, T, "associative");
cadmpeg_core::named_optional_field!(deserialize_bodies<T>, T, "bodies");
cadmpeg_core::named_optional_field!(deserialize_component<T>, T, "component");
cadmpeg_core::named_optional_field!(deserialize_document<T>, T, "document");
cadmpeg_core::named_optional_field!(deserialize_driven_by<T>, T, "driven_by");
cadmpeg_core::named_optional_field!(deserialize_fuzzy_tolerance<T>, T, "fuzzy_tolerance");
cadmpeg_core::named_optional_field!(deserialize_marker<T>, T, "marker");
cadmpeg_core::named_optional_field!(deserialize_geometry<T>, T, "geometry");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_placement<T>, T, "placement");
cadmpeg_core::named_optional_field!(deserialize_refine<T>, T, "refine");
cadmpeg_core::named_optional_field!(deserialize_scale<T>, T, "scale");
cadmpeg_core::named_optional_field!(deserialize_source<T>, T, "source");
cadmpeg_core::named_optional_field!(deserialize_state<T>, T, "state");
cadmpeg_core::named_optional_field!(deserialize_suppressed<T>, T, "suppressed");
cadmpeg_core::named_optional_field!(deserialize_transform<T>, T, "transform");
cadmpeg_core::named_optional_field!(deserialize_unstated<T>, T, "unstated");

enum Built<Output, Field> {
    Solid(Output),
    Joined(Field),
    Unstated,
    Absent,
}

impl<Output, Field> Built<Output, Field> {
    fn solid(self) -> Option<Output> {
        match self {
            Self::Solid(output) => Some(output),
            Self::Joined(_) | Self::Unstated | Self::Absent => None,
        }
    }
}

/// What `$operation` states about the body it builds, borrowed with
/// `$borrow`.
macro_rules! built {
    ($operation:expr, $($borrow:tt)+) => {
        match $operation {
            FeatureOperation::Extrude(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::Revolve(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::Sweep(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::HelicalSweep(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::Primitive(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::Loft(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::ImplicitSweep(op) => Built::Solid($($borrow)+ op.output),
            FeatureOperation::Rib(op) => Built::Joined($($borrow)+ op.boolean),
            FeatureOperation::Thicken(op) => Built::Joined($($borrow)+ op.boolean),
            FeatureOperation::BoundaryFill(op) => Built::Joined($($borrow)+ op.boolean),
            FeatureOperation::Patch(op) => Built::Joined($($borrow)+ op.output.boolean),
            FeatureOperation::Knit(op) => Built::Joined($($borrow)+ op.output.boolean),
            FeatureOperation::Extend(op) => match $($borrow)+ op.output {
                Some(output) => Built::Joined($($borrow)+ output.boolean),
                None => Built::Unstated,
            },
            FeatureOperation::Offset(op) => match $($borrow)+ op.result {
                OffsetResult::Copy(output) => Built::Joined($($borrow)+ output.boolean),
                OffsetResult::Move {} => Built::Absent,
            },
            FeatureOperation::Sketch(_)
            | FeatureOperation::SpatialSketch(_)
            | FeatureOperation::Spreadsheet(_)
            | FeatureOperation::Datum(_)
            | FeatureOperation::Fillet(_)
            | FeatureOperation::Chamfer(_)
            | FeatureOperation::Shell(_)
            | FeatureOperation::Draft(_)
            | FeatureOperation::Hole(_)
            | FeatureOperation::Thread(_)
            | FeatureOperation::Emboss(_)
            | FeatureOperation::Dome(_)
            | FeatureOperation::Decal(_)
            | FeatureOperation::Pattern(_)
            | FeatureOperation::TemplateInstance(_)
            | FeatureOperation::Combine(_)
            | FeatureOperation::Split(_)
            | FeatureOperation::DeleteBodies(_)
            | FeatureOperation::ReverseBodies(_)
            | FeatureOperation::Extract(_)
            | FeatureOperation::TransformBodies(_)
            | FeatureOperation::Flex(_)
            | FeatureOperation::CellField(_)
            | FeatureOperation::LivingHinge(_)
            | FeatureOperation::PlateJoint(_)
            | FeatureOperation::MoveFaces(_)
            | FeatureOperation::DeleteFaces(_)
            | FeatureOperation::ReplaceFaces(_)
            | FeatureOperation::Graft(_)
            | FeatureOperation::Unsew(_)
            | FeatureOperation::UnsewFaces(_)
            | FeatureOperation::Curve(_)
            | FeatureOperation::Form(_)
            | FeatureOperation::SheetMetal(_)
            | FeatureOperation::Mesh(_)
            | FeatureOperation::Place(_)
            | FeatureOperation::PlaceSet(_)
            | FeatureOperation::Joint(_)
            | FeatureOperation::RigidGroup(_)
            | FeatureOperation::ComponentPattern(_)
            | FeatureOperation::MirrorComponents(_)
            | FeatureOperation::MaterialRemoval
            | FeatureOperation::Stored { .. }
            | FeatureOperation::Unresolved { .. }
            | FeatureOperation::Native { .. } => Built::Absent,
        }
    };
}

/// `$field` of the operation `$operation`, where the operation and no record
/// of its own holds it.
macro_rules! option_field {
    ($operation:expr, $field:ident, [$($kind:ident),* $(,)?]) => {
        match $operation {
            $(FeatureOperation::$kind(op) => Some(&mut op.$field),)*
            FeatureOperation::Stored { $field, .. }
            | FeatureOperation::Unresolved { $field, .. }
            | FeatureOperation::Native { $field, .. } => Some($field),
            FeatureOperation::Sketch(_)
            | FeatureOperation::SpatialSketch(_)
            | FeatureOperation::Spreadsheet(_)
            | FeatureOperation::MaterialRemoval => None,
        }
    };
    ($operation:expr, $field:ident) => {
        option_field!($operation, $field, [
            Datum, Extrude, Revolve, Sweep, HelicalSweep, Rib, Primitive, Loft, Fillet, Chamfer,
            Shell, Draft, Thicken, Offset, Hole, Thread, Emboss, Dome, Decal, Pattern,
            TemplateInstance, Combine, Split, DeleteBodies, ReverseBodies, Extract, TransformBodies, Flex,
            CellField, LivingHinge, PlateJoint,
            MoveFaces, DeleteFaces, ReplaceFaces, Graft, Patch, Knit, Unsew, UnsewFaces, Extend,
            ImplicitSweep, BoundaryFill, Curve, Form, SheetMetal, Mesh, Place, PlaceSet, Joint,
            RigidGroup, ComponentPattern, MirrorComponents,
        ])
    };
}

/// Where an operation states the `Boolean` of the body it builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BooleanPaths {
    /// The field path of the `Boolean` in a feature.
    pub field: &'static str,
    /// The field path of the targets of a `Boolean::Apply` there.
    pub targets: &'static str,
}

impl BooleanPaths {
    /// The paths where the solid output holds the `Boolean`.
    pub const OF_OUTPUT: Self = Self {
        field: "definition.operation.value.output.boolean",
        targets: "definition.operation.value.output.boolean.targets",
    };
    /// The paths where the operation itself holds the `Boolean`.
    pub const OWN: Self = Self {
        field: "definition.operation.value.boolean",
        targets: "definition.operation.value.boolean.targets",
    };
}

/// The fields that operations of several kinds have.
impl FeatureOperation {
    /// Whether the operation builds a body and combines it by its own
    /// `Boolean`: a swept, lofted, primitive, or implicit operation, a rib, a
    /// thicken, and a boundary fill.
    #[must_use]
    pub fn builds_body(&self) -> bool {
        self.boolean_paths().is_some()
    }

    /// The paths of the `Boolean` of an operation that [`Self::builds_body`].
    #[must_use]
    pub fn boolean_paths(&self) -> Option<BooleanPaths> {
        match self {
            Self::Rib(_) | Self::Thicken(_) | Self::BoundaryFill(_) => Some(BooleanPaths::OWN),
            _ => self.solid_output().map(|_| BooleanPaths::OF_OUTPUT),
        }
    }

    /// The `Boolean` of an operation that [`Self::builds_body`], to change it.
    pub fn boolean_mut(&mut self) -> Option<&mut Option<Boolean>> {
        match self {
            Self::Rib(op) => Some(&mut op.boolean),
            Self::Thicken(op) => Some(&mut op.boolean),
            Self::BoundaryFill(op) => Some(&mut op.boolean),
            _ => self.solid_output_mut().map(|output| &mut output.boolean),
        }
    }

    /// The options whose meaning or typed home is not established. `None` for
    /// a sketch and a spreadsheet, whose own records hold what they state, and
    /// for a material removal.
    pub fn native_options_mut(&mut self) -> Option<&mut NativeOptions> {
        option_field!(self, native_options)
    }

    /// The options that have no design meaning. `None` where
    /// [`Self::native_options_mut`] is.
    pub fn source_settings_mut(&mut self) -> Option<&mut NativeOptions> {
        option_field!(self, source_settings)
    }

    /// The form and the `Boolean` of the solid, thin-walled, or sheet body
    /// that a swept, primitive, or implicit operation builds.
    #[must_use]
    pub fn solid_output(&self) -> Option<&SolidOutput> {
        built!(self, &).solid()
    }

    /// The output that [`Self::solid_output`] gives, to change it.
    pub fn solid_output_mut(&mut self) -> Option<&mut SolidOutput> {
        built!(self, &mut).solid()
    }

    /// Promote a leading `Boolean::Apply { op: BooleanOp::Join, .. }` on a
    /// solid, thicken, or boundary-fill output to `Boolean::NewBody`, returning
    /// the exactness field path to mark `Exactness::Inferred`.
    pub fn promote_leading_new_body(&mut self) -> Option<&'static str> {
        if matches!(self, Self::Rib(_)) {
            return None;
        }
        let field = self.boolean_paths()?.field;
        let boolean = self.boolean_mut()?;
        if matches!(
            boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                ..
            })
        ) {
            *boolean = Some(Boolean::NewBody);
            Some(field)
        } else {
            None
        }
    }

    /// The `Boolean` field of the operation's result.
    #[must_use]
    pub fn boolean(&self) -> BooleanField<'_> {
        match built!(self, &) {
            Built::Solid(output) => output.boolean.as_ref().into(),
            Built::Joined(boolean) => boolean.as_ref().into(),
            Built::Unstated => BooleanField::Unstated,
            Built::Absent => BooleanField::Absent,
        }
    }
}

/// The `Boolean` field of an operation's result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BooleanField<'a> {
    /// The operation's result has no `Boolean`.
    Absent,
    /// The operation leaves its `Boolean` unstated.
    Unstated,
    /// The stated `Boolean`.
    Stated(&'a Boolean),
}

impl<'a> From<Option<&'a Boolean>> for BooleanField<'a> {
    fn from(boolean: Option<&'a Boolean>) -> Self {
        boolean.map_or(Self::Unstated, Self::Stated)
    }
}

/// Whether `operation` builds a tool body that it combines with the state
/// it enters (§5.4): one that states `Boolean::Apply`, a `Hole`, or an
/// `Emboss` whose effect is not `Scribe`. `None` where the operation is
/// `Unresolved` or `Native`, or states no Boolean or effect.
pub fn builds_tool_body(operation: &FeatureOperation) -> Option<bool> {
    match operation {
        FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. } => None,
        FeatureOperation::Hole(_) => Some(true),
        FeatureOperation::Emboss(op) => match op.effect {
            EmbossEffect::Emboss { .. } | EmbossEffect::Engrave { .. } => Some(true),
            EmbossEffect::Scribe => Some(false),
            EmbossEffect::Native(_) => None,
        },
        _ => match operation.boolean() {
            BooleanField::Absent => Some(false),
            BooleanField::Unstated => None,
            BooleanField::Stated(boolean) => Some(matches!(boolean, Boolean::Apply { .. })),
        },
    }
}

#[cfg(test)]
mod tests;
