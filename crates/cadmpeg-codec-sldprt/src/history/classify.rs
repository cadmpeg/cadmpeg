// SPDX-License-Identifier: Apache-2.0
//! Feature-family, input-class, and history-record classifiers.

use crate::classification::{
    classify, classify_type_token, classify_xml_element, native_object_class,
    principal_plane_with_siblings, FeatureClass, NativeClassKind, TreeNodeRole,
};
use crate::records::{Feature, FeatureContent};
use cadmpeg_ir::design::options::BooleanOp;
use std::cell::OnceCell;
use std::collections::HashMap;

use crate::history::literals::parse_dimension_length_mm;
use crate::records::FeatureSource;

pub(super) fn is_custom_property(feature: &Feature) -> bool {
    feature.xml_tag.eq_ignore_ascii_case("CustomProperty")
}

pub(super) fn is_note(feature: &Feature) -> bool {
    feature.xml_tag.eq_ignore_ascii_case("Note")
        && feature.kind.eq_ignore_ascii_case("Note")
        && feature.text.as_ref().is_some_and(|text| !text.is_empty())
        && feature.parameters.is_empty()
        && feature.properties.is_empty()
}

fn is_attribute_definition(feature: &Feature) -> bool {
    feature.input_class.is_none()
        && feature.source_id == Some(FeatureSource::Reserved)
        && feature.xml_tag.eq_ignore_ascii_case("Feature")
        && feature.kind.eq_ignore_ascii_case("Attribute-Definition")
        && !feature.name.is_empty()
}

/// Recognizes the metadata records of one history. A classless reserved
/// record is metadata when one of the history's attributes is named after it.
pub(crate) struct HistoryMetadata<'a> {
    attribute_names: Vec<&'a str>,
}

impl<'a> HistoryMetadata<'a> {
    pub(crate) fn new(features: &'a [Feature]) -> Self {
        let mut attribute_names = features
            .iter()
            .filter(|candidate| candidate.input_class.as_deref() == Some("moAttribute_c"))
            .map(|candidate| candidate.name.as_str())
            .collect::<Vec<_>>();
        attribute_names.sort_unstable();
        Self { attribute_names }
    }

    pub(crate) fn contains(&self, feature: &Feature) -> bool {
        if is_custom_property(feature)
            || is_note(feature)
            || is_attribute_definition(feature)
            || matches!(
                feature.input_class.as_deref(),
                Some("moAlignGroup_c" | "moAttribute_c" | "moConfigCommentsFolder_c")
            )
        {
            return true;
        }
        feature.input_class.is_none()
            && feature.source_id == Some(FeatureSource::Reserved)
            && !feature.name.is_empty()
            && self.has_attribute_starting_with(&feature.name)
    }

    fn has_attribute_starting_with(&self, prefix: &str) -> bool {
        let first_not_below = self.attribute_names.partition_point(|name| *name < prefix);
        self.attribute_names
            .get(first_not_below)
            .is_some_and(|name| name.starts_with(prefix))
    }
}

#[cfg(test)]
pub(crate) fn feature_tree_node_role(
    feature: &Feature,
    history_features: &[Feature],
) -> Option<TreeNodeRole> {
    HistoryRoles::new(history_features).role(feature)
}

pub(crate) struct HistoryRoles<'a> {
    features: &'a [Feature],
    layout: OnceCell<Option<FeatureManagerLayout>>,
}

impl<'a> HistoryRoles<'a> {
    pub(crate) fn new(features: &'a [Feature]) -> Self {
        Self {
            features,
            layout: OnceCell::new(),
        }
    }

    pub(crate) fn role(&self, feature: &Feature) -> Option<TreeNodeRole> {
        let history_features = self.features;
        reserved_feature_tree_node_role(feature, self)
            .or_else(|| native_object_class(feature.input_class.as_deref()?).tree_node())
            .or_else(|| scene_type_role(feature))
            .or_else(|| folder_type_role(feature))
            .or_else(|| equation_container_role(feature))
            .or_else(|| cut_list_quantity_role(feature, history_features))
            .or_else(|| mate_reference_role(feature, history_features))
    }

