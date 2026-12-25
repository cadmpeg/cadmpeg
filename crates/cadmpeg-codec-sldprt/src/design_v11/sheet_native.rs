// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::report::loss::LossNote;

use super::break_corner;
use super::sheet_metal::restate_native;
use crate::classification::{native_object_class, NativeClassKind};
use crate::loss::SldprtLossCode;
use crate::records::{self, FeatureHistory};

/// The class of a body's sheet-metal record.
const BODY_CLASS: &str = "moSheetMetal_c";
/// The class of a flat pattern's flattened bend.
const FLATTEN_CLASS: &str = "moUiBend_c";
/// The class of a base flange.
const BASE_FLANGE_CLASS: &str = "moSMBaseFlange_c";
/// The source kind name of a break corner.
const BREAK_CORNER_KIND: &str = "break_corner";
/// The type token of a base flange that the source adds to an existing sheet.
const TAB_TOKEN: &str = "Tab";

/// The classes of a flat pattern: a body's and the template's.
const FLAT_PATTERN_CLASSES: [&str; 2] = ["moFlatPattern_c", "moTemplateFlatPattern_c"];

/// The source kind name of a sheet-metal class whose operands no stored file settles.
fn class_kind(class: &str) -> Option<&'static str> {
    Some(match class {
        BODY_CLASS | "moTemplateSheetMetal_c" => "sheet_metal",
        FLATTEN_CLASS => "flatten_bend",
        "moSMBaseFlange_c" => "base_flange",
        "moEdgeFlange_c" => "edge_flange",
        "moSMMiteredFlange_c" => "miter_flange",
        "moTemplateFlatPattern_c" => "flat_pattern",
        "moOneBend_c" => "bend",
        "moSketchBend_c" => "sketched_bend",
        "moSM3dBend_c" => "sketched_bend_3d",
        "moUnFold_c" => "unfold",
        "moFold_c" => "fold",
        "moHem_c" => "hem",
        break_corner::CLASS => BREAK_CORNER_KIND,
        "moCornerFeat_c" => "corner",
        "moCornerRelief_c" => "corner_relief",
        "moWeldCornerFeat_c" => "welded_corner",
        "moSolidToSheetMetal_c" | "moCompSheetmetalFeat_c" => "convert",
        "moFormToolInstance_c" => "form_tool",
        _ => return None,
    })
}

/// The part of a flattened bend's type token before the bend's name.
fn flatten_prefix(kind: &str) -> Option<&str> {
    kind.find('<').map(|at| &kind[..at])
}

/// The source kind name of `record`, a sheet-metal record of `history`. A record whose class is
/// unbound takes the kind of a classed record of the same history: a body record shares the type
/// token of a `moSheetMetal_c` record, a flat pattern the type token that only
/// `moFlatPattern_c` and `moTemplateFlatPattern_c` records of the history bear, a flattened bend the token prefix of a `moUiBend_c`
/// record, and a record of the type token `Tab` in a history with a `moSMBaseFlange_c` record is
/// a base flange added to an existing sheet.
fn kind_of(record: &records::Feature, history: &[records::Feature]) -> Option<&'static str> {
    if let Some(class) = record.input_class.as_deref() {
        return class_kind(class);
    }
    let classed = |class: &'static str| {
        history
            .iter()
            .filter(move |other| other.input_class.as_deref() == Some(class))
    };
    if classed(BODY_CLASS).any(|other| other.kind == record.kind) {
        return Some("sheet_metal");
    }
    if token_names(record, history, |class| {
        FLAT_PATTERN_CLASSES.contains(&class)
    }) {
        return Some("flat_pattern");
    }
    if record.kind == TAB_TOKEN && classed(BASE_FLANGE_CLASS).next().is_some() {
        return Some("base_flange");
    }
    let prefix = flatten_prefix(&record.kind)?;
    classed(FLATTEN_CLASS)
        .any(|other| flatten_prefix(&other.kind) == Some(prefix))
        .then_some("flatten_bend")
}

/// Whether records of `history` with the type token of `record` have a class, and `names` holds for
/// each such class.
fn token_names(
    record: &records::Feature,
    history: &[records::Feature],
    names: impl Fn(&str) -> bool,
) -> bool {
    let mut classes = history
        .iter()
        .filter(|other| other.kind == record.kind)
        .filter_map(|other| other.input_class.as_deref())
        .peekable();
    classes.peek().is_some() && classes.all(names)
}

/// Whether `record` of `history` keeps the state of a sheet or of its flat pattern, or is a node of
/// the feature tree, such as a cut list or a folder of transformed sketches. Such a record changes
/// no body.
pub(super) fn is_bookkeeping(record: &records::Feature, history: &[records::Feature]) -> bool {
    let is_tree_node =
        |class: &str| matches!(native_object_class(class), NativeClassKind::TreeNode(_));
    matches!(
        kind_of(record, history),
        Some("sheet_metal" | "flat_pattern")
    ) || record
        .input_class
        .as_deref()
        .map_or_else(|| token_names(record, history, is_tree_node), is_tree_node)
}

pub(super) fn is_flat_record(record: &records::Feature, history: &[records::Feature]) -> bool {
    record
        .input_class
        .as_deref()
        .is_some_and(|class| FLAT_PATTERN_CLASSES.contains(&class))
        || (record.input_class.is_none() && kind_of(record, history) == Some("flat_pattern"))
}

