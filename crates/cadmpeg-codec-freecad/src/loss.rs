// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `FreeCAD` `.fcstd` decoding and writing.
//!
//! Every fallback, approximation, and drop the codec reports carries a
//! stable machine-readable code from [`FreecadLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`FreecadLossCode::note`] is the single practical construction path for a
//! [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller.
//!
use cadmpeg_ir::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("fcstd");

cadmpeg_ir::loss_codes! {
/// A stable, machine-readable identifier for one `.fcstd` transfer loss.
///
/// Variants are grouped by the record family whose transfer degraded. The
/// string form (via [`FreecadLossCode::code`]) is the stable contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum FreecadLossCode {
    /// Template geometry or positioned text remains in its SVG asset.
    TemplateNotTransferred,
    /// A synthesized document omits a record or a record field.
    WriterRecordOmitted,
    /// The written document holds the evaluated bodies and no design history.
    WriterHistoryOmitted,
    /// A closed conic edge has no stated parameter interval.
    WriterIntervalAssumed,
    /// A sketch with unread support uses the origin XY plane.
    WriterPlaneAssumed,
    /// An infinite sketch line has a length that the source does not state.
    WriterLineLengthAssumed,
    /// The stored horizontal view axis has no nonzero neutral direction.
    DrawingViewAxisNotTransferred,
    /// Projected model-view edges have no persisted curve collection.
    ViewGeometryNotStored,
    /// The view family has no admitted projected geometry.
    ViewGeometryNotTransferred,
    /// Drawing appearance has no complete physical style.
    DrawingStyleNotTransferred,
    /// A stored drawing fact has no member of the drawing record.
    DrawingFactUnstated,
    /// Persisted drawing content remains native.
    DrawingSheetNotTransferred,
    /// Persisted drawing content remains native.
    DrawingTitleBlockNotTransferred,
    /// Persisted drawing content remains native.
    DrawingCosmeticEdgeNotTransferred,
    /// Persisted drawing content remains native.
    DrawingCosmeticVertexNotTransferred,
    /// Persisted drawing content remains native.
    DrawingCenterLineNotTransferred,
    /// Persisted drawing content remains native.
    DrawingGeometryFormatNotTransferred,
    /// Persisted drawing content remains native.
    DrawingDimensionGeometryNotTransferred,
    /// Annotation X/Y is read in the listing page or clip frame, since no view
    /// or parent link names the frame it is measured from.
    DrawingAnnotationPositionFrameAssumed,
    /// A mesh use has no complete neutral placement path.
    MeshPlacementNotTransferred,
    /// Mesh occurrence expansion reached its input-scaled local work cap.
    MeshPlacementBounded,
    /// A property payload cannot enter the admitted persistence graph.
    PersistencePayloadUnresolved,
    /// An optional file reference has no readable archive payload.
    PersistenceSideEntryUnresolved,
    /// Redundant persistence counts disagree with framed XML populations.
    PersistenceCountNoncanonical,
    /// One owner stores two property elements of one name; the one `FreeCAD`
    /// restores last is kept.
    PersistencePropertyRepeated,
    /// An object is in a cycle of dependencies, and its operands in the cycle
    /// name their source with no resolved entity.
    FeatureCyclicHistory,
    /// Feature retains its native kind without a complete neutral operation.
    FeatureNativeKindRetained,
    /// A decoded operation operand cannot be stated in the design layer.
    FeatureOperandNotTransferred,
    /// A draft takes its pull direction from a sketch line or an edge; it is
    /// read as a pattern reads its axis, which no file shows for a draft.
    FeatureAxisLineAssumed,
    /// A `Draft` array does not state its copies as occurrences of its base.
    FeatureArrayCopiesUnstated,
    /// The numbers of a `Draft` array do not state the layout of its copies.
    FeatureArrayLayoutUnstated,
    /// A native operation value cannot be stated in the design layer.
    FeatureNativeValueOmitted,
    /// A sheet metal object cannot be stated in the design layer.
    FeatureSheetMetalNotTransferred,
    /// The design has no state that identifies a feature's stored output bodies.
    FeatureOutputNotStated,
    /// A revolution has no complete admitted angular construction.
    FeatureRevolutionNotTransferred,
    /// A wall of the `SheetMetal` add-on whose shape is absent or does not
    /// follow from its properties, or whose options have no neutral form.
    FeatureSheetMetalWallNotTransferred,
    /// A `Draft` clone that is not its one source at another place.
    FeatureCloneNotTransferred,
    /// A corner relief of the `SheetMetal` add-on whose shape is absent or does
    /// not follow from its properties, or whose options have no neutral form.
    FeatureSheetMetalCornerReliefNotTransferred,
    /// A flat pattern of the `SheetMetal` add-on whose shape is absent or does
    /// not follow from its properties, or whose options have no neutral form.
    FeatureSheetMetalFlatPatternNotTransferred,
    /// A wall of the `SheetMetal` add-on stores its unfolded shape. The unfold
    /// after it is a step that the file does not store.
    FeatureSheetMetalUnfoldDerived,
    /// A removal feature starts from an empty body.
    FeatureRemovalWithoutBase,
    /// A primitive has no admitted local-to-model frame.
    FeaturePrimitivePlacementUnresolved,
    /// A link that follows its linked object's own placement places an
    /// object the scope holds no own occurrence of.
    FeatureLinkPlacementUnresolved,
    /// An assembly joint names no object for a connector or a blank joint
    /// type, or grounds an object that the scope holds no occurrence of.
    FeatureJointUnresolved,
    /// An assembly `Distance` joint names an element whose shape is in
    /// another document or is not decoded, so the form `FreeCAD` solves the
    /// joint in is unknown; the joint keeps the distance as a native option.
    FeatureJointDistanceUnresolved,
    /// An assembly `Distance` joint names an element whose shape is in
    /// another document or is not decoded; the joint has the one form that
    /// the element types allow at the saved positions.
    FeatureJointDistanceFormAssumed,
    /// An assembly `Distance` joint states a negative separation of two
    /// points, which `FreeCAD`'s solver cannot satisfy; the joint keeps the
    /// distance as a native option.
    FeatureJointDistanceUnsatisfiable,
    /// An `ExpressionEngine` entry of an assembly joint drives a property
    /// that binds no parameter: a joint value stated as the stored one or
    /// derived from it, or a property the joint does not state. The
    /// expression stays in the native record or the parameter.
    FeatureJointValueUnbound,
    /// An assembly joint stores `Activated` other than as one
    /// `App::PropertyBool` value; the joint takes its suppression from
    /// `Suppressed`, and the flag stays in its native property.
    FeatureJointFlagUnread,
    /// An object stores `Placement` with a value other than its
    /// `LinkPlacement`; the decoder applies `LinkPlacement`.
    AssemblyPlacementAliasNoncanonical,
    /// A design parameter stores an empty expression; its stored value stands
    /// as its definition.
    ParameterExpressionEmpty,
    /// A spreadsheet formula's kind is not found; its parameter states none.
    ParameterKindUnread,
    /// A formula's kind repeats a string by a plain number whose value the
    /// file does not store; the kind takes the number as an integer.
    ParameterIntegerAssumed,
    /// A spreadsheet cell holds a number that is not finite; its parameter
    /// has no value.
    ParameterValueNonFinite,
    /// An expression references a property that is no parameter; the
    /// reference stays the source's text.
    ParameterDependencyDropped,
    /// No feature lists the composite-pattern stage that holds a parameter.
    ParameterStageNotTransferred,
    /// A bound enumeration configuration table is not stated as configurations.
    ParameterConfigurationTableNotTransferred,
    /// No design parameter holds the target of an `ExpressionEngine` entry;
    /// the entry stays in the native record.
    ParameterBindingUnheld,
    /// A bound expression gives another value than its property stores; it is
    /// stated as the source's text.
    ParameterExpressionDisagrees,
    /// Sketch geometry record retains a native kind without solved geometry.
    SketchNativeGeometry,
    /// A sketch B-spline has no admitted finite neutral representation.
    SketchNurbsNative,
    /// A sketch conic uses an assumed axial normal.
    SketchConicNormalAssumed,
    /// Sketch constraint retains a native relation kind without neutral semantics.
    SketchNativeConstraint,
    /// A sketch constraint has both index and name expression bindings.
    SketchConstraintBindingConflict,
    /// Cached sketch geometry has no matching live external reference.
    SketchExternalReferenceUnresolved,
    /// Optional external sketch cache cannot be projected; live links remain authoritative.
    SketchExternalCacheUnresolved,
    /// Topology color values were retained because their count did not match mapped topology.
    AppearanceTopologyColorCountMismatch,
    /// A primitive style size could not enter the neutral appearance.
    AppearancePrimitiveSizeNotTransferred,
    /// The appearance or mesh of a shape held outside the current geometry
    /// remains in its GUI record or side entry.
    AppearanceStateNotTransferred,
    /// A material's image or image path stays in its native property; no neutral
    /// texture states it.
    AppearanceMaterialImageNotTransferred,
    /// A line style other than the default stays in its native property.
    AppearanceLineStyleNotTransferred,
    /// A link's own material, or its override of single elements, stays native.
    AppearanceLinkOverrideNotTransferred,
    /// The faces of a Body show the face materials of its Tip.
    AppearanceTipFaceColorsAssumed,
    /// The declared persistence schema names no dialect this codec has a strategy for.
    SourceDialectUnverified,
    /// The GUI document used schema-1 vocabulary under another declaration.
    SourceGuiSchemaUnverified,
    /// Optional persistent naming metadata could not be interpreted.
    ElementMapMetadataUnresolved,
    /// A shape's string-table index or a mapped name's string id names no
    /// record of the fully read string tables.
    ElementMapStringReferenceDangling,
    /// A parameter-space curve could not enter neutral geometry.
    PcurveNotTransferred,
    /// Equal-matrix pcurves have no admitted matching native location chain.
    PcurveLocationAmbiguous,
    /// Native topology remains retained when location identity expansion reaches its local cap.
    TopologyLocationIdentityBounded,
    /// Non-boundary edge geometry transfers with its face incidence retained natively.
    TopologyNonBoundaryIncidenceRetained,
    /// An edge endpoint keeps its additional free use in the native shape record.
    TopologyFreeVertexIncidenceRetained,
    /// Additional shell wire incidence retains its native ownership.
    TopologyWireOwnershipRetained,
    /// A face with no boundary wire on a plane, cylinder, or cone is stated partial.
    TopologyFaceBoundaryUnstated,
    /// A face with no surface and no triangulation has no carrier and is not stated.
    TopologyFaceSurfaceUnstated,
    /// A face whose every boundary wire runs one seam edge out and back on one
    /// parameter-space curve encloses no area; the face is kept as stored.
    TopologyZeroAreaSeamFace,
    /// A shape listed twice at one location restates its topology records, and the later ones are not stated.
    TopologyRecordRepeated,
    /// Producer version metadata used an alias or conflicting declarations.
    ProgramVersionNoncanonical,
    /// Persistence version metadata used a lowercase alias.
    FileVersionNoncanonical,
    /// Persistence file-version declaration cannot select a legacy map encoding.
    FileVersionUnverified,
    /// The ZIP central directory did not read, and the members come from
    /// their local headers.
    ContainerDirectoryRecovered,
    /// Nonempty inline legacy map has no verified file-version interpretation.
    ElementMapVersionUnresolved,
    /// A sketch's attachment support names an object no design record
    /// restates; the plane's input is unread.
    DesignSketchSupportUnread,
    /// Body membership is absent for a sketch.
    DesignComponentUnstated,
    /// An external geometry links an object that no design record
    /// restates, or stores no link; its source is the native pick of the
    /// link, or unread.
    DesignSketchSourceUnread,
    /// A sketch's attachment offset has no post steps; the resolved frame
    /// holds it.
    DesignSketchOffsetUnstated,
    /// An expression binds a component of a sketch's attachment offset that
    /// no post step binds; the step holds the stored value.
    DesignSketchOffsetUnbound,
    /// A sketch entity has no planar curve and states its native kind.
    DesignSketchEntityNative,
    /// A sketch constraint states its native kind where its kind has a typed
    /// relation.
    DesignSketchRelationNative,
    /// A sketch relation states a curve for a point whose position the curve
    /// does not store.
    DesignSketchLocusUnplaced,
    /// A sketch constraint names the center position of a parabola; the
    /// point there is read as the vertex.
    DesignSketchLocusAssumed,
    /// A text that a step takes as its profile is a sketch of the curves of
    /// its stored outline. The text and its font are not editable.
    DesignTextOutlineAsCurves,
    /// The stored outline of a text that a step takes as its profile does not
    /// make a sketch; the text keeps its native kind.
    DesignTextOutlineUnstated,
    /// A filled Draft object that a step takes as its profile is a sketch of
    /// the curves of its stored outline, which do not follow its values.
    DesignDraftOutlineAsCurves,
    /// The stored outline of a filled Draft object that a step takes as its
    /// profile does not make a sketch; the object keeps its native kind.
    DesignDraftOutlineUnstated,
    /// A manufacturing operand is stored and no process field states it.
    ProcessOperandNotTransferred,
}
}