    pub(crate) fn scene_role_is_assumed(&self, feature: &Feature) -> bool {
        scene_type_role(feature).is_some()
            && reserved_feature_tree_node_role(feature, self).is_none()
    }
}

/// Whether only the type token of `feature` gives it a light role: no reserved
/// source id and no bound class states one.
#[cfg(test)]
pub(crate) fn scene_role_is_assumed(feature: &Feature, history_features: &[Feature]) -> bool {
    HistoryRoles::new(history_features).scene_role_is_assumed(feature)
}

/// The light role that the type token of a classless, empty record names.
fn scene_type_role(feature: &Feature) -> Option<TreeNodeRole> {
    if !classless_builtin_node(feature) || !feature.xml_tag.eq_ignore_ascii_case("Feature") {
        return None;
    }
    let token = feature.kind.trim_end_matches(|c: char| c.is_ascii_digit());
    match token {
        "Ambient" | "AmbientLight" | "Umgebung" => Some(TreeNodeRole::AmbientLight),
        "Directional" | "DirectionalLight" | "DirectionLight" | "Gerichtet" => {
            Some(TreeNodeRole::DirectionalLight)
        }
        "Point" | "PointLight" | "Punkt" => Some(TreeNodeRole::PointLight),
        "Spot" | "SpotLight" => Some(TreeNodeRole::SpotLight),
        _ => None,
    }
}

/// The role of a classless, empty record whose type token names a tree folder.
///
/// The source writes the materials token in every display language.
fn folder_type_role(feature: &Feature) -> Option<TreeNodeRole> {
    if !classless_builtin_node(feature) || !feature.xml_tag.eq_ignore_ascii_case("Feature") {
        return None;
    }
    match feature.kind.as_str() {
        "SOLIDWORKS Materials" => Some(TreeNodeRole::Materials),
        "Lights and Cameras" => Some(TreeNodeRole::LightsAndCameras),
        "Exploded Views" => Some(TreeNodeRole::ExplodedViews),
        _ => None,
    }
}

/// Keywords element of the count that a cut-list item holds.
const CUT_LIST_QUANTITY_ELEMENT: &str = "Quantity";

/// The count node nested in a cut-list item: a `Quantity` element whose tree
/// parent is a cut-list item. It holds a count as text and models nothing.
fn cut_list_quantity_role(feature: &Feature, history_features: &[Feature]) -> Option<TreeNodeRole> {
    if !feature
        .xml_tag
        .eq_ignore_ascii_case(CUT_LIST_QUANTITY_ELEMENT)
        || feature.input_class.is_some()
    {
        return None;
    }
    let parent = feature.tree_parent_record_id()?;
    history_features
        .iter()
        .find(|candidate| candidate.id == parent)
        .and_then(|parent| native_object_class(parent.input_class.as_deref()?).tree_node())
        .filter(|role| *role == TreeNodeRole::CutListItem)
        .map(|_| TreeNodeRole::CutListQuantity)
}

/// Keywords type token of the node that opens a mate-reference group.
const MATE_REFERENCES_TOKEN: &str = "MateReferences";

/// Suffix of the name of the folder that closes a group of nodes.
const END_TAG_SUFFIX: &str = "___EndTag___";