/// States each sheet-metal feature that keeps its native operation as a sheet-metal operation of
/// its source kind (`SheetMetalKind::Native`), with its native values. `corners_unproven` states
/// what each break corner lacks.
pub(super) fn project(
    features: &mut [Feature],
    histories: &[FeatureHistory],
    corners_unproven: &BTreeMap<FeatureId, &'static str>,
    losses: &mut Vec<LossNote>,
) {
    let mut stated = Vec::new();
    for history in histories {
        for record in &history.features {
            let Some(kind) = kind_of(record, &history.features) else {
                continue;
            };
            let Some(feature) = super::sole_feature_of_record(features, record.id.as_str()) else {
                continue;
            };
            if state(&mut feature.definition.operation, kind) {
                if kind == BREAK_CORNER_KIND {
                    let reason = corners_unproven
                        .get(&feature.id)
                        .copied()
                        .unwrap_or("its record is not read");
                    losses.push(SldprtLossCode::DesignSheetBreakCornerUnproven.note(format!(
                        "{}: the break corner keeps its source kind and its native values, as \
                         {reason}",
                        feature.id.as_str()
                    )));
                } else {
                    stated.push(feature.id.as_str().to_owned());
                }
            }
        }
    }
    if !stated.is_empty() {
        losses.push(SldprtLossCode::DesignSheetKindNative.note(format!(
            "{} sheet-metal features state their source kind, as no stored file settles their \
             operands and the shape they make; their native values are kept: {}",
            stated.len(),
            stated.join(", ")
        )));
    }
}

fn state(operation: &mut FeatureOperation, kind: &str) -> bool {
    if !matches!(operation, FeatureOperation::Native { marker: None, .. }) {
        return false;
    }
    let Some(kind) = NonBlankString::new(format!("sldprt:{kind}")) else {
        return false;
    };
    restate_native(operation, SheetMetalKind::Native(kind))
}

#[cfg(test)]
mod tests {
    use crate::test_support::history::bare_feature;
    use crate::test_support::history::history;

    use super::{kind_of, state};
    use crate::records::Feature as Record;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;

    fn record(id: u32, kind: &str, class: Option<&str>) -> Record {
        Record {
            ordinal: id,
            name: format!("Name{id}"),
            kind: kind.into(),
            input_class: class.map(str::to_owned),
            ..bare_feature(&format!("sldprt:history:feature#{id}"))
        }
    }

    #[test]
    fn a_classless_record_takes_the_kind_of_a_classed_sibling() {
        let history = history(vec![
            record(1, "Localized", Some("moSheetMetal_c")),
            record(2, "Localized", None),
            record(3, "Flatten-<Bend1>", Some("moUiBend_c")),
            record(4, "Flatten-<Bend2>", None),
            record(5, "Other", None),
            record(6, "Base-Flange", Some("moSMBaseFlange_c")),
            record(7, "Boss", Some("moExtrusion_c")),
            record(8, "Tab", None),
        ]);
        let kinds = history
            .features
            .iter()
            .map(|record| kind_of(record, &history.features))
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            [
                Some("sheet_metal"),
                Some("sheet_metal"),
                Some("flatten_bend"),
                Some("flatten_bend"),
                None,
                Some("base_flange"),
                None,
                Some("base_flange"),
            ]
        );
        let alone = super::FeatureHistory {
            features: vec![record(1, "Tab", None)],
            ..history
        };
        assert_eq!(kind_of(&alone.features[0], &alone.features), None);
    }

    #[test]
    fn a_record_of_a_sheet_state_or_a_tree_node_is_bookkeeping_under_any_type_token() {
        let history = history(vec![
            record(1, "Localized-1", Some("moTemplateSheetMetal_c")),
            record(2, "Localized-2", Some("moCutListFolder_c")),
            record(3, "Localized-2", None),
            record(4, "Localized-3", Some("moFoldUpDownSketchFolder_c")),
            record(5, "Localized-4", Some("moEdgeFlange_c")),
            record(6, "Localized-4", None),
            record(7, "Localized-5", None),
        ]);
        let told = |record| super::is_bookkeeping(record, &history.features);
        assert_eq!(
            history.features.iter().map(told).collect::<Vec<_>>(),
            [true, true, true, true, false, false, false]
        );
    }

    #[test]
    fn a_classless_record_is_a_flat_pattern_where_only_flat_pattern_classes_bear_its_token() {
        let kinds = |classes: &[&str]| {
            let mut features = vec![record(1, "Localized", None)];
            features.extend(
                (2_u32..)
                    .zip(classes)
                    .map(|(id, class)| record(id, "Localized", Some(class))),
            );
            let history = history(features);
            kind_of(&history.features[0], &history.features)
        };
        let flat = Some("flat_pattern");
        assert_eq!(kinds(&["moFlatPattern_c", "moTemplateFlatPattern_c"]), flat);
        assert_eq!(kinds(&["moTemplateFlatPattern_c"]), flat);
        assert_eq!(kinds(&["moFlatPattern_c", "moRefPlane_c"]), None);
        assert_eq!(kinds(&[]), None);
    }

    #[test]
    fn a_native_operation_becomes_a_sheet_metal_operation_of_its_source_kind() {
        let options = [(
            cadmpeg_ir::codec_name!("sldprt:D1"),
            cadmpeg_ir::design::options::NativeOption::Bool(
                cadmpeg_ir::design::dimension::Dimension::Literal(true),
            ),
        )]
        .into_iter()
        .collect::<cadmpeg_ir::design::options::NativeOptions>();
        let mut operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("sldprt:Edge-Flange"),
            marker: None,
            native_options: options.clone(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        };
        assert!(state(&mut operation, "edge_flange"));
        let FeatureOperation::SheetMetal(sheet) = &operation else {
            panic!("sheet metal: {operation:?}")
        };
        assert!(
            matches!(&sheet.kind, SheetMetalKind::Native(kind) if kind.as_str() == "sldprt:edge_flange")
        );
        assert_eq!(sheet.native_options, options);
        assert!(!state(&mut operation, "edge_flange"));
    }
}
