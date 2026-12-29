// SPDX-License-Identifier: Apache-2.0
//! The identity types that CADIR v11 adds.
//!
//! Each is a newtype over a string id of the form
//! `<format>:<scope>:<kind>#<key>`, as the branch's id types are.

crate::ids::id_type!(
    /// Identifies a design container: an ordered history or an unordered set.
    ContainerId
);

crate::ids::id_type!(
    /// Identifies an evaluation: the state of a scope at one position.
    EvaluationId
);

crate::ids::id_type!(
    /// Identifies a publication: a named entity that a definition publishes.
    PublicationId
);

crate::ids::id_type!(
    /// Identifies an arrangement of a scope's occurrences.
    ArrangementId
);

crate::ids::id_type!(
    /// Identifies a parameter program: an ordered list of statements that
    /// sets parameters.
    ParameterProgramId
);

crate::ids::id_type!(
    /// Identifies a sheet-metal rule.
    SheetMetalRuleId
);

crate::ids::id_type!(
    /// Identifies a weld.
    WeldId, compose
);

crate::ids::id_type!(
    /// Identifies a cable route.
    CableRouteId, compose
);

crate::ids::id_type!(
    /// Identifies a motion study.
    MotionStudyId, compose
);

crate::ids::id_type!(
    /// Identifies a motion trace.
    MotionTraceId, compose
);

crate::ids::id_type!(
    /// Identifies a contact set.
    ContactSetId, compose
);

crate::ids::id_type!(
    /// Identifies the configuration rules of a scope.
    ConfigurationRulesId, compose
);

crate::ids::id_type!(
    /// Identifies a constraint of a spatial sketch.
    SpatialSketchConstraintId
);

crate::ids::id_type!(
    /// Identifies a manufacturing setup.
    SetupId
);

crate::ids::id_type!(
    /// Identifies a manufacturing operation.
    OperationId
);

crate::ids::id_type!(
    /// Identifies a machining feature.
    MachiningFeatureId
);

crate::ids::id_type!(
    /// Identifies a cutting tool.
    ToolId
);

crate::ids::id_type!(
    /// Identifies a tool preset.
    PresetId
);

crate::ids::id_type!(
    /// Identifies a machine.
    MachineId
);

crate::ids::id_type!(
    /// Identifies an NC program.
    ProgramId
);

crate::ids::id_type!(
    /// Identifies a group of manufacturing operations.
    ProcessGroupId
);

crate::ids::id_type!(
    /// Identifies a process parameter.
    ProcessParameterId
);

crate::ids::id_type!(
    /// Identifies a toolpath.
    ToolpathId
);

crate::ids::id_type!(
    /// Identifies a process state: the stock of a setup at one position.
    ProcessStateId
);

crate::ids::id_type!(
    /// Identifies a design feature.
    FeatureId, compose, key
);

crate::ids::id_type!(
    /// Identifies a neutral design configuration.
    ConfigurationId, compose
);

crate::ids::id_type!(
    /// Identifies a neutral design parameter.
    ParameterId, compose, key
);

crate::ids::id_type!(
    /// Identifies a neutral planar sketch.
    SketchId, compose
);

crate::ids::id_type!(
    /// Identifies solved geometry in a sketch.
    SketchEntityId, compose
);

crate::ids::id_type!(
    /// Identifies a neutral spatial sketch.
    SpatialSketchId, compose
);

crate::ids::id_type!(
    /// Identifies solved geometry in a spatial sketch.
    SpatialSketchEntityId, compose
);

crate::ids::id_type!(
    /// Identifies a geometric sketch constraint.
    SketchConstraintId, compose
);

crate::ids::id_type!(
    /// Stable spreadsheet identity.
    SpreadsheetId, compose
);
