// SPDX-License-Identifier: Apache-2.0
//! Program-settings, tracker, browser, and internal sentinel classes that no
//! domain module models as building geometry, families, or drawings.
//!
//! All such classes receive one common, named loss report instead of inflating
//! unread-class noise.

/// Returns `true` when `class_name` is a program-settings, cache, tracker,
/// warning, or internal sentinel class with no domain element role.
pub(crate) fn is_settings_only_class(class_name: &str) -> bool {
    if class_name.starts_with("<tag:") {
        return true;
    }
    matches!(
        class_name,
        "ReactionsUpToDateElem"
            | "ExternalParamLock"
            | "CopyWatchProperties"
            | "PostedWarningElem"
            | "DaylightSourceIdSet"
            | "Hub"
            | "CableTraySizesElem"
            | "PenWidthTableElem"
            | "NumberingSchema"
            | "BrowserOrganization"
            | "ViewNavigationToolSettings"
            | "WatchElem"
            | "DivisionRule"
            | "ModelGraphicsStyle"
            | "NestedFamSymRefElem"
            | "BuildingOperatingYearSchedule"
            | "PanelScheduleTemplate"
            | "SunAndShadowSettings"
            | "SunAnnotationElem"
            | "ColorFillSchema"
            | "ColorFillSymbol"
            | "SketchGrid"
            | "CalloutTag"
            | "SectionAttributes"
            | "InteriorElevAttributes"
            | "ReferenceViewerAttributes"
            | "ViewReferencing"
            | "RevisionCloudAttr"
            | "RevisionNumberingSequence"
            | "GridAttributes"
            | "RepeatingDetailAttributes"
            | "ContourLabelingAttributes"
            | "ContourSpacingElem"
            | "LeaderStyle"
            | "DrawOrder3dElem"
            | "DBViewProject"
            | "DBViewType"
            | "DBViewTypeAreaPlan"
            | "DBViewTypesForNewLevel"
            | "DBViewInfo"
            | "DBViewInfoForPreview"
            | "ViewSheetSet"
            | "MultiReferenceAnnotationType"
            | "TimeDatePlaceElement"
            | "AccuRenderEnvElement"
            | "LegendComponentGRepHolder"
    ) || class_name.ends_with("Tracker")
        || class_name.ends_with("Settings")
        || class_name.ends_with("SettingsElem")
        || class_name.ends_with("SettingsElement")
        || class_name.ends_with("SettingsData")
        || class_name.ends_with("Manager")
        || class_name.ends_with("Cache")
}