impl FreecadLossCode {
    /// The stable string identifier. This is the gating contract.
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::DrawingViewAxisNotTransferred => "drawing.view-axis-not-transferred",
            Self::WriterRecordOmitted => "writer.record-omitted",
            Self::WriterHistoryOmitted => "writer.history-omitted",
            Self::WriterIntervalAssumed => "writer.interval-assumed",
            Self::WriterPlaneAssumed => "writer.plane-assumed",
            Self::WriterLineLengthAssumed => "writer.line-length-assumed",
            Self::TemplateNotTransferred => "drawing.template-not-transferred",
            Self::ViewGeometryNotStored => "drawing.view-geometry-not-stored",
            Self::ViewGeometryNotTransferred => "drawing.view-geometry-not-transferred",
            Self::DrawingStyleNotTransferred => "drawing.style-not-transferred",
            Self::DrawingFactUnstated => "drawing.fact-unstated",
            Self::DrawingSheetNotTransferred => "drawing.sheet-not-transferred",
            Self::DrawingTitleBlockNotTransferred => "drawing.title-block-not-transferred",
            Self::DrawingCosmeticEdgeNotTransferred => "drawing.cosmetic-edge-not-transferred",
            Self::DrawingCosmeticVertexNotTransferred => "drawing.cosmetic-vertex-not-transferred",
            Self::DrawingCenterLineNotTransferred => "drawing.center-line-not-transferred",
            Self::DrawingGeometryFormatNotTransferred => "drawing.geometry-format-not-transferred",
            Self::DrawingAnnotationPositionFrameAssumed => {
                "drawing.annotation-position-frame-assumed"
            }
            Self::DrawingDimensionGeometryNotTransferred => {
                "drawing.dimension-geometry-not-transferred"
            }
            Self::MeshPlacementNotTransferred => "geometry.mesh-placement-not-transferred",
            Self::MeshPlacementBounded => "geometry.mesh-placement-bounded",
            Self::PersistencePayloadUnresolved => "metadata.persistence-payload-unresolved",
            Self::PersistenceSideEntryUnresolved => "metadata.persistence-side-entry-unresolved",
            Self::PersistenceCountNoncanonical => "metadata.persistence-count-noncanonical",
            Self::PersistencePropertyRepeated => "metadata.persistence-property-repeated",
            Self::FeatureCyclicHistory => "feature.cyclic-history",
            Self::FeaturePrimitivePlacementUnresolved => "feature.primitive-placement-unresolved",
            Self::FeatureLinkPlacementUnresolved => "feature.link-placement-unresolved",
            Self::FeatureJointUnresolved => "feature.joint-unresolved",
            Self::FeatureJointDistanceUnresolved => "feature.joint-distance-unresolved",
            Self::FeatureJointDistanceFormAssumed => "feature.joint-distance-form-assumed",
            Self::FeatureJointDistanceUnsatisfiable => "feature.joint-distance-unsatisfiable",
            Self::FeatureJointValueUnbound => "feature.joint-value-unbound",
            Self::AssemblyPlacementAliasNoncanonical => "assembly.placement-alias-noncanonical",
            Self::FeatureNativeKindRetained => "feature.native-kind-retained",
            Self::FeatureOperandNotTransferred => "feature.operand-not-transferred",
            Self::FeatureAxisLineAssumed => "feature.axis-line-assumed",
            Self::FeatureArrayCopiesUnstated => "feature.array-copies-unstated",
            Self::FeatureArrayLayoutUnstated => "feature.array-layout-unstated",
            Self::FeatureNativeValueOmitted => "feature.native-value-omitted",
            Self::FeatureSheetMetalNotTransferred => "feature.sheet-metal-not-transferred",
            Self::FeatureOutputNotStated => "feature.output-not-stated",
            Self::FeatureRevolutionNotTransferred => "feature.revolution-not-transferred",
            Self::FeatureSheetMetalWallNotTransferred => "feature.sheet-metal-wall-not-transferred",
            Self::FeatureCloneNotTransferred => "feature.clone-not-transferred",
            Self::FeatureSheetMetalCornerReliefNotTransferred => {
                "feature.sheet-metal-corner-relief-not-transferred"
            }
            Self::FeatureSheetMetalFlatPatternNotTransferred => {
                "feature.sheet-metal-flat-pattern-not-transferred"
            }
            Self::FeatureSheetMetalUnfoldDerived => "feature.sheet-metal-unfold-derived",
            Self::FeatureJointFlagUnread => "feature.joint-flag-unread",
            Self::ParameterExpressionEmpty => "parameter.expression-empty",
            Self::ParameterKindUnread => "parameter.kind-unread",
            Self::ParameterIntegerAssumed => "parameter.integer-assumed",
            Self::ParameterValueNonFinite => "parameter.value-non-finite",
            Self::ParameterDependencyDropped => "parameter.dependency-dropped",
            Self::ParameterStageNotTransferred => "parameter.stage-not-transferred",
            Self::ParameterConfigurationTableNotTransferred => {
                "parameter.configuration-table-not-transferred"
            }
            Self::ParameterBindingUnheld => "parameter.binding-unheld",
            Self::ParameterExpressionDisagrees => "parameter.expression-disagrees",
            Self::FeatureRemovalWithoutBase => "feature.removal-without-base",
            Self::SketchNativeGeometry => "sketch.native-geometry",
            Self::SketchConicNormalAssumed => "sketch.conic-normal-assumed",
            Self::SketchNurbsNative => "sketch.nurbs-native",
            Self::SketchNativeConstraint => "sketch.native-constraint",
            Self::SketchConstraintBindingConflict => "sketch.constraint-binding-conflict",
            Self::SketchExternalReferenceUnresolved => "sketch.external-reference-unresolved",
            Self::SketchExternalCacheUnresolved => "sketch.external-cache-unresolved",
            Self::AppearanceTopologyColorCountMismatch => {
                "appearance.topology-color-count-mismatch"
            }
            Self::AppearanceStateNotTransferred => "appearance.state-not-transferred",
            Self::AppearancePrimitiveSizeNotTransferred => {
                "appearance.primitive-size-not-transferred"
            }
            Self::AppearanceMaterialImageNotTransferred => {
                "appearance.material-image-not-transferred"
            }
            Self::AppearanceLineStyleNotTransferred => "appearance.line-style-not-transferred",
            Self::AppearanceLinkOverrideNotTransferred => {
                "appearance.link-override-not-transferred"
            }
            Self::AppearanceTipFaceColorsAssumed => "appearance.tip-face-colors-assumed",
            Self::SourceDialectUnverified => "source.dialect-unverified",
            Self::SourceGuiSchemaUnverified => "source.gui-schema-unverified",
            Self::ElementMapMetadataUnresolved => "element-map.metadata-unresolved",
            Self::ElementMapStringReferenceDangling => "element-map.string-reference-dangling",
            Self::PcurveNotTransferred => "pcurve.not-transferred",
            Self::PcurveLocationAmbiguous => "pcurve.location-ambiguous",
            Self::TopologyLocationIdentityBounded => "topology.location-identity-bounded",
            Self::TopologyWireOwnershipRetained => "topology.wire-ownership-retained",
            Self::TopologyNonBoundaryIncidenceRetained => {
                "topology.non-boundary-incidence-retained"
            }
            Self::TopologyFreeVertexIncidenceRetained => "topology.free-vertex-incidence-retained",
            Self::TopologyFaceBoundaryUnstated => "topology.face-boundary-unstated",
            Self::TopologyFaceSurfaceUnstated => "topology.face-surface-unstated",
            Self::TopologyZeroAreaSeamFace => "topology.zero-area-seam-face",
            Self::TopologyRecordRepeated => "topology.record-repeated",
            Self::ProgramVersionNoncanonical => "metadata.program-version-noncanonical",
            Self::FileVersionNoncanonical => "metadata.file-version-noncanonical",
            Self::FileVersionUnverified => "metadata.file-version-unverified",
            Self::ContainerDirectoryRecovered => "container.directory-recovered",
            Self::ElementMapVersionUnresolved => "element-map.version-unresolved",
            Self::DesignComponentUnstated => "design.component-unstated",
            Self::DesignSketchSupportUnread => "design.sketch-support-unread",
            Self::DesignSketchSourceUnread => "design.sketch-source-unread",
            Self::DesignSketchOffsetUnstated => "design.sketch-offset-unstated",
            Self::DesignSketchOffsetUnbound => "design.sketch-offset-unbound",
            Self::DesignSketchEntityNative => "design.sketch-entity-native",
            Self::DesignSketchRelationNative => "design.sketch-relation-native",
            Self::DesignSketchLocusUnplaced => "design.sketch-locus-unplaced",
            Self::DesignSketchLocusAssumed => "design.sketch-locus-assumed",
            Self::DesignTextOutlineAsCurves => "design.text-outline-as-curves",
            Self::DesignTextOutlineUnstated => "design.text-outline-unstated",
            Self::DesignDraftOutlineAsCurves => "design.draft-outline-as-curves",
            Self::DesignDraftOutlineUnstated => "design.draft-outline-unstated",
            Self::ProcessOperandNotTransferred => "process.operand-not-transferred",
        }
    }

    /// The severity of this loss.
    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::MeshPlacementNotTransferred
            | Self::MeshPlacementBounded
            | Self::FeatureCyclicHistory
            | Self::FeatureNativeKindRetained
            | Self::FeatureRevolutionNotTransferred
            | Self::FeatureSheetMetalWallNotTransferred
            | Self::FeatureCloneNotTransferred
            | Self::FeatureSheetMetalCornerReliefNotTransferred
            | Self::FeatureSheetMetalFlatPatternNotTransferred
            | Self::FeatureRemovalWithoutBase
            | Self::FeaturePrimitivePlacementUnresolved
            | Self::SketchNativeGeometry
            | Self::SketchNurbsNative
            | Self::SketchNativeConstraint
            | Self::SketchConstraintBindingConflict
            | Self::PcurveLocationAmbiguous
            | Self::FeatureSheetMetalNotTransferred
            | Self::TopologyLocationIdentityBounded => Severity::Blocking,
            Self::WriterRecordOmitted
            | Self::WriterHistoryOmitted
            | Self::WriterIntervalAssumed
            | Self::WriterPlaneAssumed
            | Self::WriterLineLengthAssumed
            | Self::DrawingViewAxisNotTransferred
            | Self::TemplateNotTransferred
            | Self::ViewGeometryNotStored
            | Self::ViewGeometryNotTransferred
            | Self::DrawingStyleNotTransferred
            | Self::DrawingFactUnstated
            | Self::DrawingSheetNotTransferred
            | Self::DrawingTitleBlockNotTransferred
            | Self::DrawingCosmeticEdgeNotTransferred
            | Self::DrawingCosmeticVertexNotTransferred
            | Self::DrawingCenterLineNotTransferred
            | Self::DrawingGeometryFormatNotTransferred
            | Self::DrawingDimensionGeometryNotTransferred
            | Self::DrawingAnnotationPositionFrameAssumed
            | Self::SketchConicNormalAssumed
            | Self::SketchExternalCacheUnresolved
            | Self::SketchExternalReferenceUnresolved
            | Self::ParameterExpressionEmpty
            | Self::ParameterKindUnread
            | Self::ParameterIntegerAssumed
            | Self::ParameterValueNonFinite
            | Self::ParameterDependencyDropped
            | Self::ParameterStageNotTransferred
            | Self::ParameterConfigurationTableNotTransferred
            | Self::ParameterBindingUnheld
            | Self::ParameterExpressionDisagrees
            | Self::FeatureLinkPlacementUnresolved
            | Self::FeatureJointUnresolved
            | Self::FeatureJointDistanceUnresolved
            | Self::FeatureJointDistanceFormAssumed
            | Self::FeatureJointDistanceUnsatisfiable
            | Self::FeatureJointValueUnbound
            | Self::FeatureJointFlagUnread
            | Self::FeatureOperandNotTransferred
            | Self::FeatureAxisLineAssumed
            | Self::FeatureArrayCopiesUnstated
            | Self::FeatureArrayLayoutUnstated
            | Self::FeatureNativeValueOmitted
            | Self::FeatureOutputNotStated
            | Self::FeatureSheetMetalUnfoldDerived
            | Self::AssemblyPlacementAliasNoncanonical
            | Self::PersistencePayloadUnresolved
            | Self::PersistenceSideEntryUnresolved
            | Self::PersistenceCountNoncanonical
            | Self::PersistencePropertyRepeated
            | Self::AppearanceTopologyColorCountMismatch
            | Self::AppearancePrimitiveSizeNotTransferred
            | Self::AppearanceStateNotTransferred
            | Self::AppearanceMaterialImageNotTransferred
            | Self::AppearanceLineStyleNotTransferred
            | Self::AppearanceLinkOverrideNotTransferred
            | Self::AppearanceTipFaceColorsAssumed
            | Self::SourceDialectUnverified
            | Self::SourceGuiSchemaUnverified
            | Self::ElementMapMetadataUnresolved
            | Self::ElementMapStringReferenceDangling
            | Self::PcurveNotTransferred
            | Self::TopologyWireOwnershipRetained
            | Self::TopologyNonBoundaryIncidenceRetained
            | Self::TopologyFreeVertexIncidenceRetained
            | Self::TopologyFaceBoundaryUnstated
            | Self::TopologyFaceSurfaceUnstated
            | Self::TopologyZeroAreaSeamFace
            | Self::TopologyRecordRepeated
            | Self::ProgramVersionNoncanonical
            | Self::FileVersionNoncanonical
            | Self::FileVersionUnverified
            | Self::ContainerDirectoryRecovered
            | Self::ElementMapVersionUnresolved
            | Self::DesignComponentUnstated
            | Self::DesignSketchSupportUnread
            | Self::DesignSketchSourceUnread
            | Self::DesignSketchOffsetUnstated
            | Self::DesignSketchOffsetUnbound
            | Self::DesignSketchEntityNative
            | Self::DesignSketchRelationNative
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAssumed
            | Self::DesignTextOutlineAsCurves
            | Self::DesignTextOutlineUnstated
            | Self::DesignDraftOutlineAsCurves
            | Self::DesignDraftOutlineUnstated
            | Self::ProcessOperandNotTransferred => Severity::Warning,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        match self {
            Self::MeshPlacementNotTransferred | Self::MeshPlacementBounded => {
                LossTaxonomy::GeometryNotTransferred
            }
            Self::WriterPlaneAssumed => LossTaxonomy::CarrierAxisInferred,
            Self::WriterHistoryOmitted => LossTaxonomy::ParametricRecordOmitted,
            Self::WriterRecordOmitted
            | Self::WriterIntervalAssumed
            | Self::WriterLineLengthAssumed => LossTaxonomy::RecordNotTyped,
            Self::DrawingViewAxisNotTransferred
            | Self::TemplateNotTransferred
            | Self::ViewGeometryNotStored
            | Self::ViewGeometryNotTransferred
            | Self::DrawingStyleNotTransferred
            | Self::DrawingFactUnstated
            | Self::DrawingSheetNotTransferred
            | Self::DrawingTitleBlockNotTransferred
            | Self::DrawingCosmeticEdgeNotTransferred
            | Self::DrawingCosmeticVertexNotTransferred
            | Self::DrawingCenterLineNotTransferred
            | Self::DrawingGeometryFormatNotTransferred
            | Self::DrawingDimensionGeometryNotTransferred
            | Self::PersistencePayloadUnresolved
            | Self::PersistenceSideEntryUnresolved => LossTaxonomy::RecordNotTyped,
            Self::DrawingAnnotationPositionFrameAssumed | Self::AppearanceTipFaceColorsAssumed => {
                LossTaxonomy::DecodeDiagnostic
            }
            Self::FeatureCyclicHistory
            | Self::FeatureNativeKindRetained
            | Self::FeatureRevolutionNotTransferred
            | Self::FeatureSheetMetalWallNotTransferred
            | Self::FeatureCloneNotTransferred
            | Self::FeatureSheetMetalCornerReliefNotTransferred
            | Self::FeatureSheetMetalFlatPatternNotTransferred
            | Self::FeatureRemovalWithoutBase
            | Self::FeaturePrimitivePlacementUnresolved
            | Self::FeatureLinkPlacementUnresolved
            | Self::FeatureJointUnresolved
            | Self::FeatureJointDistanceUnresolved
            | Self::FeatureJointDistanceFormAssumed
            | Self::FeatureJointDistanceUnsatisfiable
            | Self::FeatureJointValueUnbound
            | Self::FeatureJointFlagUnread
            | Self::FeatureOperandNotTransferred
            | Self::FeatureAxisLineAssumed
            | Self::FeatureArrayCopiesUnstated
            | Self::FeatureArrayLayoutUnstated
            | Self::FeatureNativeValueOmitted
            | Self::FeatureSheetMetalNotTransferred
            | Self::FeatureSheetMetalUnfoldDerived
            | Self::FeatureOutputNotStated => LossTaxonomy::FeatureHistoryRetained,
            Self::SketchConicNormalAssumed
            | Self::SketchExternalCacheUnresolved
            | Self::SketchExternalReferenceUnresolved
            | Self::SketchNativeGeometry
            | Self::SketchNurbsNative
            | Self::SketchNativeConstraint
            | Self::SketchConstraintBindingConflict
            | Self::ParameterExpressionEmpty
            | Self::ParameterKindUnread
            | Self::ParameterIntegerAssumed
            | Self::ParameterValueNonFinite
            | Self::ParameterDependencyDropped
            | Self::ParameterStageNotTransferred
            | Self::ParameterConfigurationTableNotTransferred
            | Self::ParameterBindingUnheld
            | Self::ParameterExpressionDisagrees
            | Self::ElementMapMetadataUnresolved
            | Self::ElementMapStringReferenceDangling
            | Self::PcurveNotTransferred
            | Self::PcurveLocationAmbiguous
            | Self::TopologyLocationIdentityBounded
            | Self::TopologyWireOwnershipRetained
            | Self::TopologyNonBoundaryIncidenceRetained
            | Self::TopologyFreeVertexIncidenceRetained
            | Self::TopologyRecordRepeated => LossTaxonomy::RecordNotTyped,
            Self::TopologyFaceBoundaryUnstated | Self::TopologyFaceSurfaceUnstated => {
                LossTaxonomy::TopologyNotTransferred
            }
            Self::TopologyZeroAreaSeamFace => LossTaxonomy::DecodeDiagnostic,
            Self::AppearanceTopologyColorCountMismatch
            | Self::AppearancePrimitiveSizeNotTransferred
            | Self::AppearanceStateNotTransferred
            | Self::AppearanceMaterialImageNotTransferred
            | Self::AppearanceLineStyleNotTransferred
            | Self::AppearanceLinkOverrideNotTransferred => LossTaxonomy::MaterialNotTransferred,
            Self::PersistenceCountNoncanonical
            | Self::PersistencePropertyRepeated
            | Self::ProgramVersionNoncanonical
            | Self::FileVersionNoncanonical
            | Self::FileVersionUnverified
            | Self::ContainerDirectoryRecovered => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::ElementMapVersionUnresolved => LossTaxonomy::RecordNotTyped,
            Self::DesignComponentUnstated
            | Self::DesignSketchSupportUnread
            | Self::DesignSketchSourceUnread
            | Self::DesignSketchOffsetUnstated
            | Self::DesignSketchOffsetUnbound
            | Self::DesignSketchEntityNative
            | Self::DesignSketchRelationNative
            | Self::DesignSketchLocusUnplaced
            | Self::DesignSketchLocusAssumed
            | Self::DesignTextOutlineAsCurves
            | Self::DesignTextOutlineUnstated
            | Self::DesignDraftOutlineAsCurves
            | Self::DesignDraftOutlineUnstated => LossTaxonomy::FeatureHistoryRetained,
            Self::ProcessOperandNotTransferred => LossTaxonomy::RecordNotTyped,
            Self::AssemblyPlacementAliasNoncanonical => LossTaxonomy::NoncanonicalSourceSyntax,
            Self::SourceDialectUnverified => LossTaxonomy::SourceDialectUnverified,
            Self::SourceGuiSchemaUnverified => LossTaxonomy::SourceDialectUnverified,
        }
    }

    /// The strict floor `freecad_fcstd.md` §14 states: a persistence count
    /// or a root version attribute that breaks the `Document.xml` grammar, or
    /// a reference to a record that a table read in full lacks, which the
    /// decoder reads past, pins Warning.
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::PersistenceSideEntryUnresolved
            | Self::PersistenceCountNoncanonical
            | Self::ElementMapStringReferenceDangling
            | Self::ProgramVersionNoncanonical
            | Self::FileVersionNoncanonical
            | Self::ContainerDirectoryRecovered => Some(Severity::Warning),
            _ => None,
        }
    }

    /// Namespaced [`LossKind`] for this local code, classified by taxonomy.
    #[must_use]
    fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy())
            .with_strict_floor(self.strict_floor())
            .into()
    }

    /// Build a [`LossNote`] for this code with the given per-instance message.
    ///
    /// The structured code is `fcstd/<local>`. Severity comes from the local
    /// code.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

