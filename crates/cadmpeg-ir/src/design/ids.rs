// SPDX-License-Identifier: Apache-2.0
//! The identity types that CADIR v11 adds.
//!
//! Each is a newtype over a string id of the form
//! `<format>:<scope>:<kind>#<key>`, as the branch's id types are.

crate::ids::id_type!(
    /// Identifies a design container: an ordered history or an unordered set.
    ContainerId => DesignContainer
);

crate::ids::id_type!(
    /// Identifies an evaluation: the state of a scope at one position.
    EvaluationId => DesignEvaluation
);

crate::ids::id_type!(
    /// Identifies a publication: a named entity that a definition publishes.
    PublicationId => DesignPublication
);

crate::ids::id_type!(
    /// Identifies an arrangement of a scope's occurrences.
    ArrangementId => DesignArrangement
);

crate::ids::id_type!(
    /// Identifies a parameter program: an ordered list of statements that
    /// sets parameters.
    ParameterProgramId => DesignProgram
);

crate::ids::id_type!(
    /// Identifies a sheet-metal rule.
    SheetMetalRuleId => DesignSheetMetalRule
);

crate::ids::id_type!(
    /// Identifies a weld.
    WeldId => DesignWeld, compose
);

crate::ids::id_type!(
    /// Identifies a cable route.
    CableRouteId => DesignCableRoute, compose
);

crate::ids::id_type!(
    /// Identifies a motion study.
    MotionStudyId => DesignMotionStudy, compose
);

crate::ids::id_type!(
    /// Identifies a motion trace.
    MotionTraceId => DesignMotionTrace, compose
);

crate::ids::id_type!(
    /// Identifies a contact set.
    ContactSetId => DesignContactSet, compose
);

crate::ids::id_type!(
    /// Identifies the configuration rules of a scope.
    ConfigurationRulesId => DesignConfigurationRules, compose
);

crate::ids::id_type!(
    /// Identifies a constraint of a spatial sketch.
    SpatialSketchConstraintId => DesignSpatialSketchConstraint
);

crate::ids::id_type!(
    /// Identifies a manufacturing setup.
    SetupId => ProcessSetup
);

crate::ids::id_type!(
    /// Identifies a manufacturing operation.
    OperationId => ProcessOperation
);

crate::ids::id_type!(
    /// Identifies a machining feature.
    MachiningFeatureId => ProcessFeature
);

crate::ids::id_type!(
    /// Identifies a cutting tool.
    ToolId => ProcessTool
);

crate::ids::id_type!(
    /// Identifies a tool preset.
    PresetId => ProcessPreset
);

crate::ids::id_type!(
    /// Identifies a machine.
    MachineId => ProcessMachine
);

crate::ids::id_type!(
    /// Identifies an NC program.
    ProgramId => ProcessProgram
);

crate::ids::id_type!(
    /// Identifies a group of manufacturing operations.
    ProcessGroupId => ProcessGroup
);

crate::ids::id_type!(
    /// Identifies a process parameter.
    ProcessParameterId => ProcessParameter
);

crate::ids::id_type!(
    /// Identifies a toolpath.
    ToolpathId => ProcessToolpath
);

crate::ids::id_type!(
    /// Identifies a process state: the stock of a setup at one position.
    ProcessStateId => ProcessState
);

crate::ids::id_type!(
    /// Identifies a design feature.
    FeatureId => DesignFeature, compose, key
);

crate::ids::id_type!(
    /// Identifies a neutral design configuration.
    ConfigurationId => DesignConfiguration, compose
);

crate::ids::id_type!(
    /// Identifies a neutral design parameter.
    ParameterId => DesignParameter, compose, key
);

crate::ids::id_type!(
    /// Identifies a neutral planar sketch.
    SketchId => DesignSketch, compose
);

crate::ids::id_type!(
    /// Identifies solved geometry in a sketch.
    SketchEntityId => DesignSketchEntity, compose
);

crate::ids::id_type!(
    /// Identifies a neutral spatial sketch.
    SpatialSketchId => DesignSpatialSketch, compose
);

crate::ids::id_type!(
    /// Identifies solved geometry in a spatial sketch.
    SpatialSketchEntityId => DesignSpatialSketchEntity, compose
);

crate::ids::id_type!(
    /// Identifies a geometric sketch constraint.
    SketchConstraintId => DesignSketchConstraint, compose
);

crate::ids::id_type!(
    /// Stable spreadsheet identity.
    SpreadsheetId => DesignSpreadsheet, compose
);