/// The node of the mate-reference group that `feature` belongs to.
///
/// The group is a classless opening node of type `MateReferences`, the
/// classless folder next in order whose name is the opener's name and the end
/// tag, and the classless node written just before the opener. None of them
/// holds a parameter, a property, or text.
fn mate_reference_role(feature: &Feature, history_features: &[Feature]) -> Option<TreeNodeRole> {
    if !classless_builtin_node(feature) || !feature.xml_tag.eq_ignore_ascii_case("Feature") {
        return None;
    }
    let sibling = |ordinal: Option<u32>| {
        let ordinal = ordinal?;
        history_features
            .iter()
            .find(|candidate| candidate.ordinal == ordinal)
    };
    let opens_group = |node: &Feature| {
        classless_builtin_node(node)
            && node.kind == MATE_REFERENCES_TOKEN
            && sibling(node.ordinal.checked_add(1)).is_some_and(|closer| {
                classless_builtin_node(closer)
                    && closer.kind == "Folder"
                    && closer.name.strip_suffix(END_TAG_SUFFIX) == Some(node.name.as_str())
            })
    };
    let before = sibling(feature.ordinal.checked_sub(1));
    let after = sibling(feature.ordinal.checked_add(1));
    (opens_group(feature)
        || (feature.kind == "Folder" && before.is_some_and(opens_group))
        || after.is_some_and(opens_group))
    .then_some(TreeNodeRole::MateReferences)
}

/// Keywords operation-family token of the equations container.
const EQUATION_DRIVEN_TOKEN: &str = "EquationDriven";

/// The equations container identified by its Keywords operation-family token.
///
/// The token is a role code: it identifies the container without a native class
/// or a reserved source identifier.
fn equation_container_role(feature: &Feature) -> Option<TreeNodeRole> {
    (feature.input_class.is_none()
        && feature.xml_tag.eq_ignore_ascii_case("Feature")
        && feature.kind.eq_ignore_ascii_case(EQUATION_DRIVEN_TOKEN))
    .then_some(TreeNodeRole::Equations)
}

fn reserved_feature_tree_node_role(
    feature: &Feature,
    roles: &HistoryRoles<'_>,
) -> Option<TreeNodeRole> {
    if !classless_builtin_node(feature) {
        return None;
    }
    if feature.xml_tag.eq_ignore_ascii_case("Feature") && feature.name.is_empty() {
        // The two nodes that the source leaves unnamed, whatever the layout.
        return feature.source_id.map(|source| match source.value() {
            Some(_) => TreeNodeRole::ExplodedViews,
            None => TreeNodeRole::SheetMetal,
        });
    }
    let history_features = roles.features;
    let layout = (*roles
        .layout
        .get_or_init(|| feature_manager_layout(history_features)))?;
    let source = feature.source_id?.value();
    match (layout, feature.xml_tag.as_str(), source) {
        (FeatureManagerLayout::Current, tag, Some(1)) if tag.eq_ignore_ascii_case("Feature") => {
            Some(TreeNodeRole::Annotations)
        }
        (FeatureManagerLayout::Current, tag, Some(5)) if tag.eq_ignore_ascii_case("Sketch") => {
            Some(TreeNodeRole::ModelOrigin)
        }
        (FeatureManagerLayout::Current, tag, Some(6)) if tag.eq_ignore_ascii_case("Feature") => {
            Some(TreeNodeRole::LightsAndCameras)
        }
        (FeatureManagerLayout::Current, tag, Some(12)) if tag.eq_ignore_ascii_case("Feature") => {
            Some(TreeNodeRole::AmbientLight)
        }
        (FeatureManagerLayout::Current, tag, Some(13..=15))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::DirectionalLight)
        }
        (FeatureManagerLayout::Legacy, tag, Some(2)) if tag.eq_ignore_ascii_case("Feature") => {
            Some(TreeNodeRole::LightsAndCameras)
        }
        (FeatureManagerLayout::Legacy, tag, Some(7)) if tag.eq_ignore_ascii_case("Feature") => {
            Some(TreeNodeRole::AmbientLight)
        }
        (FeatureManagerLayout::Legacy, tag, Some(8)) if tag.eq_ignore_ascii_case("Feature") => {
            Some(TreeNodeRole::DirectionalLight)
        }
        (
            FeatureManagerLayout::LightsAtSix | FeatureManagerLayout::FoldersAtSeven,
            tag,
            Some(6),
        ) if tag.eq_ignore_ascii_case("Feature") => Some(TreeNodeRole::LightsAndCameras),
        (FeatureManagerLayout::LightsAtSix, tag, Some(7))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::AmbientLight)
        }
        (FeatureManagerLayout::LightsAtSix, tag, Some(8))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::DirectionalLight)
        }
        (FeatureManagerLayout::FoldersAtSeven, tag, Some(10))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::AmbientLight)
        }
        (FeatureManagerLayout::FoldersAtSeven, tag, Some(11 | 12))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::DirectionalLight)
        }
        (FeatureManagerLayout::OriginAtSix, tag, Some(2))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::LightsAndCameras)
        }
        (FeatureManagerLayout::OriginAtSix, tag, Some(7))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::AmbientLight)
        }
        (FeatureManagerLayout::OriginAtSix, tag, Some(8))
            if tag.eq_ignore_ascii_case("Feature") =>
        {
            Some(TreeNodeRole::DirectionalLight)
        }
        (_, tag, _)
            if tag.eq_ignore_ascii_case("Feature")
                && repeated_builtin_node_kind(
                    feature,
                    history_features,
                    layout,
                    TreeNodeRole::AmbientLight,
                ) =>
        {
            Some(TreeNodeRole::AmbientLight)
        }
        (_, tag, _)
            if tag.eq_ignore_ascii_case("Feature")
                && repeated_builtin_node_kind(
                    feature,
                    history_features,
                    layout,
                    TreeNodeRole::DirectionalLight,
                ) =>
        {
            Some(TreeNodeRole::DirectionalLight)
        }
        (_, tag, None) if tag.eq_ignore_ascii_case("Feature") => Some(TreeNodeRole::SheetMetal),
        _ => None,
    }
}

