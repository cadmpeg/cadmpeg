// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for `.sldprt` decoding.
//!
//! Every fallback, approximation, and drop the decoder reports carries a
//! stable machine-readable code from [`SldprtLossCode`]. Codes are the gating
//! surface: harness oracles and downstream tooling key on them, never on the
//! human-readable message text, so a reworded message is not a contract change
//! and a new drop path without a code does not compile.
//!
//! [`SldprtLossCode::note`] is the single practical construction path for a
//! decode-time [`LossNote`] in this crate: it fixes the loss category and
//! severity from the code so the two cannot drift apart across sites, and it
//! leaves only the per-instance message to the caller.
//!
use std::collections::HashSet;
use std::fmt::Display;
use std::hash::Hash;

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::report::{
    loss::{LossKind, LossNote, NamespacedLossKind},
    Severity,
};

cadmpeg_ir::loss_codes! {
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum SldprtLossCode {
    MetadataPartRootUnsupported => ("metadata.part-root-unsupported", Warning, AttributesNotTransferred),
    CamMemberUnsupported => ("cam.member-unsupported", Warning, ProcessRecordOmitted),
    CamClassAnchorAssumed => ("cam.class-anchor-assumed", Warning, DecodeDiagnostic),
    CamStockValueUnsupported => ("cam.stock-value-unsupported", Warning, ProcessRecordOmitted),
    CamStockRecordUnread => ("cam.stock-record-unread", Warning, ProcessRecordOmitted),
    CamSetupFrameNative => ("cam.setup-frame-native", Warning, ProcessRecordOmitted),
    CamPostNative => ("cam.post-native", Warning, ProcessRecordOmitted),
    CamToolpathsNative => ("cam.toolpaths-native", Warning, ProcessRecordOmitted),
    CamOperationsNative => ("cam.operations-native", Warning, ProcessRecordOmitted),
    CamToolsNative => ("cam.tools-native", Warning, ProcessRecordOmitted),
    CamCribNative => ("cam.crib-native", Warning, ProcessRecordOmitted),
    CamStockSideOrderAssumed => ("cam.stock-side-order-assumed", Warning, DecodeDiagnostic),
    CamMachineSelectionAssumed => ("cam.machine-selection-assumed", Warning, DecodeDiagnostic),
    MetadataConfigurationManagerOpaque => ("metadata.configuration-manager-opaque", Warning, AttributesNotTransferred),
    MetadataDefaultCarrierUnsupported => ("metadata.default-carrier-unsupported", Warning, AttributesNotTransferred),
    MetadataDefaultOwnerAmbiguous => ("metadata.default-owner-ambiguous", Warning, AttributesNotTransferred),
    MetadataDefaultAliasAmbiguous => ("metadata.default-alias-ambiguous", Warning, AttributesNotTransferred),
    MetadataDefaultValueUnsupported => ("metadata.default-value-unsupported", Warning, AttributesNotTransferred),
    MetadataSummaryUnsupported => ("metadata.summary-unsupported", Warning, AttributesNotTransferred),
    MetadataMassPropertiesNotCompared => ("metadata.mass-properties-not-compared", Warning, AttributesNotTransferred),
    /// A stored preview image has a header that does not read.
    MetadataPreviewUnreadable => ("metadata.preview-unreadable", Warning, AttributesNotTransferred),
    /// A stored string holds a code unit that does not decode.
    MetadataTextReplaced => ("metadata.text-replaced", Warning, AttributesNotTransferred),
    MetadataConfigurationPropertyOwnerAmbiguous => ("metadata.configuration-property-owner-ambiguous", Warning, AttributesNotTransferred),
    MetadataConfigurationPropertyCarrierUnsupported => ("metadata.configuration-property-carrier-unsupported", Warning, AttributesNotTransferred),
    MetadataConfigurationPropertyAliasAmbiguous => ("metadata.configuration-property-alias-ambiguous", Warning, AttributesNotTransferred),
    MetadataConfigurationPropertyValueUnsupported => ("metadata.configuration-property-value-unsupported", Warning, AttributesNotTransferred),

    ConfigActiveIdentityUnresolved => ("config.active-identity-unresolved", Warning, FeatureHistoryRetained),
    ConfigActivePartitionMismatch => ("config.active-partition-mismatch", Warning, FeatureHistoryRetained),
    ConfigActivePartitionUnread => ("config.active-partition-unread", Warning, FeatureHistoryRetained),
    ConfigInferredWithoutNative => ("config.inferred-without-native", Warning, FeatureHistoryRetained),
    ConfigLaneIdentityUnresolved => ("config.lane-identity-unresolved", Warning, FeatureHistoryRetained),
    ConfigAmbiguousPartition => ("config.ambiguous-partition", Warning, FeatureHistoryRetained),
    ConfigAmbiguousNaming => ("config.ambiguous-naming", Warning, FeatureHistoryRetained),
    ConfigIncoherentBodyRefs => ("config.incoherent-body-refs", Warning, FeatureHistoryRetained),
    ConfigProjectionWorkCapped => ("config.projection-work-capped", Warning, FeatureHistoryRetained),
    ConfigStateUnstated => ("config.state-unstated", Warning, FeatureHistoryRetained),
    ConfigStateNotStored => ("config.state-not-stored", Warning, FeatureHistoryRetained),
    ConfigStatePresentationUnstated => ("config.state-presentation-unstated", Warning, FeatureHistoryRetained),
    ConfigStateImportedBodiesNotTransferred => ("config.state-imported-bodies-not-transferred", Warning, FeatureHistoryRetained),
    ParameterUnevaluated => ("parameter.unevaluated", Warning, FeatureHistoryRetained),
    ParameterAmbiguousIdentity => ("parameter.ambiguous-identity", Warning, FeatureHistoryRetained),
    PmiDimensionUnbound => ("pmi.dimension-unbound", Warning, FeatureHistoryRetained),
    PmiSemanticParseCapped => ("pmi.semantic-parse-capped", Warning, FeatureHistoryRetained),
    PmiSwiftAnnotationUnsupported => ("pmi.swift-annotation-unsupported", Warning, FeatureHistoryRetained),
    PmiSwiftFeatureWalkCapped => ("pmi.swift-feature-walk-capped", Warning, FeatureHistoryRetained),
    PmiSwiftImplicitNominalUnresolved => ("pmi.swift-implicit-nominal-unresolved", Warning, DecodeDiagnostic),
    PmiSwiftToleranceMagnitudeUnread => ("pmi.swift-tolerance-magnitude-unread", Warning, DecodeDiagnostic),
    PmiSwiftDatumSystemUnresolved => ("pmi.swift-datum-system-unresolved", Warning, DecodeDiagnostic),
    PmiSwiftReversedDeviationsAssumed => ("pmi.swift-reversed-deviations-assumed", Warning, DecodeDiagnostic),
    PmiSwiftPositionTargetUnresolved => ("pmi.swift-position-target-unresolved", Warning, DecodeDiagnostic),
    PmiSwiftSphericalDiameterTargetCountTextEqualRadiusAssumed => ("pmi.swift-spherical-diameter-count-text-equal-radius-assumed", Warning, DecodeDiagnostic),
    PmiSwiftSphericalDiameterTargetUnresolved => ("pmi.swift-spherical-diameter-target-unresolved", Warning, DecodeDiagnostic),
    PmiSwiftPresentationUnresolved => ("pmi.swift-presentation-unresolved", Warning, DecodeDiagnostic),
    PmiSwiftInternalFlatnessSymbolAssumed => ("pmi.swift-internal-flatness-symbol-assumed", Warning, DecodeDiagnostic),
    PmiSwiftPresentationUnframed => ("pmi.swift-presentation-unframed", Warning, DecodeDiagnostic),
    PmiSwiftFaceDocumentLayoutAssumed => ("pmi.swift-face-document-layout-assumed", Warning, DecodeDiagnostic),
    /// A SWIFT display selects faces through an in-place document whose tail length the file's `swVersion` does not establish.
    PmiSwiftFaceDocumentTailAssumed => ("pmi.swift-face-document-tail-assumed", Warning, DecodeDiagnostic),
    HistoryIncompleteReferences => ("history.incomplete-references", Warning, FeatureHistoryRetained),
    HistoryConstructionOrderAssumed => ("history.construction-order-assumed", Warning, FeatureHistoryRetained),
    HistorySourceIdTagScoped => ("history.source-id-tag-scoped", Warning, FeatureHistoryRetained),
    HistoryRollbackUnread => ("history.rollback-unread", Warning, FeatureHistoryRetained),
    HistoryStatesUnread => ("history.states-unread", Warning, FeatureHistoryRetained),
    HistoryRollbackMarkClassInferred => ("history.rollback-mark-class-inferred", Info, DecodeDiagnostic),
    HistoryApplicationNotTransferred => ("history.application-not-transferred", Warning, MetadataNotTransferred),
    HistoryApplicationNestingCut => ("history.application-nesting-cut", Warning, MetadataNotTransferred),
    HistoryXmlNormalised => ("history.xml-normalised", Info, MetadataNotTransferred),
    HistorySummaryIgnored => ("history.summary-ignored", Info, MetadataNotTransferred),
    SketchHandleUnresolved => ("sketch.handle-unresolved", Warning, FeatureHistoryRetained),
    SketchPlacementUnread => ("sketch.placement-unread", Warning, FeatureHistoryRetained),
    SketchLineDegenerate => ("sketch.line-degenerate", Warning, FeatureHistoryRetained),
    SketchArcDegenerate => ("sketch.arc-degenerate", Warning, FeatureHistoryRetained),
    SketchEdgeCurveUnplaced => ("sketch.edge-curve-unplaced", Warning, FeatureHistoryRetained),
    SketchArcRecordConflict => ("sketch.arc-record-conflict", Warning, FeatureHistoryRetained),
    SketchMarkerRecordUnread => ("sketch.marker-record-unread", Warning, FeatureHistoryRetained),
    SketchSecondReading => ("sketch.second-reading", Info, FeatureHistoryRetained),
    SketchMarkerReadingUnbound => ("sketch.marker-reading-unbound", Warning, FeatureHistoryRetained),
    SketchMarkerReadingDropped => ("sketch.marker-reading-dropped", Warning, FeatureHistoryRetained),
    SketchMarkerReadingUntested => ("sketch.marker-reading-untested", Warning, FeatureHistoryRetained),
    SketchTextDropped => ("sketch.text-dropped", Warning, FeatureHistoryRetained),
    /// A relation point marker whose record form reads a coordinate pair
    /// that holds a nonzero subnormal value gives no relation point.
    SketchPointCoordinatesSubnormal => ("sketch.point-coordinates-subnormal", Warning, FeatureHistoryRetained),
    SketchRelationPointPlaceUnsettled => ("sketch.relation-point-place-unsettled", Warning, FeatureHistoryRetained),
    /// A curve marker that a relation names gives no line: its record names no
    /// two end points, or neither the fitted transforms of the sketch nor its
    /// frame place them.
    SketchRelationLineUnplaced => ("sketch.relation-line-unplaced", Warning, FeatureHistoryRetained),
    /// A profile sketch lies on a plane the decoder assumes (open item
    /// DI-73): the plane that the preceding object's or the lane's plane
    /// reference names where neither its own object nor the plane object that
    /// its `sgSketch` plane pointer names gives one, the Top plane its
    /// feature-input reference names, the only frame of its legacy
    /// configuration lane, or the Front lane fallback frame (SF-01).
    SketchPlaneBindingAssumed => ("sketch.plane-binding-assumed", Warning, FeatureHistoryRetained),
    SketchReuseContoursAssumed => ("sketch.reuse-contours-assumed", Warning, FeatureHistoryRetained),
    SketchPointRecordIndexBasisAssumed => ("sketch.point-record-index-basis-assumed", Warning, FeatureHistoryRetained),
    SketchPointSolverWorkCapped => ("sketch.point-solver-work-capped", Warning, FeatureHistoryRetained),
    SketchArcRecordOffChord => ("sketch.arc-record-off-chord", Warning, FeatureHistoryRetained),
    SketchProfileRejected => ("sketch.profile-rejected", Warning, FeatureHistoryRetained),
    /// A closed compact line profile whose stored coordinates cross is kept as
    /// the record states it, in a sketch the document keeps (DI-112).
    SketchProfileCrossingKept => ("sketch.profile-crossing-kept", Warning, FeatureHistoryRetained),
    /// Sketch geometry uses the feature interval across a picture object (EV-165).
    SketchBitmapOwnershipAssumed => ("sketch.bitmap-ownership-assumed", Warning, FeatureHistoryRetained),
    SketchSplineRecordUnread => ("sketch.spline-record-unread", Warning, FeatureHistoryRetained),
    SketchSplineListClassAssumed => ("sketch.spline-list-class-assumed", Warning, FeatureHistoryRetained),
    SketchSplineValueAssumed => ("sketch.spline-value-assumed", Warning, FeatureHistoryRetained),
    /// A curve record of an `sgSketch` object that no sketch marker stands on
    /// and that writes no object and is no helper gives no sketch curve: its
    /// selector has bit 0 set (open item EV-27), its form does not read, or a
    /// point record it indexes gives no point of the sketch.
    SketchCurveRecordUnread => ("sketch.curve-record-unread", Warning, FeatureHistoryRetained),
    SketchRecordsUnread => ("sketch.records-unread", Warning, FeatureHistoryRetained),
    /// A curve record of a sketch's profile heads a word that no reader reads
    /// (`18 00`, `19 00` or `1b 00`): no curve list holds the record, so it is
    /// no helper either, and the curve it states joins no sketch curve (open
    /// item EV-16). The note names the lane, the words and the record offsets.
    SketchRecordHeadUnread => ("sketch.record-head-unread", Warning, FeatureHistoryRetained),
    SketchRelationUnprojected => ("sketch.relation-unprojected", Warning, FeatureHistoryRetained),
    SketchRelationMultiplyProjected => ("sketch.relation-multiply-projected", Warning, FeatureHistoryRetained),
    /// A sketch dimension of a compound-file lane that no relation-class
    /// declaration claims has an unknown relation class and forms no
    /// relation instance (open item EV-05).
    SketchDimensionClassUnknown => ("sketch.dimension-class-unknown", Warning, FeatureHistoryRetained),
    /// A sketch dimension of a compound-file lane whose relation-class token
    /// gives it the family and the two sketch points of a kept relation
    /// forms no second relation instance (open item EV-05).
    SketchDimensionRepeated => ("sketch.dimension-repeated", Info, FeatureHistoryRetained),
    /// A spatial sketch whose configuration lanes state different points, vertex
    /// lines, or framed curves leaves the disagreeing reading out.
    SketchSpatialLaneDisagreement => ("sketch.spatial-lane-disagreement", Info, FeatureHistoryRetained),
    FeatureNativeKindRetained => ("feature.native-kind-retained", Warning, FeatureHistoryRetained),
    FeatureSplitOperandsUnread => ("feature.split-operands-unread", Warning, FeatureHistoryRetained),
    FeatureSplitSurfacePrefixAssumed => ("feature.split-surface-prefix-assumed", Warning, FeatureHistoryRetained),
    FeatureSplitSurfacePrefixConflict => ("feature.split-surface-prefix-conflict", Warning, FeatureHistoryRetained),
    FeatureImportedHeadLayoutAssumed => ("feature.imported-head-layout-assumed", Warning, FeatureHistoryRetained),
    FeatureImportedTailUnread => ("feature.imported-tail-unread", Warning, FeatureHistoryRetained),
    FeatureImportedOptionsUnread => ("feature.imported-options-unread", Warning, FeatureHistoryRetained),
    FeatureImportedSurfaceAssumed => ("feature.imported-surface-assumed", Warning, FeatureHistoryRetained),
    FeatureMirroredPartLinkUnread => ("feature.mirrored-part-link-unread", Warning, FeatureHistoryRetained),
    FeatureSavedBodyLinkUnread => ("feature.saved-body-link-unread", Warning, FeatureHistoryRetained),
    FeatureInsertedPartLinkUnread => ("feature.inserted-part-link-unread", Warning, FeatureHistoryRetained),
    FeatureImportedHeadLaneDisagreement => ("feature.imported-head-lane-disagreement", Warning, FeatureHistoryRetained),
    FeatureAttributeNativeRetained => ("feature.attribute-native-retained", Warning, FeatureHistoryRetained),
    FeatureSketchPictureNativeRetained => ("feature.sketch-picture-native-retained", Warning, FeatureHistoryRetained),
    FeatureAnnotationsNativeRetained => ("feature.annotations-native-retained", Warning, FeatureHistoryRetained),
    FeatureWeldmentNativeRetained => ("feature.weldment-native-retained", Warning, FeatureHistoryRetained),
    FeatureCoincidentNativeRetained => ("feature.coincident-native-retained", Warning, FeatureHistoryRetained),
    FeatureImportedSurfaceNativeRetained => ("feature.imported-surface-native-retained", Warning, FeatureHistoryRetained),
    FeatureWrapScalarRetained => ("feature.wrap-scalar-retained", Warning, FeatureHistoryRetained),
    FeatureWrapInputsUnread => ("feature.wrap-inputs-unread", Warning, FeatureHistoryRetained),
    FeatureNetBlendInputsUnresolved => ("feature.net-blend-inputs-unresolved", Warning, FeatureHistoryRetained),
    FeatureClasslessRoleUnresolved => ("feature.classless-role-unresolved", Warning, FeatureHistoryRetained),
    FeatureSceneRoleAssumed => ("feature.scene-role-assumed", Warning, FeatureHistoryRetained),
    /// A record takes its native class from other records of its kind or from
    /// the form of its dimensions.
    FeatureClassAssumed => ("feature.class-assumed", Warning, FeatureHistoryRetained),
    SplitBodyOperandsUnread => ("feature.split-body-operands-unread", Warning, FeatureHistoryRetained),
    SplitBodyHeadUnread => ("feature.split-body-head-unread", Warning, FeatureHistoryRetained),
    SplitBodyHeadInferred => ("feature.split-body-head-inferred", Warning, FeatureHistoryRetained),
    SplitBodyDocumentsInferred => ("feature.split-body-documents-inferred", Warning, FeatureHistoryRetained),
    SplitBodySourceValueKept => ("feature.split-body-source-value-kept", Warning, FeatureHistoryRetained),
    FeatureThinRevolveRetained => ("feature.thin-revolve-retained", Warning, FeatureHistoryRetained),
    FeatureThinCornerRadiusRetained => ("feature.thin-corner-radius-retained", Warning, FeatureHistoryRetained),
    FeatureInputObjectUnbound => ("feature.input-object-unbound", Warning, FeatureHistoryRetained),
    FeatureInputSolidBodyRetained => ("feature.input-solid-body-retained", Warning, FeatureHistoryRetained),
    /// A support-face sheet transmit whose faces lie on no plane of a sketch of
    /// the part remains in its native feature-input section (open item DI-129).
    FeatureInputSupportFaceRetained => ("feature.input-support-face-retained", Warning, FeatureHistoryRetained),
    FeatureInputArchiveWalkStopped => ("feature.input-archive-walk-stopped", Warning, FeatureHistoryRetained),
    /// The archive walk reads a length, angle, scaler or integer parameter
    /// that the scan of the named scalars does not take.
    FeatureInputParameterWithoutScalar => ("feature.input-parameter-without-scalar", Warning, FeatureHistoryRetained),
    /// The archive walk reads a parameter that belongs to no feature: the
    /// unnamed second size of a circle that another dimension of its sketch
    /// sizes.
    FeatureInputParameterUnowned => ("feature.input-parameter-unowned", Info, DecodeDiagnostic),
    FeatureInputClassMapUnreconciled => ("feature.input-class-map-unreconciled", Warning, FeatureHistoryRetained),
    FeatureInputMapCountUnstated => ("feature.input-map-count-unstated", Warning, FeatureHistoryRetained),
    /// The file states no `swVersion` that selects the object layouts of a
    /// configuration's `ResolvedFeatures` stream, so the archive walk of the
    /// lane does not run.
    FeatureInputArchiveVersionUnstated => ("feature.input-archive-version-unstated", Warning, FeatureHistoryRetained),
    FeatureBoundingBoxBodyListNative => ("feature.bounding-box-body-list-native", Warning, FeatureHistoryRetained),
    /// A bend table that gives a flange its bend radius stays in the native stream: its axes, its
    /// values and the path of its file.
    FeatureBendTableNative => ("feature.bend-table-native", Warning, FeatureHistoryRetained),
    /// A variable-pitch range table on a helix stays in the native stream.
    FeatureHelixRangeTableNative => ("feature.helix-range-table-native", Warning, FeatureHistoryRetained),
    /// A detail cabinet's tail holds a count of display identifiers and two
    /// reals of unread meaning (EV-105).
    FeatureDetailCabinetTailUnresolved => ("feature.detail-cabinet-tail-unresolved", Warning, FeatureHistoryRetained),
    FeatureScaleBodiesUnread => ("feature.scale-bodies-unread", Warning, FeatureHistoryRetained),
    FeatureScaleBodiesAssumed => ("feature.scale-bodies-assumed", Warning, FeatureHistoryRetained),
    FeatureScaleNameDuplicate => ("feature.scale-name-duplicate", Warning, FeatureHistoryRetained),
    FeatureScaleTagAssumed => ("feature.scale-tag-assumed", Warning, FeatureHistoryRetained),
    FeatureScaleIntervalAmbiguous => ("feature.scale-interval-ambiguous", Warning, FeatureHistoryRetained),
    FeatureScaleConfigUnread => ("feature.scale-config-unread", Warning, FeatureHistoryRetained),
    FeatureArchiveLayoutAssumed => ("feature.archive-layout-assumed", Warning, FeatureHistoryRetained),
    FeatureBlendEdgeGeneratorUnstated => ("feature.blend-edge-generator-unstated", Warning, FeatureHistoryRetained),
    FeatureSurfaceClassCellAssumed => ("feature.surface-class-cell-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepPathRetained => ("feature.sweep-path-retained", Warning, FeatureHistoryRetained),
    FeatureSweepPathContactAssumed => ("feature.sweep-path-contact-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepOptionsRetained => ("feature.sweep-options-retained", Warning, FeatureHistoryRetained),
    FeatureSweepPathRosterAssumed => ("feature.sweep-path-roster-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepPathHeaderAssumed => ("feature.sweep-path-header-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepPathOrientationAssumed => ("feature.sweep-path-orientation-assumed", Warning, FeatureHistoryRetained),
    /// The path of a sweep is the one of two chains of its sketch that ends on the section plane.
    FeatureSweepPathPieceAssumed => ("feature.sweep-path-piece-assumed", Warning, FeatureHistoryRetained),
    /// A sweep path in a spatial sketch reads the endpoint indices of a curve
    /// record of a curve list as point-record positions, the basis that the
    /// curve lists of a planar sketch establish. No stored result tests that
    /// basis in a spatial sketch (open item EV-27).
    FeatureSweepPathPointBasisAssumed => ("feature.sweep-path-point-basis-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepMergeAssumed => ("feature.sweep-merge-assumed", Warning, FeatureHistoryRetained),
    /// A sweep cross-section comes from the source ID of a section component
    /// source record whose reference word at source +24 holds a feature
    /// identifier, not zero and not `ff ff ff ff` (open item DI-127).
    FeatureSweepSectionSourceAssumed => ("feature.sweep-section-source-assumed", Warning, FeatureHistoryRetained),
    FeatureSweepSectionDeclarationPreferred => ("feature.sweep-section-declaration-preferred", Warning, FeatureHistoryRetained),
    FeatureDraftAddressedRolesAssumed => ("feature.draft-addressed-roles-assumed", Warning, FeatureHistoryRetained),
    FeatureLoftSectionsUnresolved => ("feature.loft-sections-unresolved", Warning, FeatureHistoryRetained),
    FeatureLoftSectionOrderAssumed => ("feature.loft-section-order-assumed", Warning, FeatureHistoryRetained),
    FeatureComponentSourceFormAssumed => ("feature.component-source-form-assumed", Warning, FeatureHistoryRetained),
    FeatureChamferDistanceOrderAssumed => ("feature.chamfer-distance-order-assumed", Warning, FeatureHistoryRetained),
    FeatureChamferReferenceAssumed => ("feature.chamfer-reference-assumed", Warning, FeatureHistoryRetained),
    /// A chamfer whose one edge vector outside its mark records repeats a
    /// reference of the records takes the edge references of the records as
    /// its edges; those references also name edges that it does not blend
    /// (open item DI-132).
    FeatureChamferRecordEdgesAssumed => ("feature.chamfer-record-edges-assumed", Warning, FeatureHistoryRetained),
    /// A chamfer the archive walk stopped inside, after a fillet of
    /// `swVersion` 6000 to 9000, keeps the edge vectors inside its mark
    /// records as operands.
    FeatureChamferStoppedOperandsKept => ("feature.chamfer-stopped-operands-kept", Warning, FeatureHistoryRetained),
    FeatureChamferSurfaceIdentityAssumed => ("feature.chamfer-surface-identity-assumed", Warning, FeatureHistoryRetained),
    FeatureLoftGuidesUnresolved => ("feature.loft-guides-unresolved", Warning, FeatureHistoryRetained),
    FeatureLoftGuideProfileAssumed => ("feature.loft-guide-profile-assumed", Warning, FeatureHistoryRetained),
    FeatureExtrudeReversalContradicted => ("feature.extrude-reversal-contradicted", Warning, FeatureHistoryRetained),
    FeatureExtrudeReversalAssumed => ("feature.extrude-reversal-assumed", Warning, FeatureHistoryRetained),
    FeatureExtrudeCutAssumed => ("feature.extrude-cut-assumed", Warning, FeatureHistoryRetained),
    FeatureOffsetPlaneSideAssumed => ("feature.offset-plane-side-assumed", Warning, FeatureHistoryRetained),
    FeatureStreamReadingAssumed => ("feature.stream-reading-assumed", Warning, FeatureHistoryRetained),
    FeaturePlaneDataMatrixFormAssumed => ("feature.plane-data-matrix-form-assumed", Warning, FeatureHistoryRetained),
    FeatureOffsetPlaneFrameConflict => ("feature.offset-plane-frame-conflict", Warning, FeatureHistoryRetained),
    FeatureOffsetPlaneDistanceDisplayed => ("feature.offset-plane-distance-displayed", Warning, FeatureHistoryRetained),
    /// A revolution keeps a stored axis that lies outside the plane the
    /// decoder binds its profile sketch to (DI-85).
    FeatureRevolveAxisOffProfilePlane => ("feature.revolve-axis-off-profile-plane", Warning, FeatureHistoryRetained),
    /// A revolution reads its axis from the tail of an `moLineRef_w` record
    /// whose words before the scalar record are not read, or keeps no axis
    /// from such records (DI-86).
    FeatureRevolveAxisRecordPrefixUnread => ("feature.revolve-axis-record-prefix-unread", Warning, FeatureHistoryRetained),
    FeatureEdgeTerminalUnresolved => ("feature.edge-terminal-unresolved", Warning, FeatureHistoryRetained),
    FeatureSelectionDropped => ("feature.selection-dropped", Warning, FeatureHistoryRetained),
    FeatureBodyPathAmbiguous => ("feature.body-path-ambiguous", Warning, FeatureHistoryRetained),
    GeometryFaceSupportSurfaceUntyped => ("geometry.face-support-surface-untyped", Warning, GeometryNotTransferred),
    SurfaceTorusSheetUnresolved => ("surface.torus-sheet-unresolved", Warning, GeometryNotTransferred),
    SurfaceTorusSheetAssumed => ("surface.torus-sheet-assumed", Warning, DecodeDiagnostic),
    GeometryBlendCacheUnsolved => ("geometry.blend-cache-unsolved", Warning, DecodeDiagnostic),
    GeometryEdgeSupportCurveUntyped => ("geometry.edge-support-curve-untyped", Warning, GeometryNotTransferred),
    GeometryChartSeamCrossingAssumed => ("geometry.chart-seam-crossing-assumed", Warning, GeometryNotTransferred),
    GeometryTolerantEdgeCurveUnread => ("geometry.tolerant-edge-curve-unread", Warning, GeometryNotTransferred),
    GeometryPointRecordAmbiguous => ("geometry.point-record-ambiguous", Warning, GeometryNotTransferred),
    GeometryCurveMarkerConflict => ("geometry.curve-marker-conflict", Warning, GeometryNotTransferred),
    GeometryPcurveAmbiguous => ("geometry.pcurve-ambiguous", Warning, PcurveOmitted),
    GeometrySurfaceSolverWorkCapped => ("geometry.surface-solver-work-capped", Warning, PcurveOmitted),
    GeometrySplineLanesUnpaired => ("geometry.spline-lanes-unpaired", Warning, GeometryNotTransferred),
    GeometryFamilyNotTransferred => ("geometry.family-not-transferred", Warning, GeometryNotTransferred),
    GeometryCarrierNotTransferred => ("geometry.carrier-not-transferred", Warning, GeometryNotTransferred),
    GeometryCarrierAssumed => ("geometry.carrier-assumed", Warning, GeometryNotTransferred),
    GeometryPcurveNotTransferred => ("geometry.pcurve-not-transferred", Warning, GeometryNotTransferred),
    GeometryCompletionBudgetExhausted => ("geometry.completion-budget-exhausted", Warning, GeometryNotTransferred),
    KernelSchemaBaseUnestablished => ("kernel.schema-base-unestablished", Warning, GeometryNotTransferred),
    TopologyEdgeIntervalReanchored => ("topology.edge-interval-reanchored", Warning, GeometryNotTransferred),
    TopologyEdgeIntervalOffChart => ("topology.edge-interval-off-chart", Warning, GeometryNotTransferred),
    TopologyEdgeIntervalDropped => ("topology.edge-interval-dropped", Warning, GeometryNotTransferred),
    TopologyEdgeIntervalCurveAbsent => ("topology.edge-interval-curve-absent", Warning, GeometryNotTransferred),
    TopologyEdgeIntervalUnresolved => ("topology.edge-interval-unresolved", Warning, GeometryNotTransferred),
    TopologyRingEdgeStartConflict => ("topology.ring-edge-start-conflict", Warning, GeometryNotTransferred),
    TopologyPcurveIntervalDropped => ("topology.pcurve-interval-dropped", Warning, GeometryNotTransferred),
    /// A neutral carrier uses an approximate intersection or fitted cache
    /// coarser than the linear resolution (`sldprt.md` §7).
    GeometryCarrierApproximated => ("geometry.carrier-approximated", Warning, ProceduralReduced),
    GeometryIntersectionTerminatorAbsent => ("geometry.intersection-terminator-absent", Warning, ProceduralReduced),
    MetadataAttributeUnresolved => ("metadata.attribute-unresolved", Warning, AttributesNotTransferred),
    HeaderControlsOmitted => ("metadata.header-controls-omitted", Warning, MetadataNotTransferred),
    AppearanceFaceColorUnresolved => ("appearance.face-color-unresolved", Warning, MaterialNotTransferred),
    AppearanceAssignmentUnresolved => ("appearance.assignment-unresolved", Warning, MaterialNotTransferred),
    NativeAppearanceScopeUnresolved => ("appearance.native-scope-unresolved", Warning, MaterialNotTransferred),
    AppearanceFaceTargetAssumed => ("appearance.face-target-assumed", Warning, MaterialNotTransferred),
    AppearanceDisplayStateAssumed => ("appearance.display-state-assumed", Warning, MaterialNotTransferred),
    AppearanceTextureNotTransferred => ("appearance.texture-not-transferred", Warning, MaterialNotTransferred),
    TessellationFaceOwnershipUnresolved => ("tessellation.face-ownership-unresolved", Warning, ReferenceGraphNotClosed),
    TessellationOwnerWorkCapped => ("tessellation.owner-work-capped", Warning, ReferenceGraphNotClosed),
    TessellationReusedTagAmbiguous => ("tessellation.reused-tag-ambiguous", Warning, ReferenceGraphNotClosed),
    TessellationDisplayWithoutGeometry => ("tessellation.display-without-geometry", Warning, ReferenceGraphNotClosed),
    TopologyBodyHierarchyDerived => ("topology.body-hierarchy-derived", Warning, TopologyGaugeSubstituted),
    TopologyLoopChainCut => ("topology.loop-chain-cut", Warning, TopologyNotTransferred),
    TopologyOwnershipWithheld => ("topology.ownership-withheld", Warning, TopologyNotTransferred),
    TopologyFacesNotEmitted => ("topology.faces-not-emitted", Error, TopologyNotTransferred),
    TopologyFaceSenseInvalid => ("topology.face-sense-invalid", Warning, DecodeDiagnostic),
    TopologyShellRoleUnstated => ("topology.shell-role-unstated", Warning, TopologyNotTransferred),
    TopologyShellEdgeUnpaired => ("topology.shell-edge-unpaired", Warning, ReferenceGraphNotClosed),
    TopologyFinRecordAmbiguous => ("topology.fin-record-ambiguous", Warning, TopologyNotTransferred),
    TopologyFinPartnerUnresolved => ("topology.fin-partner-unresolved", Warning, TopologyNotTransferred),
    TopologyFinLinkUnpairedAssumed => ("topology.fin-link-unpaired-assumed", Warning, TopologyGaugeSubstituted),
    TopologyLoopRecordAmbiguous => ("topology.loop-record-ambiguous", Warning, TopologyNotTransferred),
    TopologyVertexRecordUnresolved => ("topology.vertex-record-unresolved", Warning, TopologyNotTransferred),
    TopologyNotTransferred => ("topology.not-transferred", Warning, TopologyNotTransferred),
    TopologyFinPcurveIncidenceAssumed => ("topology.fin-pcurve-incidence-assumed", Warning, TopologyNotTransferred),
    TopologyPcurveCarrierOffSurface => ("topology.pcurve-carrier-off-surface", Warning, PcurveOmitted),
    GeometryParasolidNotTransferred => ("geometry.parasolid-not-transferred", Blocking, GeometryNotTransferred),
    GeometryMeshBodyNotTransferred => ("geometry.mesh-body-not-transferred", Error, GeometryNotTransferred),
    GeometryImportedBodiesNotTransferred => ("geometry.imported-bodies-not-transferred", Error, GeometryNotTransferred),
    /// Stored face-bearing BODY identities have no transferred body.
    GeometryBodiesNotTransferred => ("geometry.bodies-not-transferred", Error, GeometryNotTransferred),
    /// The active configuration's body section reads to its end and holds no
    /// body (`sldprt.md` §3.3).
    GeometryNoBodyStated => ("geometry.no-body-stated", Info, DecodeDiagnostic),
    /// A body's stored `res_linear` states no linear precision
    /// (`parasolid.md` §4).
    BodyResolutionInvalid => ("body.resolution-invalid", Warning, SourceTopologyInvalid),
    /// A body whose BODY node does not read states no `res_linear`, and the
    /// part tolerance does not count it (`parasolid.md` §4).
    BodyResolutionUnread => ("body.resolution-unread", Warning, DecodeDiagnostic),
    TopologyGraphNotTransferred => ("topology.graph-not-transferred", Blocking, TopologyNotTransferred),
    MaterialMetadataNotTransferred => ("material.metadata-not-transferred", Warning, MaterialNotTransferred),
    ContainerNoParasolidStream => ("container.no-parasolid-stream", Error, MissingGeometryStream),
    /// The legacy Parasolid zlib probe stopped at its work limit in a section.
    ContainerParasolidProbeCapped => ("container.parasolid-probe-capped", Warning, GeometryNotTransferred),
    ContainerNoncanonical => ("container.noncanonical", Warning, DecodeDiagnostic),
    /// The u32 count before the implode member of a configuration body
    /// stream differs from the length the member explodes to (spec §1).
    ContainerBodyCountMismatch => ("container.body-count-mismatch", Warning, DecodeDiagnostic),
    /// A UTF-16LE XML section had an odd trailing byte or unpaired surrogate;
    /// damaged units were replaced with U+FFFD and any trailing byte ignored.
    ContainerXmlUtf16Damaged => ("container.xml-encoding-damaged", Warning, DecodeDiagnostic),
    SourcePreservedImageUnavailable => ("source.preserved-image-unavailable", Blocking, PreservedSourceUnavailable),
    SourceDialectUnverified => ("source.dialect-unverified", Warning, SourceDialectUnverified),
    KernelDialectUnverified => ("source.kernel-dialect-unverified", Warning, SourceDialectUnverified),
    KernelSchemaFieldsAssumed => ("source.kernel-schema-fields-assumed", Warning, SourceDialectUnverified),
    DialectLayerCollision => ("source.dialect-layer-collision", Warning, DecodeDiagnostic),
    WriterShellWireTopologyOmitted => ("writer.shell-wire-topology-omitted", Warning, TopologyNotTransferred),
    WriterCoedgePcurveUsesOmitted => ("writer.coedge-pcurve-uses-omitted", Warning, TopologyNotTransferred),
    WriterSphereSeamCurvesOmitted => ("writer.sphere-seam-curves-omitted", Warning, GeometryNotTransferred),
    WriterAppearanceBindingsOmitted => ("writer.appearance-bindings-omitted", Warning, AppearanceReduced),
    WriterAttributesOmitted => ("writer.attributes-omitted", Warning, AttributesNotTransferred),
    WriterUnboundAppearancesOmitted => ("writer.unbound-appearances-omitted", Warning, AppearanceReduced),
    WriterMaterialsOmitted => ("writer.materials-omitted", Warning, MaterialNotTransferred),
    WriterTessellationMetadataOmitted => ("writer.tessellation-metadata-omitted", Warning, AttributesNotTransferred),
    WriterPmiMeshOmitted => ("writer.pmi-mesh-omitted", Warning, TessellationOmitted),
    WriterNativeEnvelopeAuxiliaryOmitted => ("writer.native-envelope-auxiliary-omitted", Warning, MetadataNotTransferred),
    WriterUnitsMemberGenerated => ("writer.units-member-generated", Warning, MetadataNotTransferred),
    /// Export writes as zero bytes the native skeleton's byte runs whose fields `sldprt.md`
    /// does not lay out.
    WriterNativeSkeletonUnlaidRuns => ("writer.native-skeleton-unlaid-runs", Warning, MetadataNotTransferred),
    WriterNativeSkeletonOmitted => ("writer.native-skeleton-omitted", Warning, MetadataNotTransferred),
    WriterNativeStreamsOmitted => ("writer.native-streams-omitted", Warning, MetadataNotTransferred),
    WriterNativeBodyIdentityOmitted => ("writer.native-body-identity-omitted", Warning, ParametricRecordOmitted),
    WriterProducerAttributesOmitted => ("writer.producer-attributes-omitted", Warning, ParametricRecordOmitted),
    WriterNativeSketchOriginRelationAdded => ("writer.native-sketch-origin-relation-added", Warning, ParametricRecordOmitted),
    WriterConfigurationIdentityAssigned => ("writer.configuration-identity-assigned", Warning, MetadataNotTransferred),
    WriterBodiesOmitted => ("writer.bodies-omitted", Warning, GeometryNotTransferred),
    WriterFacesOmitted => ("writer.faces-omitted", Warning, GeometryNotTransferred),
    WriterEdgeCurvesOmitted => ("writer.edge-curves-omitted", Warning, GeometryNotTransferred),
    WriterEdgeCurvesFitted => ("writer.edge-curves-fitted", Warning, GeometryNotTransferred),
    WriterFaceNamesOmitted => ("writer.face-names-omitted", Warning, AttributesNotTransferred),
    WriterBodyNamesOmitted => ("writer.body-names-omitted", Warning, AttributesNotTransferred),
    WriterAppearanceFieldsOmitted => ("writer.appearance-fields-omitted", Warning, AppearanceReduced),
    WriterSubdOmitted => ("writer.subd-omitted", Warning, SubdOmitted),
    WriterActiveConfigurationAssumed => ("writer.active-configuration-assumed", Warning, MetadataNotTransferred),
    WriterFeaturesOmitted => ("writer.features-omitted", Warning, ParametricRecordOmitted),
    WriterDesignRecordsOmitted => ("writer.design-records-omitted", Warning, ParametricRecordOmitted),
    WriterSketchConstraintsOmitted => ("writer.sketch-constraints-omitted", Warning, ParametricRecordOmitted),
    WriterEdgeRangesOmitted => ("writer.edge-ranges-omitted", Warning, GeometryNotTransferred),
    WriterPmiOmitted => ("writer.pmi-omitted", Warning, PmiOmitted),
    WriterCacheTolerancesOmitted => ("writer.cache-tolerances-omitted", Warning, ProceduralReduced),
    WriterFaceLoopsUnchained => ("writer.face-loops-unchained", Warning, TopologyNotTransferred),
    WriterFeatureFieldsOmitted => ("writer.feature-fields-omitted", Warning, ParametricRecordOmitted),
    WriterKeywordsCharactersReplaced => ("writer.keywords-characters-replaced", Warning, AttributesNotTransferred),
    WriterKeywordsTextTrimmed => ("writer.keywords-text-trimmed", Warning, AttributesNotTransferred),
    WriterHistoryNameNotWritten => ("writer.history-name-not-written", Warning, MetadataNotTransferred),
    WriterHistoryRegenerationRefused => ("writer.history-regeneration-refused", Error, MetadataNotTransferred),
    WriterExtrudeReversalConfigurationCleared => ("writer.extrude-reversal-configuration-cleared", Warning, FeatureHistoryRetained),
    SourcePropertyKeyBlank => ("source.property-key-blank", Warning, AttributesNotTransferred),
    SourcePropertyKeyDuplicate => ("source.property-key-duplicate", Warning, AttributesNotTransferred),
    AssemblyStructureNotTransferred => ("assembly.structure-not-transferred", Blocking, AssemblyPlacementsNotTransferred),
    AssemblyMatesNotTransferred => ("assembly.mates-not-transferred", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMateUnread => ("assembly.mate-unread", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMateFlipAssumed => ("assembly.mate-flip-assumed", Warning, AssemblyPlacementsNotTransferred),
    AssemblyJointFacesUnresolved => ("assembly.joint-faces-unresolved", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMateConnectorUnresolved => ("assembly.mate-connector-unresolved", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMateReadingAssumed => ("assembly.mate-reading-assumed", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMateLimitsUnread => ("assembly.mate-limits-unread", Warning, AssemblyPlacementsNotTransferred),
    AssemblyMateValueUnread => ("assembly.mate-value-unread", Warning, AssemblyPlacementsNotTransferred),
    AssemblyComponentsExternal => ("assembly.components-external", Info, AssemblyComponentsExternal),
    AssemblyVirtualComponentsNotTransferred => ("assembly.virtual-components-not-transferred", Warning, AssemblyComponentsExternal),
    /// The bodies of a component after the cuts of the assembly are stored in
    /// a section that is not joined to one placed component.
    AssemblyCutComponentsNotPlaced => ("assembly.cut-components-not-placed", Warning, AssemblyComponentsExternal),
    AssemblyPlacementUnresolved => ("assembly.placement-unresolved", Error, AssemblyPlacementsNotTransferred),
    AssemblyComponentStateUnread => ("assembly.component-state-unread", Warning, AssemblyPlacementsNotTransferred),
    AssemblyComponentDocumentUnread => ("assembly.component-document-unread", Error, AssemblyPlacementsNotTransferred),
    AssemblyComponentBomUnread => ("assembly.component-bom-unread", Warning, AssemblyPlacementsNotTransferred),
    AssemblyConfigurationsNotTransferred => ("assembly.configurations-not-transferred", Info, AssemblyPlacementsNotTransferred),
    AssemblyFlexiblePlacementsNotTransferred => ("assembly.flexible-placements-not-transferred", Warning, AssemblyPlacementsNotTransferred),
    /// The assembly gives a flexible part a shape of its own, which is not
    /// transferred; the occurrence keeps the shape of the part document.
    AssemblyFlexiblePartShapeNotTransferred => ("assembly.flexible-part-shape-not-transferred", Error, AssemblyPlacementsNotTransferred),
    /// A component shows the solids that the assembly changed, and an unchanged
    /// solid or a surface body of its part is not stated for it.
    AssemblyComponentSurfaceBodiesUnstated => ("assembly.component-surface-bodies-unstated", Warning, GeometryNotTransferred),
    /// The assembly hides or shows a component inside a sub-assembly, and the
    /// record of that choice is not resolved.
    AssemblyNestedVisibilityNotTransferred => ("assembly.nested-visibility-not-transferred", Warning, AssemblyPlacementsNotTransferred),
    AssemblyEmbeddedDocumentsNotTransferred => ("assembly.embedded-documents-not-transferred", Warning, AssemblyComponentsExternal),
    AssemblyMirrorNotTyped => ("assembly.mirror-not-typed", Warning, RecordNotTyped),
    AssemblyDocumentLinkNative => ("assembly.document-link-native", Info, AssemblyComponentsExternal),
    AssemblyDocumentLinkUnread => ("assembly.document-link-unread", Warning, AssemblyComponentsExternal),
    DesignFeatureUnresolved => ("design.feature-unresolved", Warning, RecordNotTyped),
    DesignNativeValueOmitted => ("design.native-value-omitted", Warning, ParametricRecordOmitted),
    DesignFlatPatternFixedUnread => ("design.flat-pattern-fixed-unread", Info, ParametricRecordOmitted),
    /// An object of a flat pattern names two faces, and the first is taken as the fixed one.
    DesignFlatPatternFixedAssumed => ("design.flat-pattern-fixed-assumed", Info, ParametricRecordOmitted),
    DesignSheetAllowanceUnread => ("design.sheet-allowance-unread", Info, ParametricRecordOmitted),
    DesignSheetTemplateFieldsUnread => ("design.sheet-template-fields-unread", Info, ParametricRecordOmitted),
    DesignSheetWallUnread => ("design.sheet-wall-unread", Info, ParametricRecordOmitted),
    /// A sheet-metal base flange is typed from its side word alone: its first
    /// tail flag word is unread (EV-23).
    DesignSheetWallFirstFlagUnread => ("design.sheet-wall-first-flag-unread", Info, ParametricRecordOmitted),
    /// A base flange without a template before it is taken as a wall of the existing sheet.
    DesignSheetWallAttachmentAssumed => ("design.sheet-wall-attachment-assumed", Info, ParametricRecordOmitted),
    /// A base flange picks its whole sketch, which is not compared to the stored profile loops.
    DesignSheetWallProfileUnchecked => ("design.sheet-wall-profile-unchecked", Info, ParametricRecordOmitted),
    DesignSheetFlangeUnread => ("design.sheet-flange-unread", Info, ParametricRecordOmitted),
    DesignSheetFlangeReliefUnread => ("design.sheet-flange-relief-unread", Info, ParametricRecordOmitted),
    /// A flange over a part of its edge states the two setbacks of its bend
    /// faces from the ends of the edge in the final body. The stored extent
    /// option, a width from a corner or two offsets, is not read.
    DesignSheetFlangeExtentAssumed => ("design.sheet-flange-extent-assumed", Info, ParametricRecordOmitted),
    /// The extent of a flange along the edges that its records name is not read.
    DesignSheetFlangeExtentUnread => ("design.sheet-flange-extent-unread", Info, ParametricRecordOmitted),
    /// A flange whose outer sharp lies at its edge has an angle other than 90°, for which no bend
    /// position states that rule.
    DesignSheetFlangePositionUnstated => ("design.sheet-flange-position-unstated", Info, ParametricRecordOmitted),
    /// A record without a class between the wall and the flange is read as one
    /// that does not change the sheet.
    DesignSheetFlangeSheetAssumed => ("design.sheet-flange-sheet-assumed", Info, ParametricRecordOmitted),
    DesignSheetThicknessNameConflict => ("design.sheet-thickness-name-conflict", Info, ParametricRecordOmitted),
    DesignSheetConvertUnread => ("design.sheet-convert-unread", Info, ParametricRecordOmitted),
    /// A Corner Relief stays native, or holds operands the decoder does not
    /// read.
    DesignSheetCornerReliefUnread => ("design.sheet-corner-relief-unread", Info, ParametricRecordOmitted),
    /// A Hem stays native, or holds operands the decoder does not read.
    DesignSheetHemUnread => ("design.sheet-hem-unread", Info, ParametricRecordOmitted),
    DesignSheetKindNative => ("design.sheet-kind-native", Info, ParametricRecordOmitted),
    DesignSheetBreakCornerUnproven => ("design.sheet-break-corner-unproven", Info, ParametricRecordOmitted),
    DesignFlatPatternFolderSplit => ("design.flat-pattern-folder-split", Info, ParametricRecordOmitted),
    DesignDatumUnresolved => ("design.datum-unresolved", Warning, RecordNotTyped),
    /// A feature folder holds no timeline member, or its members do not
    /// remain in one run in regeneration order. CADIR states a folder over a
    /// run of members only (open item DI-134).
    DesignFolderDropped => ("design.folder-dropped", Warning, MetadataNotTransferred),
    DesignStateNameNative => ("design.state-name-native", Warning, AttributesNotTransferred),
    DesignParameterDisplayRounded => ("design.parameter-display-rounded", Warning, DecodeDiagnostic),
    DesignParameterValueUnread => ("design.parameter-value-unread", Warning, DecodeDiagnostic),
    /// Model parameters whose owner is a feature-tree node outside the
    /// timeline (the annotations node, a detail folder), which no design
    /// feature restates, state no design parameter. The record's own fields
    /// state no parameter and carry no note (open item DI-133).
    DesignParameterOwnerOutsideTimeline => ("design.parameter-owner-outside-timeline", Warning, ParametricRecordOmitted),
    DesignConfigurationActiveUnread => ("design.configuration-active-unread", Warning, ParametricRecordOmitted),
    DesignConfigurationStateUnplaced => ("design.configuration-state-unplaced", Warning, ParametricRecordOmitted),
    DesignConfigurationBodyUnplaced => ("design.configuration-body-unplaced", Warning, DecodeDiagnostic),
    /// The suppression of a feature in a configuration is not read: the
    /// configuration has no lane, the lane holds no feature object of the
    /// feature, the object's block holds an input written in place whose
    /// flag the archive walk does not read, or the flag is other than
    /// `0` or `1` (DI-110). The feature keeps the base
    /// suppression there: the active configuration's lane flag, else the
    /// feature tree's (spec §5.11). Where no active configuration is known,
    /// each feature keeps the feature tree's suppression.
    DesignConfigurationSuppressionUnread => ("design.configuration-suppression-unread", Warning, ParametricRecordOmitted),
    DesignSuppressionLaneDisagreement => ("design.suppression-lane-disagreement", Warning, ParametricRecordOmitted),
    DesignConfigurationDefinitionUnstated => ("design.configuration-definition-unstated", Warning, ParametricRecordOmitted),
    /// A body's last modifying feature (`LAST_BODY_MODIFYING_FEATURE_ID`),
    /// which no name of the body's faces states, is not stated: CADIR types
    /// no last modifying feature of a body (open item DI-135).
    DesignBodyModifierUnstated => ("design.body-modifier-unstated", Warning, ParametricRecordOmitted),
    DesignConfigurationParameterUnread => ("design.configuration-parameter-unread", Warning, ParametricRecordOmitted),
    DesignFeatureOutsideTimeline => ("design.feature-outside-timeline", Warning, ParametricRecordOmitted),
    /// Reference-dimension parameters of the model that no sketch dimension
    /// of the design binds state no design parameter: a `Driven` parameter
    /// is bound by its dimension (§5.12).
    DesignParameterReferenceUnbound => ("design.parameter-reference-unbound", Warning, ParametricRecordOmitted),
    DesignParameterReferenceAsText => ("design.parameter-reference-as-text", Warning, ParametricRecordOmitted),
    DesignExtrudeDepthAssumed => ("design.extrude-depth-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeOperationAssumed => ("design.extrude-operation-assumed", Warning, DecodeDiagnostic),
    DesignThinCutOperationAssumed => ("design.thin-cut-operation-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeStartAssumed => ("design.extrude-start-assumed", Warning, DecodeDiagnostic),
    DesignParameterClassAssumed => ("design.parameter-class-assumed", Warning, DecodeDiagnostic),
    DesignParameterClassUnread => ("design.parameter-class-unread", Info, DecodeDiagnostic),
    DesignHopClassJoinContradicted => ("design.hop-class-join-contradicted", Warning, DecodeDiagnostic),
    DesignParameterClassesDisagree => ("design.parameter-classes-disagree", Warning, DecodeDiagnostic),
    DesignEquationUnread => ("design.equation-unread", Warning, RecordNotTyped),
    DesignEquationSource => ("design.equation-source", Warning, DecodeDiagnostic),
    DesignSketchConstructionAssumed => ("design.sketch-construction-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeProfileDiffers => ("design.extrude-profile-differs", Warning, DecodeDiagnostic),
    DesignExtrudeDraftSenseUnread => ("design.extrude-draft-sense-unread", Warning, DecodeDiagnostic),
    /// Extrude face offsets whose sense is not established (open item DI-130).
    DesignExtrudeOffsetSenseUnread => ("design.extrude-offset-sense-unread", Warning, DecodeDiagnostic),
    /// Extrude face offsets whose side is that of the points of an earlier value.
    DesignExtrudeOffsetSenseAssumed => ("design.extrude-offset-sense-assumed", Warning, DecodeDiagnostic),
    DesignBodySelectionAssumed => ("design.body-selection-assumed", Warning, DecodeDiagnostic),
    /// Unread targets taken to be the one solid before the feature.
    DesignBodyTargetAssumed => ("design.body-target-assumed", Warning, DecodeDiagnostic),
    DesignHoleBodyIdentifiersNative => ("design.hole-body-identifiers-native", Warning, DecodeDiagnostic),
    DesignSweepLawAssumed => ("design.sweep-law-assumed", Warning, DecodeDiagnostic),
    DesignHoleBodyChainAssumed => ("design.hole-body-chain-assumed", Warning, DecodeDiagnostic),
    /// Wraps whose kind byte is `0`, taken to raise the sketch: the application
    /// has three kinds, and the other two have their own bytes.
    DesignWrapKindAssumed => ("design.wrap-kind-assumed", Warning, DecodeDiagnostic),
    DesignBodyRetentionAssumed => ("design.body-retention-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeSecondDepthAssumed => ("design.extrude-second-depth-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeReversalTravelDiffers => ("design.extrude-reversal-travel-differs", Warning, DecodeDiagnostic),
    DesignExtrudeDirectionSideAssumed => ("design.extrude-direction-side-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeStartOffsetNormal => ("design.extrude-start-offset-normal", Warning, DecodeDiagnostic),
    DesignExtrudeTerminationUnread => ("design.extrude-termination-unread", Warning, DecodeDiagnostic),
    DesignOperandUnread => ("design.operand-unread", Warning, DecodeDiagnostic),
    DesignPatternSeedsUnread => ("design.pattern-seeds-unread", Warning, DecodeDiagnostic),
    DesignPatternAxisUnread => ("design.pattern-axis-unread", Warning, DecodeDiagnostic),
    DesignPatternCountUnread => ("design.pattern-count-unread", Warning, DecodeDiagnostic),
    DesignPatternAngleUnread => ("design.pattern-angle-unread", Warning, DecodeDiagnostic),
    DesignPatternSpacingNative => ("design.pattern-spacing-native", Warning, DecodeDiagnostic),
    /// A fill pattern keeps its layout and the seed that it makes as native options.
    DesignPatternLayoutNative => ("design.pattern-layout-native", Warning, DecodeDiagnostic),
    /// A deform or a freeform states its faces, and its new shape stays native.
    DesignDeformationNative => ("design.deformation-native", Warning, DecodeDiagnostic),
    /// A structural member keeps its profile placement, segment words and trims as native options.
    DesignMemberLayoutNative => ("design.member-layout-native", Warning, DecodeDiagnostic),
    /// A weld bead keeps its face sets, sizes and side words as native options.
    DesignWeldBeadNative => ("design.weld-bead-native", Warning, DecodeDiagnostic),
    /// A mold feature keeps the operands that CADIR has no form for as native options.
    DesignMoldOperandNative => ("design.mold-operand-native", Warning, DecodeDiagnostic),
    /// A gusset keeps the dimensions of its shape as native options.
    DesignGussetShapeNative => ("design.gusset-shape-native", Warning, DecodeDiagnostic),
    /// A macro feature keeps its references, settings and dimensions as native options.
    DesignMacroOperandNative => ("design.macro-operand-native", Warning, DecodeDiagnostic),

    DesignExtrudeProfileUnresolved => ("design.extrude-profile-unresolved", Warning, DecodeDiagnostic),
    DesignOperandNative => ("design.operand-native", Warning, DecodeDiagnostic),
    DesignInContextCopyUnread => ("design.in-context-copy-unread", Warning, DecodeDiagnostic),
    DesignParameterOwnerAssumed => ("design.parameter-owner-assumed", Warning, DecodeDiagnostic),
    /// The mates of a body move do not tell which entity is on a moved body.
    DesignBodyMateSideAssumed => ("design.body-mate-side-assumed", Warning, DecodeDiagnostic),
    /// A dimension takes a parameter of its name that no feature object holds.
    DesignLooseParameterAssumed => ("design.loose-parameter-assumed", Warning, DecodeDiagnostic),
    /// A trim plane of a flex lies outside the bodies.
    DesignFlexTrimNative => ("design.flex-trim-native", Warning, DecodeDiagnostic),
    DesignInContextConfigurationAssumed => ("design.in-context-configuration-assumed", Warning, DecodeDiagnostic),
    DesignSplitPiecesAssumed => ("design.split-pieces-assumed", Warning, DecodeDiagnostic),
    /// The own dimension of a projected split line is kept as a native option.
    DesignSplitLineLengthRetained => ("design.split-line-length-retained", Warning, DecodeDiagnostic),
    /// The angles of a body move do not make its stored transform.
    DesignBodyMoveAnglesDiffer => ("design.body-move-angles-differ", Warning, DecodeDiagnostic),
    /// The closing words and the boxes of a surface feature are read by their agreement with the
    /// features that follow.
    DesignSurfaceWordsAssumed => ("design.surface-words-assumed", Warning, DecodeDiagnostic),
    /// The flags of a rib are read by the walls of ribs in a stored solid.
    DesignRibWordsAssumed => ("design.rib-words-assumed", Warning, DecodeDiagnostic),
    /// The side of a surface offset rests on the reversal flag of its object.
    DesignOffsetSideAssumed => ("design.offset-side-assumed", Warning, DecodeDiagnostic),
    /// A shell with zero closing bytes is taken to have its walls inside the body.
    DesignShellSideAssumed => ("design.shell-side-assumed", Warning, DecodeDiagnostic),
    DesignFilletRadiusFromRemaining => ("design.fillet-radius-from-remaining", Warning, DecodeDiagnostic),
    /// Hole starts that no stored result confirms as the start face: the datum
    /// plane that the placement sketch names, and a face reference of that
    /// sketch that the decoder cannot measure against the placement. A face
    /// that the decoder measures against the placement, and the face that the
    /// single surface selection of the sketch names, state no loss
    /// (`sldprt.md` §2).
    DesignHoleStartAssumed => ("design.hole-start-assumed", Warning, DecodeDiagnostic),
    DesignHoleStartLeastFace => ("design.hole-start-least-face", Warning, DecodeDiagnostic),
    DesignHoleStartCurrentFace => ("design.hole-start-current-face", Warning, DecodeDiagnostic),
    DesignHoleStartStateFace => ("design.hole-start-state-face", Warning, DecodeDiagnostic),
    DesignHoleStartPlaneFace => ("design.hole-start-plane-face", Warning, DecodeDiagnostic),
    DesignHoleStartPointFace => ("design.hole-start-point-face", Warning, DecodeDiagnostic),
    DesignHolePositionsWitnessed => ("design.hole-positions-witnessed", Warning, DecodeDiagnostic),
    DesignHolePointTypeAssumed => ("design.hole-point-type-assumed", Warning, DecodeDiagnostic),
    DesignPatternSeedsFromCopies => ("design.pattern-seeds-from-copies", Warning, DecodeDiagnostic),
    DesignPatternSeedsPartlyNamed => ("design.pattern-seeds-partly-named", Warning, DecodeDiagnostic),
    DesignPatternSeedsFromCopyFaces => ("design.pattern-seeds-from-copy-faces", Warning, DecodeDiagnostic),
    DesignPatternAxisContradicted => ("design.pattern-axis-contradicted", Warning, DecodeDiagnostic),
    DesignPatternAxisFromCopies => ("design.pattern-axis-from-copies", Warning, DecodeDiagnostic),
    DesignPlanarBoundaryDefiningPaths => ("design.planar-boundary-defining-paths", Warning, DecodeDiagnostic),
    /// The members of a composite curve come from the first of two different lists.
    DesignCompositeCurveListAssumed => ("design.composite-curve-list-assumed", Warning, DecodeDiagnostic),
    DesignExtensionMethodAssumed => ("design.extension-method-assumed", Warning, DecodeDiagnostic),
    /// Fillets of two distances whose sides the decoder takes from the order of
    /// the distances.
    DesignFilletDistanceSideAssumed => ("design.fillet-distance-side-assumed", Warning, DecodeDiagnostic),
    /// Fillets and chamfers that name loops, which the decoder takes for all the edges of each
    /// loop, by the faces that the reference of the loop names.
    DesignLoopEdgesAssumed => ("design.loop-edges-assumed", Warning, DecodeDiagnostic),
    /// Split lines whose projection the decoder takes to run both ways or one way
    /// along the normal of the sketch, by one byte.
    DesignSplitLineDirectionAssumed => ("design.split-line-direction-assumed", Warning, DecodeDiagnostic),
    /// A draft states its parting edges, and the word that can state the drafted side is native.
    DesignDraftSideNative => ("design.draft-side-native", Warning, DecodeDiagnostic),
    /// Drafts whose pull the decoder takes to run along the normal of the plane
    /// or the face that gives it.
    DesignDraftPullSenseAssumed => ("design.draft-pull-sense-assumed", Warning, DecodeDiagnostic),
    /// The start of a helix without a curve in the solid is taken from the x axis of its sketch.
    DesignHelixFrameAssumed => ("design.helix-frame-assumed", Warning, DecodeDiagnostic),
    /// The side and the merge of a thicken are read by the plates of a stored solid.
    DesignThickenWordsAssumed => ("design.thicken-words-assumed", Warning, DecodeDiagnostic),
    /// Domes that set none of their closing option bytes, which the decoder
    /// takes as a convex cap of the default form.
    DesignDomeFormAssumed => ("design.dome-form-assumed", Warning, DecodeDiagnostic),
    DesignScaleCenterAssumed => ("design.scale-center-assumed", Warning, DecodeDiagnostic),
    /// A sketch-driven pattern keeps two words of its object as native options.
    DesignSketchPatternWordNative => ("design.sketch-pattern-word-native", Warning, DecodeDiagnostic),
    DesignSketchPatternCenterAssumed => ("design.sketch-pattern-center-assumed", Warning, DecodeDiagnostic),
    DesignExtrudeSketchEmpty => ("design.extrude-sketch-empty", Warning, DecodeDiagnostic),
    DesignExtrudeProfileUnchecked => ("design.extrude-profile-unchecked", Info, DecodeDiagnostic),
    /// Sketch circles built from a dimension record that the design leaves
    /// out or states construction. A circle that exactly one stored circle or
    /// arc of its sketch states, which every relation naming the circle names
    /// instead, charges nothing (open item DI-83).
    DesignSketchDimensionCircle => ("design.sketch-dimension-circle", Warning, DecodeDiagnostic),
    DesignSketchLocusUnplaced => ("design.sketch-locus-unplaced", Warning, DecodeDiagnostic),
    DesignSketchLocusAmbiguous => ("design.sketch-locus-ambiguous", Warning, DecodeDiagnostic),
    DesignSketchRelationSinglePoint => ("design.sketch-relation-single-point", Warning, DecodeDiagnostic),
    /// A relation-table row of row flag `1`, which the design leaves out.
    DesignSketchRelationNotApplied => ("design.sketch-relation-not-applied", Warning, DecodeDiagnostic),
    /// A sketch refers to a silhouette of a face that has more than one.
    DesignSketchSilhouetteUnplaced => ("design.sketch-silhouette-unplaced", Warning, DecodeDiagnostic),
    /// A relation to an entity outside its sketch that the design does not name.
    DesignSketchReferenceUnnamed => ("design.sketch-reference-unnamed", Warning, DecodeDiagnostic),
    /// A point or a tangent that a relation holds on an ellipse, past the ends of the arc.
    DesignSketchRelationPastArcAssumed => ("design.sketch-relation-past-arc-assumed", Warning, DecodeDiagnostic),
    /// A dimension of a sketch object that no relation of the design states.
    DesignSketchDimensionUnstated => ("design.sketch-dimension-unstated", Warning, DecodeDiagnostic),
    DesignSketchHelperLeftOut => ("design.sketch-helper-left-out", Warning, DecodeDiagnostic),
    DesignSketchHelperPointStated => ("design.sketch-helper-point-stated", Warning, DecodeDiagnostic),
    DesignSketchHelperCurveStated => ("design.sketch-helper-curve-stated", Warning, DecodeDiagnostic),
    DesignSketchBuiltLineFolded => ("design.sketch-built-line-folded", Warning, DecodeDiagnostic),
    /// Sketch relations with no typed relation of their operands and value:
    /// the design states their native form, which keeps the type code or the
    /// dimension class, the flag, each operand's class tag, slot and record,
    /// and the stored value, and loses the typed relation. Open item EV-256
    /// states what settles the type table, and open item EV-258 what makes an
    /// operand resolve to no entity of its sketch.
    DesignSketchRelationNative => ("design.sketch-relation-native", Warning, DecodeDiagnostic),
    DesignSketchEntityNative => ("design.sketch-entity-native", Warning, DecodeDiagnostic),
    DesignSketchBlockInstanceNative => ("design.sketch-block-instance-native", Warning, DecodeDiagnostic),
    DesignSketchTextOutlineDropped => ("design.sketch-text-outline-dropped", Warning, DecodeDiagnostic),
    DesignSketchTextUnplaced => ("design.sketch-text-unplaced", Warning, DecodeDiagnostic),
    DesignSketchTextOffPlane => ("design.sketch-text-off-plane", Warning, DecodeDiagnostic),
    DesignSketchTextStyleUnread => ("design.sketch-text-style-unread", Warning, DecodeDiagnostic),
    DesignSketchDimensionUnbound => ("design.sketch-dimension-unbound", Warning, DecodeDiagnostic),
    DesignRevolveAxisLineInferred => ("design.revolve-axis-line-inferred", Info, DecodeDiagnostic),
    DesignRevolveAxisLineIndexDisagrees => ("design.revolve-axis-line-index-disagrees", Warning, DecodeDiagnostic),
    /// Typed revolves whose axis is neither a reference record's nor the
    /// chord of the sketch's selected construction line: the decoder derived
    /// it from the sketch's origin, its profile's points or the solid's
    /// surfaces, and the axis states the line of the profile sketch that lies
    /// on it (open item DI-136).
    DesignRevolveAxisDerived => ("design.revolve-axis-derived", Warning, DecodeDiagnostic),
    /// Revolves whose objects refer to different sketch lines, of which the
    /// first is read as the axis (open item DI-86).
    DesignRevolveAxisFirstLineAssumed => ("design.revolve-axis-first-line-assumed", Warning, DecodeDiagnostic),
    DesignRevolveProfileDiffers => ("design.revolve-profile-differs", Warning, DecodeDiagnostic),
    DesignProfileContourUnmatched => ("design.profile-contour-unmatched", Warning, DecodeDiagnostic),
    DesignProfileContourPassedOver => ("design.profile-contour-passed-over", Warning, DecodeDiagnostic),
    DesignRevolveProfileUnchecked => ("design.revolve-profile-unchecked", Info, DecodeDiagnostic),
    DesignRevolveSenseAssumed => ("design.revolve-sense-assumed", Warning, DecodeDiagnostic),
    DesignRevolveSecondAngleAssumed => ("design.revolve-second-angle-assumed", Warning, DecodeDiagnostic),
    DesignDatumPlaneAxisConstructed => ("design.datum-plane-axis-constructed", Warning, DecodeDiagnostic),
    /// Typed reference planes with an angular `D1` whose x axis is the
    /// u-axis of their angular frame; offset planes on them can store
    /// another u-axis for it (open item DI-82).
    DesignDatumPlaneAxisAngled => ("design.datum-plane-axis-angled", Warning, DecodeDiagnostic),
    DesignDatumSupportAssumed => ("design.datum-support-assumed", Warning, DecodeDiagnostic),
    DesignBlendEdgeGeometryUnavailable => ("design.blend-edge-geometry-unavailable", Warning, DecodeDiagnostic),
    /// 2D drawing views, projections, geometry, dimensions, annotations, and
    /// tables in a `.slddrw` document are not transferred.
    DrawingViewsNotTransferred => ("drawing.views-not-transferred", Warning, DecodeDiagnostic),
    /// Part or assembly documents referenced by a `.slddrw` drawing are
    /// external and not decoded.
    DrawingModelsExternal => ("drawing.models-external", Info, AssemblyComponentsExternal),
    /// A `.slddrw` drawing sheet states no readable width and height.
    DrawingSheetSizeUnread => ("drawing.sheet-size-unread", Warning, DecodeDiagnostic),
    /// A sheet preview image section holds no PNG.
    DrawingSheetImageUnreadable => ("drawing.sheet-image-unreadable", Warning, DecodeDiagnostic),
}
}

impl SldprtLossCode {
    #[must_use]
    pub(crate) fn kind(self) -> LossKind {
        NamespacedLossKind::new(
            cadmpeg_ir::loss_namespace!("sldprt"),
            self.code(),
            self.shared_taxonomy(),
        )
        .with_strict_floor(self.strict_floor())
        .into()
    }

    /// The severity floor strict mode applies to this code (CADIR §3.2).
    const fn strict_floor(self) -> Option<Severity> {
        match self {
            Self::ContainerNoncanonical => Some(Severity::Warning),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }

    /// A note about one record of the document, which a report reader finds by `entity`.
    #[must_use]
    pub(crate) fn note_about(self, record: &impl Display, text: impl Display) -> LossNote {
        let record = record.to_string();
        self.note(format!("{record}: {text}")).with_entity(record)
    }

    /// One note about each of `records`, however often `records` holds it.
    pub(crate) fn notes_about<'a, R: Display + Eq + Hash + 'a, I: IntoIterator<Item = &'a R>>(
        self,
        records: I,
        text: &'a str,
    ) -> impl Iterator<Item = LossNote> + use<'a, R, I> {
        let mut noted = HashSet::new();
        records
            .into_iter()
            .filter(move |record| noted.insert(*record))
            .map(move |record| self.note_about(record, text))
    }
}

pub(crate) fn spline_lane_refusal(record: impl Display) -> LossNote {
    let message = format!(
        "{record}; the carrier is not emitted and the entities that reference it fall back \
     to an untyped support."
    );
    SldprtLossCode::GeometrySplineLanesUnpaired.note(message)
}

/// `names`, each between backticks, as one loss message lists them.
pub(crate) fn named<S: AsRef<str>>(names: &[S]) -> NamedCount {
    NamedCount::of(names.iter().map(|name| format!("`{}`", name.as_ref())))
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::report::Severity;

    use super::SldprtLossCode;

    #[test]
    fn a_record_that_a_list_holds_twice_gets_one_note() {
        let entities: Vec<_> = SldprtLossCode::DesignInContextCopyUnread
            .notes_about(&["a", "b", "a"], "text")
            .map(|note| note.entity)
            .collect();
        assert_eq!(entities, [Some("a".to_owned()), Some("b".to_owned())]);
    }

    #[test]
    fn code_strings_are_pinned() {
        let codes: Vec<&str> = SldprtLossCode::ALL.iter().map(|c| c.code()).collect();
        assert_eq!(
            codes,
            [
                "metadata.part-root-unsupported",
                "cam.member-unsupported",
                "cam.class-anchor-assumed",
                "cam.stock-value-unsupported",
                "cam.stock-record-unread",
                "cam.setup-frame-native",
                "cam.post-native",
                "cam.toolpaths-native",
                "cam.operations-native",
                "cam.tools-native",
                "cam.crib-native",
                "cam.stock-side-order-assumed",
                "cam.machine-selection-assumed",
                "metadata.configuration-manager-opaque",
                "metadata.default-carrier-unsupported",
                "metadata.default-owner-ambiguous",
                "metadata.default-alias-ambiguous",
                "metadata.default-value-unsupported",
                "metadata.summary-unsupported",
                "metadata.mass-properties-not-compared",
                "metadata.preview-unreadable",
                "metadata.text-replaced",
                "metadata.configuration-property-owner-ambiguous",
                "metadata.configuration-property-carrier-unsupported",
                "metadata.configuration-property-alias-ambiguous",
                "metadata.configuration-property-value-unsupported",
                "config.active-identity-unresolved",
                "config.active-partition-mismatch",
                "config.active-partition-unread",
                "config.inferred-without-native",
                "config.lane-identity-unresolved",
                "config.ambiguous-partition",
                "config.ambiguous-naming",
                "config.incoherent-body-refs",
                "config.projection-work-capped",
                "config.state-unstated",
                "config.state-not-stored",
                "config.state-presentation-unstated",
                "config.state-imported-bodies-not-transferred",
                "parameter.unevaluated",
                "parameter.ambiguous-identity",
                "pmi.dimension-unbound",
                "pmi.semantic-parse-capped",
                "pmi.swift-annotation-unsupported",
                "pmi.swift-feature-walk-capped",
                "pmi.swift-implicit-nominal-unresolved",
                "pmi.swift-tolerance-magnitude-unread",
                "pmi.swift-datum-system-unresolved",
                "pmi.swift-reversed-deviations-assumed",
                "pmi.swift-position-target-unresolved",
                "pmi.swift-spherical-diameter-count-text-equal-radius-assumed",
                "pmi.swift-spherical-diameter-target-unresolved",
                "pmi.swift-presentation-unresolved",
                "pmi.swift-internal-flatness-symbol-assumed",
                "pmi.swift-presentation-unframed",
                "pmi.swift-face-document-layout-assumed",
                "pmi.swift-face-document-tail-assumed",
                "history.incomplete-references",
                "history.construction-order-assumed",
                "history.source-id-tag-scoped",
                "history.rollback-unread",
                "history.states-unread",
                "history.rollback-mark-class-inferred",
                "history.application-not-transferred",
                "history.application-nesting-cut",
                "history.xml-normalised",
                "history.summary-ignored",
                "sketch.handle-unresolved",
                "sketch.placement-unread",
                "sketch.line-degenerate",
                "sketch.arc-degenerate",
                "sketch.edge-curve-unplaced",
                "sketch.arc-record-conflict",
                "sketch.marker-record-unread",
                "sketch.second-reading",
                "sketch.marker-reading-unbound",
                "sketch.marker-reading-dropped",
                "sketch.marker-reading-untested",
                "sketch.text-dropped",
                "sketch.point-coordinates-subnormal",
                "sketch.relation-point-place-unsettled",
                "sketch.relation-line-unplaced",
                "sketch.plane-binding-assumed",
                "sketch.reuse-contours-assumed",
                "sketch.point-record-index-basis-assumed",
                "sketch.point-solver-work-capped",
                "sketch.arc-record-off-chord",
                "sketch.profile-rejected",
                "sketch.profile-crossing-kept",
                "sketch.bitmap-ownership-assumed",
                "sketch.spline-record-unread",
                "sketch.spline-list-class-assumed",
                "sketch.spline-value-assumed",
                "sketch.curve-record-unread",
                "sketch.records-unread",
                "sketch.record-head-unread",
                "sketch.relation-unprojected",
                "sketch.relation-multiply-projected",
                "sketch.dimension-class-unknown",
                "sketch.dimension-repeated",
                "sketch.spatial-lane-disagreement",
                "feature.native-kind-retained",
                "feature.split-operands-unread",
                "feature.split-surface-prefix-assumed",
                "feature.split-surface-prefix-conflict",
                "feature.imported-head-layout-assumed",
                "feature.imported-tail-unread",
                "feature.imported-options-unread",
                "feature.imported-surface-assumed",
                "feature.mirrored-part-link-unread",
                "feature.saved-body-link-unread",
                "feature.inserted-part-link-unread",
                "feature.imported-head-lane-disagreement",
                "feature.attribute-native-retained",
                "feature.sketch-picture-native-retained",
                "feature.annotations-native-retained",
                "feature.weldment-native-retained",
                "feature.coincident-native-retained",
                "feature.imported-surface-native-retained",
                "feature.wrap-scalar-retained",
                "feature.wrap-inputs-unread",
                "feature.net-blend-inputs-unresolved",
                "feature.classless-role-unresolved",
                "feature.scene-role-assumed",
                "feature.class-assumed",
                "feature.split-body-operands-unread",
                "feature.split-body-head-unread",
                "feature.split-body-head-inferred",
                "feature.split-body-documents-inferred",
                "feature.split-body-source-value-kept",
                "feature.thin-revolve-retained",
                "feature.thin-corner-radius-retained",
                "feature.input-object-unbound",
                "feature.input-solid-body-retained",
                "feature.input-support-face-retained",
                "feature.input-archive-walk-stopped",
                "feature.input-parameter-without-scalar",
                "feature.input-parameter-unowned",
                "feature.input-class-map-unreconciled",
                "feature.input-map-count-unstated",
                "feature.input-archive-version-unstated",
                "feature.bounding-box-body-list-native",
                "feature.bend-table-native",
                "feature.helix-range-table-native",
                "feature.detail-cabinet-tail-unresolved",
                "feature.scale-bodies-unread",
                "feature.scale-bodies-assumed",
                "feature.scale-name-duplicate",
                "feature.scale-tag-assumed",
                "feature.scale-interval-ambiguous",
                "feature.scale-config-unread",
                "feature.archive-layout-assumed",
                "feature.blend-edge-generator-unstated",
                "feature.surface-class-cell-assumed",
                "feature.sweep-path-retained",
                "feature.sweep-path-contact-assumed",
                "feature.sweep-options-retained",
                "feature.sweep-path-roster-assumed",
                "feature.sweep-path-header-assumed",
                "feature.sweep-path-orientation-assumed",
                "feature.sweep-path-piece-assumed",
                "feature.sweep-path-point-basis-assumed",
                "feature.sweep-merge-assumed",
                "feature.sweep-section-source-assumed",
                "feature.sweep-section-declaration-preferred",
                "feature.draft-addressed-roles-assumed",
                "feature.loft-sections-unresolved",
                "feature.loft-section-order-assumed",
                "feature.component-source-form-assumed",
                "feature.chamfer-distance-order-assumed",
                "feature.chamfer-reference-assumed",
                "feature.chamfer-record-edges-assumed",
                "feature.chamfer-stopped-operands-kept",
                "feature.chamfer-surface-identity-assumed",
                "feature.loft-guides-unresolved",
                "feature.loft-guide-profile-assumed",
                "feature.extrude-reversal-contradicted",
                "feature.extrude-reversal-assumed",
                "feature.extrude-cut-assumed",
                "feature.offset-plane-side-assumed",
                "feature.stream-reading-assumed",
                "feature.plane-data-matrix-form-assumed",
                "feature.offset-plane-frame-conflict",
                "feature.offset-plane-distance-displayed",
                "feature.revolve-axis-off-profile-plane",
                "feature.revolve-axis-record-prefix-unread",
                "feature.edge-terminal-unresolved",
                "feature.selection-dropped",
                "feature.body-path-ambiguous",
                "geometry.face-support-surface-untyped",
                "surface.torus-sheet-unresolved",
                "surface.torus-sheet-assumed",
                "geometry.blend-cache-unsolved",
                "geometry.edge-support-curve-untyped",
                "geometry.chart-seam-crossing-assumed",
                "geometry.tolerant-edge-curve-unread",
                "geometry.point-record-ambiguous",
                "geometry.curve-marker-conflict",
                "geometry.pcurve-ambiguous",
                "geometry.surface-solver-work-capped",
                "geometry.spline-lanes-unpaired",
                "geometry.family-not-transferred",
                "geometry.carrier-not-transferred",
                "geometry.carrier-assumed",
                "geometry.pcurve-not-transferred",
                "geometry.completion-budget-exhausted",
                "kernel.schema-base-unestablished",
                "topology.edge-interval-reanchored",
                "topology.edge-interval-off-chart",
                "topology.edge-interval-dropped",
                "topology.edge-interval-curve-absent",
                "topology.edge-interval-unresolved",
                "topology.ring-edge-start-conflict",
                "topology.pcurve-interval-dropped",
                "geometry.carrier-approximated",
                "geometry.intersection-terminator-absent",
                "metadata.attribute-unresolved",
                "metadata.header-controls-omitted",
                "appearance.face-color-unresolved",
                "appearance.assignment-unresolved",
                "appearance.native-scope-unresolved",
                "appearance.face-target-assumed",
                "appearance.display-state-assumed",
                "appearance.texture-not-transferred",
                "tessellation.face-ownership-unresolved",
                "tessellation.owner-work-capped",
                "tessellation.reused-tag-ambiguous",
                "tessellation.display-without-geometry",
                "topology.body-hierarchy-derived",
                "topology.loop-chain-cut",
                "topology.ownership-withheld",
                "topology.faces-not-emitted",
                "topology.face-sense-invalid",
                "topology.shell-role-unstated",
                "topology.shell-edge-unpaired",
                "topology.fin-record-ambiguous",
                "topology.fin-partner-unresolved",
                "topology.fin-link-unpaired-assumed",
                "topology.loop-record-ambiguous",
                "topology.vertex-record-unresolved",
                "topology.not-transferred",
                "topology.fin-pcurve-incidence-assumed",
                "topology.pcurve-carrier-off-surface",
                "geometry.parasolid-not-transferred",
                "geometry.mesh-body-not-transferred",
                "geometry.imported-bodies-not-transferred",
                "geometry.bodies-not-transferred",
                "geometry.no-body-stated",
                "body.resolution-invalid",
                "body.resolution-unread",
                "topology.graph-not-transferred",
                "material.metadata-not-transferred",
                "container.no-parasolid-stream",
                "container.parasolid-probe-capped",
                "container.noncanonical",
                "container.body-count-mismatch",
                "container.xml-encoding-damaged",
                "source.preserved-image-unavailable",
                "source.dialect-unverified",
                "source.kernel-dialect-unverified",
                "source.kernel-schema-fields-assumed",
                "source.dialect-layer-collision",
                "writer.shell-wire-topology-omitted",
                "writer.coedge-pcurve-uses-omitted",
                "writer.sphere-seam-curves-omitted",
                "writer.appearance-bindings-omitted",
                "writer.attributes-omitted",
                "writer.unbound-appearances-omitted",
                "writer.materials-omitted",
                "writer.tessellation-metadata-omitted",
                "writer.pmi-mesh-omitted",
                "writer.native-envelope-auxiliary-omitted",
                "writer.units-member-generated",
                "writer.native-skeleton-unlaid-runs",
                "writer.native-skeleton-omitted",
                "writer.native-streams-omitted",
                "writer.native-body-identity-omitted",
                "writer.producer-attributes-omitted",
                "writer.native-sketch-origin-relation-added",
                "writer.configuration-identity-assigned",
                "writer.bodies-omitted",
                "writer.faces-omitted",
                "writer.edge-curves-omitted",
                "writer.edge-curves-fitted",
                "writer.face-names-omitted",
                "writer.body-names-omitted",
                "writer.appearance-fields-omitted",
                "writer.subd-omitted",
                "writer.active-configuration-assumed",
                "writer.features-omitted",
                "writer.design-records-omitted",
                "writer.sketch-constraints-omitted",
                "writer.edge-ranges-omitted",
                "writer.pmi-omitted",
                "writer.cache-tolerances-omitted",
                "writer.face-loops-unchained",
                "writer.feature-fields-omitted",
                "writer.keywords-characters-replaced",
                "writer.keywords-text-trimmed",
                "writer.history-name-not-written",
                "writer.history-regeneration-refused",
                "writer.extrude-reversal-configuration-cleared",
                "source.property-key-blank",
                "source.property-key-duplicate",
                "assembly.structure-not-transferred",
                "assembly.mates-not-transferred",
                "assembly.mate-unread",
                "assembly.mate-flip-assumed",
                "assembly.joint-faces-unresolved",
                "assembly.mate-connector-unresolved",
                "assembly.mate-reading-assumed",
                "assembly.mate-limits-unread",
                "assembly.mate-value-unread",
                "assembly.components-external",
                "assembly.virtual-components-not-transferred",
                "assembly.cut-components-not-placed",
                "assembly.placement-unresolved",
                "assembly.component-state-unread",
                "assembly.component-document-unread",
                "assembly.component-bom-unread",
                "assembly.configurations-not-transferred",
                "assembly.flexible-placements-not-transferred",
                "assembly.flexible-part-shape-not-transferred",
                "assembly.component-surface-bodies-unstated",
                "assembly.nested-visibility-not-transferred",
                "assembly.embedded-documents-not-transferred",
                "assembly.mirror-not-typed",
                "assembly.document-link-native",
                "assembly.document-link-unread",
                "design.feature-unresolved",
                "design.native-value-omitted",
                "design.flat-pattern-fixed-unread",
                "design.flat-pattern-fixed-assumed",
                "design.sheet-allowance-unread",
                "design.sheet-template-fields-unread",
                "design.sheet-wall-unread",
                "design.sheet-wall-first-flag-unread",
                "design.sheet-wall-attachment-assumed",
                "design.sheet-wall-profile-unchecked",
                "design.sheet-flange-unread",
                "design.sheet-flange-relief-unread",
                "design.sheet-flange-extent-assumed",
                "design.sheet-flange-extent-unread",
                "design.sheet-flange-position-unstated",
                "design.sheet-flange-sheet-assumed",
                "design.sheet-thickness-name-conflict",
                "design.sheet-convert-unread",
                "design.sheet-corner-relief-unread",
                "design.sheet-hem-unread",
                "design.sheet-kind-native",
                "design.sheet-break-corner-unproven",
                "design.flat-pattern-folder-split",
                "design.datum-unresolved",
                "design.folder-dropped",
                "design.state-name-native",
                "design.parameter-display-rounded",
                "design.parameter-value-unread",
                "design.parameter-owner-outside-timeline",
                "design.configuration-active-unread",
                "design.configuration-state-unplaced",
                "design.configuration-body-unplaced",
                "design.configuration-suppression-unread",
                "design.suppression-lane-disagreement",
                "design.configuration-definition-unstated",
                "design.body-modifier-unstated",
                "design.configuration-parameter-unread",
                "design.feature-outside-timeline",
                "design.parameter-reference-unbound",
                "design.parameter-reference-as-text",
                "design.extrude-depth-assumed",
                "design.extrude-operation-assumed",
                "design.thin-cut-operation-assumed",
                "design.extrude-start-assumed",
                "design.parameter-class-assumed",
                "design.parameter-class-unread",
                "design.hop-class-join-contradicted",
                "design.parameter-classes-disagree",
                "design.equation-unread",
                "design.equation-source",
                "design.sketch-construction-assumed",
                "design.extrude-profile-differs",
                "design.extrude-draft-sense-unread",
                "design.extrude-offset-sense-unread",
                "design.extrude-offset-sense-assumed",
                "design.body-selection-assumed",
                "design.body-target-assumed",
                "design.hole-body-identifiers-native",
                "design.sweep-law-assumed",
                "design.hole-body-chain-assumed",
                "design.wrap-kind-assumed",
                "design.body-retention-assumed",
                "design.extrude-second-depth-assumed",
                "design.extrude-reversal-travel-differs",
                "design.extrude-direction-side-assumed",
                "design.extrude-start-offset-normal",
                "design.extrude-termination-unread",
                "design.operand-unread",
                "design.pattern-seeds-unread",
                "design.pattern-axis-unread",
                "design.pattern-count-unread",
                "design.pattern-angle-unread",
                "design.pattern-spacing-native",
                "design.pattern-layout-native",
                "design.deformation-native",
                "design.member-layout-native",
                "design.weld-bead-native",
                "design.mold-operand-native",
                "design.gusset-shape-native",
                "design.macro-operand-native",
                "design.extrude-profile-unresolved",
                "design.operand-native",
                "design.in-context-copy-unread",
                "design.parameter-owner-assumed",
                "design.body-mate-side-assumed",
                "design.loose-parameter-assumed",
                "design.flex-trim-native",
                "design.in-context-configuration-assumed",
                "design.split-pieces-assumed",
                "design.split-line-length-retained",
                "design.body-move-angles-differ",
                "design.surface-words-assumed",
                "design.rib-words-assumed",
                "design.offset-side-assumed",
                "design.shell-side-assumed",
                "design.fillet-radius-from-remaining",
                "design.hole-start-assumed",
                "design.hole-start-least-face",
                "design.hole-start-current-face",
                "design.hole-start-state-face",
                "design.hole-start-plane-face",
                "design.hole-start-point-face",
                "design.hole-positions-witnessed",
                "design.hole-point-type-assumed",
                "design.pattern-seeds-from-copies",
                "design.pattern-seeds-partly-named",
                "design.pattern-seeds-from-copy-faces",
                "design.pattern-axis-contradicted",
                "design.pattern-axis-from-copies",
                "design.planar-boundary-defining-paths",
                "design.composite-curve-list-assumed",
                "design.extension-method-assumed",
                "design.fillet-distance-side-assumed",
                "design.loop-edges-assumed",
                "design.split-line-direction-assumed",
                "design.draft-side-native",
                "design.draft-pull-sense-assumed",
                "design.helix-frame-assumed",
                "design.thicken-words-assumed",
                "design.dome-form-assumed",
                "design.scale-center-assumed",
                "design.sketch-pattern-word-native",
                "design.sketch-pattern-center-assumed",
                "design.extrude-sketch-empty",
                "design.extrude-profile-unchecked",
                "design.sketch-dimension-circle",
                "design.sketch-locus-unplaced",
                "design.sketch-locus-ambiguous",
                "design.sketch-relation-single-point",
                "design.sketch-relation-not-applied",
                "design.sketch-silhouette-unplaced",
                "design.sketch-reference-unnamed",
                "design.sketch-relation-past-arc-assumed",
                "design.sketch-dimension-unstated",
                "design.sketch-helper-left-out",
                "design.sketch-helper-point-stated",
                "design.sketch-helper-curve-stated",
                "design.sketch-built-line-folded",
                "design.sketch-relation-native",
                "design.sketch-entity-native",
                "design.sketch-block-instance-native",
                "design.sketch-text-outline-dropped",
                "design.sketch-text-unplaced",
                "design.sketch-text-off-plane",
                "design.sketch-text-style-unread",
                "design.sketch-dimension-unbound",
                "design.revolve-axis-line-inferred",
                "design.revolve-axis-line-index-disagrees",
                "design.revolve-axis-derived",
                "design.revolve-axis-first-line-assumed",
                "design.revolve-profile-differs",
                "design.profile-contour-unmatched",
                "design.profile-contour-passed-over",
                "design.revolve-profile-unchecked",
                "design.revolve-sense-assumed",
                "design.revolve-second-angle-assumed",
                "design.datum-plane-axis-constructed",
                "design.datum-plane-axis-angled",
                "design.datum-support-assumed",
                "design.blend-edge-geometry-unavailable",
                "drawing.views-not-transferred",
                "drawing.models-external",
                "drawing.sheet-size-unread",
                "drawing.sheet-image-unreadable",
            ]
        );
    }

    #[test]
    fn codes_are_unique_and_well_formed() {
        cadmpeg_test_support::losses::assert_codes_well_formed(
            SldprtLossCode::ALL.iter().map(|code| code.code()),
            u8::is_ascii_lowercase,
        );
    }

    #[test]
    fn the_compound_deviation_alone_pins_a_strict_floor() {
        for code in SldprtLossCode::ALL {
            let expected =
                (*code == SldprtLossCode::ContainerNoncanonical).then_some(Severity::Warning);
            assert_eq!(code.note("").code.strict_floor(), expected, "{code:?}");
        }
    }
}