#[cfg(test)]
mod tests {
    use super::FreecadLossCode;

    /// Value-level golden: the stable string form of every code, pinned.
    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = FreecadLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "drawing.template-not-transferred",
                "writer.record-omitted",
                "writer.history-omitted",
                "writer.interval-assumed",
                "writer.plane-assumed",
                "writer.line-length-assumed",
                "drawing.view-axis-not-transferred",
                "drawing.view-geometry-not-stored",
                "drawing.view-geometry-not-transferred",
                "drawing.style-not-transferred",
                "drawing.fact-unstated",
                "drawing.sheet-not-transferred",
                "drawing.title-block-not-transferred",
                "drawing.cosmetic-edge-not-transferred",
                "drawing.cosmetic-vertex-not-transferred",
                "drawing.center-line-not-transferred",
                "drawing.geometry-format-not-transferred",
                "drawing.dimension-geometry-not-transferred",
                "drawing.annotation-position-frame-assumed",
                "geometry.mesh-placement-not-transferred",
                "geometry.mesh-placement-bounded",
                "metadata.persistence-payload-unresolved",
                "metadata.persistence-side-entry-unresolved",
                "metadata.persistence-count-noncanonical",
                "metadata.persistence-property-repeated",
                "feature.cyclic-history",
                "feature.native-kind-retained",
                "feature.operand-not-transferred",
                "feature.axis-line-assumed",
                "feature.array-copies-unstated",
                "feature.array-layout-unstated",
                "feature.native-value-omitted",
                "feature.sheet-metal-not-transferred",
                "feature.output-not-stated",
                "feature.revolution-not-transferred",
                "feature.sheet-metal-wall-not-transferred",
                "feature.clone-not-transferred",
                "feature.sheet-metal-corner-relief-not-transferred",
                "feature.sheet-metal-flat-pattern-not-transferred",
                "feature.sheet-metal-unfold-derived",
                "feature.removal-without-base",
                "feature.primitive-placement-unresolved",
                "feature.link-placement-unresolved",
                "feature.joint-unresolved",
                "feature.joint-distance-unresolved",
                "feature.joint-distance-form-assumed",
                "feature.joint-distance-unsatisfiable",
                "feature.joint-value-unbound",
                "feature.joint-flag-unread",
                "assembly.placement-alias-noncanonical",
                "parameter.expression-empty",
                "parameter.kind-unread",
                "parameter.integer-assumed",
                "parameter.value-non-finite",
                "parameter.dependency-dropped",
                "parameter.stage-not-transferred",
                "parameter.configuration-table-not-transferred",
                "parameter.binding-unheld",
                "parameter.expression-disagrees",
                "sketch.native-geometry",
                "sketch.nurbs-native",
                "sketch.conic-normal-assumed",
                "sketch.native-constraint",
                "sketch.constraint-binding-conflict",
                "sketch.external-reference-unresolved",
                "sketch.external-cache-unresolved",
                "appearance.topology-color-count-mismatch",
                "appearance.primitive-size-not-transferred",
                "appearance.state-not-transferred",
                "appearance.material-image-not-transferred",
                "appearance.line-style-not-transferred",
                "appearance.link-override-not-transferred",
                "appearance.tip-face-colors-assumed",
                "source.dialect-unverified",
                "source.gui-schema-unverified",
                "element-map.metadata-unresolved",
                "element-map.string-reference-dangling",
                "pcurve.not-transferred",
                "pcurve.location-ambiguous",
                "topology.location-identity-bounded",
                "topology.non-boundary-incidence-retained",
                "topology.free-vertex-incidence-retained",
                "topology.wire-ownership-retained",
                "topology.face-boundary-unstated",
                "topology.face-surface-unstated",
                "topology.zero-area-seam-face",
                "topology.record-repeated",
                "metadata.program-version-noncanonical",
                "metadata.file-version-noncanonical",
                "metadata.file-version-unverified",
                "container.directory-recovered",
                "element-map.version-unresolved",
                "design.sketch-support-unread",
                "design.component-unstated",
                "design.sketch-source-unread",
                "design.sketch-offset-unstated",
                "design.sketch-offset-unbound",
                "design.sketch-entity-native",
                "design.sketch-relation-native",
                "design.sketch-locus-unplaced",
                "design.sketch-locus-assumed",
                "design.text-outline-as-curves",
                "design.text-outline-unstated",
                "design.draft-outline-as-curves",
                "design.draft-outline-unstated",
                "process.operand-not-transferred",
            ]
        );
    }

    /// Codes are unique and use the stable `family.detail` kebab shape.
    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            FreecadLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    /// The note builder fixes severity from the codec-specific code.
    #[test]
    fn note_takes_severity_from_the_code() {
        for code in FreecadLossCode::ALL {
            let note = code.note("x");
            assert_eq!(note.severity, code.severity());
            assert_eq!(note.message, "x");
            assert!(note.provenance.is_none());
        }
    }

    /// The floor codes `freecad_fcstd.md` (Strict floors) lists pin
    /// Warning, and no other code pins a floor.
    #[test]
    fn strict_floors_are_the_listed_codes() {
        use cadmpeg_ir::report::Severity;
        let floored: Vec<_> = FreecadLossCode::ALL
            .iter()
            .filter_map(|code| code.kind().strict_floor().map(|floor| (code.code(), floor)))
            .collect();
        assert_eq!(
            floored,
            [
                (
                    "metadata.persistence-side-entry-unresolved",
                    Severity::Warning
                ),
                ("metadata.persistence-count-noncanonical", Severity::Warning),
                ("element-map.string-reference-dangling", Severity::Warning),
                ("metadata.program-version-noncanonical", Severity::Warning),
                ("metadata.file-version-noncanonical", Severity::Warning),
                ("container.directory-recovered", Severity::Warning),
            ]
        );
    }
}