pub(super) fn classless_builtin_node(feature: &Feature) -> bool {
    feature.input_class.is_none() && builtin_node_payload(feature)
}

fn builtin_node_payload(feature: &Feature) -> bool {
    feature.parameters.is_empty()
        && feature.dimension_properties.is_empty()
        && feature.properties.is_empty()
        && feature.text.is_none()
        && feature.content.is_empty()
}

fn classless_or_scene_builtin_node(feature: &Feature) -> bool {
    builtin_node_payload(feature)
        && feature.input_class.as_deref().is_none_or(|class| {
            matches!(
                native_object_class(class).tree_node(),
                Some(
                    TreeNodeRole::AmbientLight
                        | TreeNodeRole::DirectionalLight
                        | TreeNodeRole::LightsAndCameras
                        | TreeNodeRole::PointLight
                        | TreeNodeRole::SpotLight
                )
            )
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeatureManagerLayout {
    OriginAtSix,
    LightsAtSix,
    FoldersAtSeven,
    Legacy,
    Current,
}

fn feature_manager_layout(features: &[Feature]) -> Option<FeatureManagerLayout> {
    let matches_roster = |roster: &[(u32, &str)]| {
        roster.iter().all(|(source, class)| {
            let mut matches = features.iter().filter(|feature| {
                feature.source_value() == Some(*source)
                    && feature.input_class.as_deref() == Some(*class)
            });
            matches.next().is_some() && matches.next().is_none()
        })
    };
    let matches_builtin_sources = |sources: &[u32]| {
        sources.iter().all(|source| {
            let mut matches = features.iter().filter(|feature| {
                feature.source_value() == Some(*source) && classless_or_scene_builtin_node(feature)
            });
            matches.next().is_some() && matches.next().is_none()
        })
    };
    let legacy = matches_roster(&[
        (6, "moOriginProfileFeature_c"),
        (9, "moSurfaceBodyFolder_c"),
        (10, "moSolidBodyFolder_c"),
        (12, "moDocsFolder_c"),
        (13, "moCommentsFolder_c"),
    ]);
    let current = matches_roster(&[
        (7, "moDocsFolder_c"),
        (8, "moCommentsFolder_c"),
        (9, "moSolidBodyFolder_c"),
        (10, "moSurfaceBodyFolder_c"),
    ]);
    let default_frame = matches_roster(&[
        (1, "moDetailCabinet_c"),
        (2, "moRefPlane_c"),
        (3, "moRefPlane_c"),
        (4, "moRefPlane_c"),
        (5, "moOriginProfileFeature_c"),
    ]);
    let origin_at_six = matches_roster(&[
        (1, "moDetailCabinet_c"),
        (3, "moRefPlane_c"),
        (4, "moRefPlane_c"),
        (5, "moRefPlane_c"),
        (6, "moOriginProfileFeature_c"),
    ]) && (matches_builtin_sources(&[2, 7, 8])
        || matches_roster(&[(9, "moSurfaceBodyFolder_c"), (10, "moSolidBodyFolder_c")]))
        && !legacy;
    let lights_at_six = default_frame && matches_builtin_sources(&[6, 7, 8]);
    let folders_at_seven = default_frame
        && matches_roster(&[(7, "moSolidBodyFolder_c"), (8, "moSurfaceBodyFolder_c")])
        && matches_builtin_sources(&[6, 10, 11, 12]);
    let mut layouts = [
        (origin_at_six, FeatureManagerLayout::OriginAtSix),
        (lights_at_six, FeatureManagerLayout::LightsAtSix),
        (folders_at_seven, FeatureManagerLayout::FoldersAtSeven),
        (legacy, FeatureManagerLayout::Legacy),
        (current, FeatureManagerLayout::Current),
    ]
    .into_iter()
    .filter_map(|(matches, layout)| matches.then_some(layout));
    let layout = layouts.next()?;
    layouts.next().is_none().then_some(layout)
}

fn repeated_builtin_node_kind(
    feature: &Feature,
    features: &[Feature],
    layout: FeatureManagerLayout,
    role: TreeNodeRole,
) -> bool {
    let reserved_source = match (layout, role) {
        (
            FeatureManagerLayout::OriginAtSix | FeatureManagerLayout::LightsAtSix,
            TreeNodeRole::AmbientLight,
        ) => 7,
        (
            FeatureManagerLayout::OriginAtSix | FeatureManagerLayout::LightsAtSix,
            TreeNodeRole::DirectionalLight,
        ) => 8,
        (FeatureManagerLayout::FoldersAtSeven, TreeNodeRole::AmbientLight) => 10,
        (FeatureManagerLayout::FoldersAtSeven, TreeNodeRole::DirectionalLight) => 11,
        (FeatureManagerLayout::Legacy, TreeNodeRole::AmbientLight) => 7,
        (FeatureManagerLayout::Legacy, TreeNodeRole::DirectionalLight) => 8,
        (FeatureManagerLayout::Current, TreeNodeRole::AmbientLight) => 12,
        (FeatureManagerLayout::Current, TreeNodeRole::DirectionalLight) => 13,
        _ => return false,
    };
    let mut anchors = features.iter().filter(|candidate| {
        candidate.source_value() == Some(reserved_source)
            && classless_or_scene_builtin_node(candidate)
    });
    let Some(anchor) = anchors.next() else {
        return false;
    };
    anchors.next().is_none() && !anchor.kind.is_empty() && feature.kind == anchor.kind
}

pub(super) fn feature_family(feature: &Feature, family: &str) -> bool {
    feature.xml_tag.eq_ignore_ascii_case(family)
        || feature.kind.eq_ignore_ascii_case(family)
        || classify_type_token(family)
            .or_else(|| classify_xml_element(family))
            .is_some_and(|expected| classify(feature) == Some(expected))
}

pub(super) fn feature_input_class(feature: &Feature, class: NativeClassKind) -> bool {
    feature.input_class.as_deref().map(native_object_class) == Some(class)
}

pub(super) fn is_fillet(feature: &Feature) -> bool {
    classify(feature) == Some(FeatureClass::Fillet)
}

pub(super) fn is_chamfer(feature: &Feature) -> bool {
    classify(feature) == Some(FeatureClass::Chamfer)
}

pub(super) fn is_extrude(feature: &Feature) -> bool {
    classify(feature) == Some(FeatureClass::Extrude)
}

/// The sole distinct Keywords dimension of a feature.
pub(crate) fn source_depth(feature: &Feature) -> Option<&str> {
    let mut source_dimensions = feature.content.iter().filter_map(|content| match content {
        FeatureContent::Dimension(name) => Some(name.as_str()),
        FeatureContent::Feature(_) | FeatureContent::Text(_) => None,
    });
    source_dimensions
        .next()
        .filter(|first| source_dimensions.all(|name| name == *first))
}

/// The classless Keywords `Extrusion` element.
pub(crate) fn is_legacy_history_extrusion(feature: &Feature) -> bool {
    feature.input_class.is_none()
        && feature.xml_tag.eq_ignore_ascii_case("Extrusion")
        && source_depth(feature).is_some()
}

/// Whether the classless Keywords `Extrusion` element `feature` joins because
/// one of `candidates` is an earlier sketch.
pub(crate) fn joins_by_default<'a>(
    feature: &Feature,
    candidates: impl IntoIterator<Item = &'a Feature>,
) -> bool {
    let id = |source: FeatureSource| source.value().map_or(-1_i64, i64::from);
    is_legacy_history_extrusion(feature)
        && feature.source_id.is_some_and(|source| {
            candidates.into_iter().any(|candidate| {
                candidate
                    .source_id
                    .is_some_and(|earlier| id(earlier) < id(source))
                    && classify(candidate) == Some(FeatureClass::Sketch)
                    && candidate.input_class.as_deref() != Some("moOriginProfileFeature_c")
            })
        })
}

pub(crate) fn extrude_feature_op(feature: &Feature) -> Option<BooleanOp> {
    // The native cut class is authoritative over the localized
    // Keywords type token. A localized BossExtrude token can remain on a
    // feature whose feature-input object is the cut class.
    (feature.input_class.as_deref() == Some("moCut_c"))
        .then_some(BooleanOp::Cut)
        .or_else(|| extrude_op(&feature.kind))
}

pub(super) fn is_offset_plane(feature: &Feature) -> bool {
    classify(feature) == Some(FeatureClass::ReferencePlane)
        && feature
            .parameters
            .get("D1")
            .and_then(|value| parse_dimension_length_mm(value))
            .is_some()
}

pub(crate) fn principal_plane_in_history(
    feature: &Feature,
    features_by_source: &HashMap<FeatureSource, &Feature>,
    history_features: &[Feature],
) -> Option<crate::classification::PrincipalPlane> {
    use crate::classification::PrincipalPlane;

    if let Some(plane) = principal_plane_with_siblings(feature, history_features) {
        return Some(plane);
    }
    let legacy_shape = |record: &Feature| {
        record.input_class.is_none()
            && record.xml_tag.eq_ignore_ascii_case("Feature")
            && record.parameters.is_empty()
            && record.properties.is_empty()
            && !record.kind.is_empty()
    };
    let source_triplet = [2, 3, 4].map(|source| {
        FeatureSource::from_value(source)
            .and_then(|source| features_by_source.get(&source).copied())
    });
    if let [Some(front), Some(top), Some(right)] = source_triplet {
        if [front, top, right].into_iter().all(legacy_shape)
            && front.kind == top.kind
            && front.kind == right.kind
        {
            return match feature.source_value() {
                Some(2) => Some(PrincipalPlane::Front),
                Some(3) => Some(PrincipalPlane::Top),
                Some(4) => Some(PrincipalPlane::Right),
                _ => None,
            };
        }
    }

    // Only idless plane candidates can match the fallback triplet.
    if !history_features.iter().any(|record| {
        record.id == feature.id
            && record.source_id.is_none()
            && record.tree_parent.is_none()
            && record.parameters.is_empty()
            && record
                .input_class
                .as_deref()
                .is_none_or(|class| native_object_class(class) == NativeClassKind::ReferencePlane)
    }) {
        return None;
    }
    let mut source_features = history_features.iter().collect::<Vec<_>>();
    source_features.sort_by_key(|feature| feature.source_ordinal());
    let mut triplets = source_features.windows(4).filter_map(|records| {
        let [front, top, right, successor] = records else {
            return None;
        };
        let triplet = [front, top, right];
        if !triplet.into_iter().all(|record| {
            record.xml_tag.eq_ignore_ascii_case("Feature")
                && record.parameters.is_empty()
                && !record.kind.is_empty()
                && match record.input_class.as_deref() {
                    Some(class) => native_object_class(class) == NativeClassKind::ReferencePlane,
                    None => record.properties.is_empty(),
                }
                && record.source_id.is_none()
                && record.tree_parent.is_none()
        }) || front.kind != top.kind
            || front.kind != right.kind
            || top.source_ordinal() != front.source_ordinal() + 1
            || right.source_ordinal() != top.source_ordinal() + 1
            || !successor.xml_tag.eq_ignore_ascii_case("Feature")
            || !successor.parameters.is_empty()
            || !successor.properties.is_empty()
            || successor.kind.is_empty()
            || successor.input_class.as_deref().is_some_and(|class| {
                native_object_class(class) != NativeClassKind::OriginProfileFeature
            })
            || successor.source_id.is_some()
            || successor.tree_parent.is_some()
            || successor.source_ordinal() != right.source_ordinal() + 1
            || successor.kind == front.kind
        {
            return None;
        }
        Some([*front, *top, *right])
    });
    let [front, top, right] = triplets.next()?;
    if triplets.next().is_some() {
        return None;
    }
    match feature.id.as_str() {
        id if id == front.id => Some(PrincipalPlane::Front),
        id if id == top.id => Some(PrincipalPlane::Top),
        id if id == right.id => Some(PrincipalPlane::Right),
        _ => None,
    }
}

pub(super) fn extrude_op(kind: &str) -> Option<BooleanOp> {
    if matches_alnum_ascii(kind, b"bossextrude") {
        Some(BooleanOp::Join)
    } else if matches_alnum_ascii(kind, b"cutextrude")
        || matches_alnum_ascii(kind, b"cutextrudethin")
    {
        Some(BooleanOp::Cut)
    } else {
        None
    }
}

pub(crate) fn matches_alnum_ascii(value: &str, expected: &[u8]) -> bool {
    value
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|byte| byte.to_ascii_lowercase())
        .eq(expected.iter().copied())
}

pub(crate) fn is_thin_revolve(feature: &Feature) -> bool {
    matches!(
        feature.input_class.as_deref(),
        Some("moRevolutionThin_c" | "moRevCutThin_c")
    ) || matches_alnum_ascii(&feature.kind, b"revolvethin")
        || matches_alnum_ascii(&feature.kind, b"cutrevolvethin")
}

#[cfg(test)]
mod tests {
    use super::principal_plane_in_history;
    use crate::history::tests::feature;
    use std::collections::HashMap;

    #[test]
    fn idless_planes_keep_source_classification_after_origin_moves_first() {
        let mut records = (0..4)
            .map(|ordinal| {
                feature(
                    &format!("sldprt:history:feature#0:{ordinal}"),
                    None,
                    ordinal,
                )
            })
            .collect::<Vec<_>>();
        records[3].kind = "Other".into();
        records.rotate_right(1);
        for (ordinal, feature) in records.iter_mut().enumerate() {
            feature.ordinal = u32::try_from(ordinal).unwrap();
        }
        assert_eq!(
            principal_plane_in_history(&records[1], &HashMap::new(), &records),
            Some(crate::classification::PrincipalPlane::Front)
        );
        assert_eq!(
            principal_plane_in_history(&records[2], &HashMap::new(), &records),
            Some(crate::classification::PrincipalPlane::Top)
        );
        assert_eq!(
            principal_plane_in_history(&records[3], &HashMap::new(), &records),
            Some(crate::classification::PrincipalPlane::Right)
        );
    }
}
