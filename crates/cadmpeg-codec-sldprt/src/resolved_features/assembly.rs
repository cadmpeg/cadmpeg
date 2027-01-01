//! Feature-input lane assembly from container streams.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::markers::{admit_sketch_input_entities, reference_cells, relation_bindings};
use super::names::{class_declarations, configuration, object_names};
use super::parameter_classes::{
    count_cell, stated_parameters, ConfigurationMap, StatedParameter, Statement,
};
use super::scalars::named_scalars;
use super::walked_patterns::WalkedPatterns;
use super::{LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER};
use crate::carchive::rules::feature::FILLET_ZERO_BLOCK_UNTIL;
use crate::classification::FeatureInputClassRole;
use crate::container::{
    is_configuration, section_named, section_payload, section_stem, ContainerScan,
};
use crate::dialect::walk_version;
use crate::loss::SldprtLossCode;
use crate::records::{ArchiveParameterClass, FeatureInputLane, FeatureInputScalar};
use crate::sole::sole;
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::Exactness;
use std::collections::{BTreeMap, HashMap, HashSet};

const RESOLVED_FEATURES_SUFFIX: &str = "-resolvedfeatures";

pub(crate) type ConfigurationMaps = HashMap<String, ConfigurationMap>;

pub(crate) type AssembledLanes = (
    Vec<FeatureInputLane>,
    super::profiles::ExactProfiles,
    crate::rollback::MarkOwners,
    MarkSpans,
    ConfigurationMaps,
    WalkedPatterns,
    Vec<crate::carchive::reader::BaseBody>,
    Vec<(String, [u8; 5])>,
);

type ArchiveReadings = (
    Vec<crate::carchive::reader::MarkOwner>,
    Option<ConfigurationMap>,
    Vec<crate::carchive::PatternSeeds>,
    Vec<crate::carchive::reader::BaseBody>,
    Vec<(String, [u8; 5])>,
    ArchiveTails,
    Option<usize>,
    bool,
);

#[derive(Default)]
struct ArchiveTails {
    cabinets: Vec<crate::carchive::reader::CabinetTail>,
    scales: Vec<crate::carchive::reader::ScaleTail>,
}

pub(crate) fn is_supplemental_config_lane(lane: &FeatureInputLane) -> bool {
    lane.id.contains(":config-objects#")
}

pub(crate) type MarkSpans = HashMap<String, Vec<(u64, u64)>>;

fn edge_mark_spans(
    marks: &[crate::carchive::reader::MarkOwner],
    stopped_in: Option<usize>,
) -> Vec<(u64, u64)> {
    marks
        .iter()
        .filter(|mark| stopped_in.is_none_or(|at| mark.holder != Some(at)))
        .filter_map(|mark| Some((u64::try_from(mark.at).ok()?, u64::try_from(mark.end).ok()?)))
        .collect()
}

fn stopped_chamfer_operand_loss(
    marks: &[crate::carchive::reader::MarkOwner],
    stopped_in: Option<usize>,
) -> Option<LossNote> {
    let at = stopped_in?;
    let mut omitted = marks.iter().filter(|mark| mark.holder == Some(at));
    let first = omitted.next()?;
    let name = std::iter::once(first)
        .chain(omitted)
        .find_map(|mark| mark.owner.clone())
        .unwrap_or_else(|| "Chamfer_c".to_string());
    Some(
        SldprtLossCode::FeatureChamferStoppedOperandsKept.note(format!(
        "chamfer {name}: its edge vectors were kept as operands because the walk stopped inside it"
    )),
    )
}

fn chamfer_identity_tail_losses(tails: Vec<(u32, u16)>) -> Vec<LossNote> {
    tails
        .into_iter()
        .map(|(reps, refs)| {
            SldprtLossCode::FeatureChamferSurfaceIdentityAssumed.note(format!(
                "chamfer surface-identity tail: {reps} identity reps and {refs} edge references \
                 stand in place of the edge lead, so the decoder reads the tail as the chamfer's \
                 edges"
            ))
        })
        .collect()
}

/// The loss for each zero block that a fillet of a file below `swVersion`
/// [`FILLET_ZERO_BLOCK_UNTIL`] writes in place of its end block: the block states one u32 twice,
/// and what the u32 counts is open item EV-12.
fn fillet_zero_block_losses(blocks: Vec<(usize, u32)>) -> Vec<LossNote> {
    blocks
        .into_iter()
        .map(|(at, word)| {
            SldprtLossCode::FeatureArchiveLayoutAssumed.note(format!(
                "fillet end block at {at}: a file below swVersion {FILLET_ZERO_BLOCK_UNTIL} writes \
                 five zero bytes, the u32 {word} twice and twenty-nine zero bytes, so the decoder \
                 reads that end; what the u32 counts is open item EV-12"
            ))
        })
        .collect()
}

fn helix_range_losses(
    config_name: &str,
    ranges: Vec<(Option<u32>, Vec<Vec<f64>>)>,
) -> Vec<LossNote> {
    ranges
        .into_iter()
        .map(|(feature, records)| {
            let feature = feature.map_or_else(|| "a helix".to_owned(), |id| format!("helix {id}"));
            SldprtLossCode::FeatureHelixRangeTableNative.note(format!(
                "{feature} in {config_name} holds {} variable-pitch range record(s) whose values stay in the native stream",
                records.len()
            ))
        })
        .collect()
}

pub(crate) fn tag_mark_references(lanes: &mut [FeatureInputLane], spans: &MarkSpans) {
    for lane in lanes {
        let Some(spans) = spans.get(&lane.id) else {
            continue;
        };
        for selection in &mut lane.edge_selections {
            selection.mark_reference = spans
                .iter()
                .any(|&(start, end)| (start..end).contains(&selection.offset));
        }
    }
}

pub(crate) fn lanes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    histories: &mut [crate::records::FeatureHistory],
) -> Result<AssembledLanes, cadmpeg_core::CodecError> {
    let has_explicit_lanes = scan.sections().any(|source| {
        source
            .name()
            .is_some_and(|name| contains_ascii_case_insensitive(name, "resolvedfeatures"))
    });
    let mut result = Vec::new();
    let mut exact = super::profiles::ExactProfiles::default();
    let mut mark_owners = crate::rollback::MarkOwners::new();
    let mut mark_spans = MarkSpans::new();
    let mut configuration_maps = ConfigurationMaps::new();
    let mut walked_patterns = WalkedPatterns::new();
    let mut base_bodies = Vec::new();
    let mut sheet_allowances = Vec::new();
    let mut scales_by_lane = Vec::new();
    for source in scan.sections() {
        let Some(section) = source.name() else {
            continue;
        };
        if if has_explicit_lanes {
            !contains_ascii_case_insensitive(section, "resolvedfeatures")
        } else {
            !is_configuration(section)
        } {
            continue;
        }
        let mut lane = feature_input_lane(ctx, source, section, "resolved-features", annotations)?;
        if has_explicit_lanes {
            let (
                marks,
                configuration,
                patterns,
                bodies,
                allowances,
                tails,
                stopped_in,
                read_to_end_unmoved,
            ) = type_scalars_from_archive(
                ctx,
                scan,
                section,
                source.payload(),
                &mut lane,
                &mut exact,
                losses,
            )?;
            base_bodies.extend(bodies.into_iter().map(|mut body| {
                body.lane.clone_from(&lane.id);
                body
            }));
            sheet_allowances.extend(allowances);
            let mut scales = super::scale_tail::lane_scales(tails.scales, &lane, losses);
            let mut lengths = super::setbacks::measured_lengths(source.payload());
            if let Some(config_name) = section_stem(section, RESOLVED_FEATURES_SUFFIX) {
                if let Some(config) = section_payload(scan, &config_name) {
                    lengths.extend(super::setbacks::measured_lengths(config));
                    if config.windows(9).any(|window| window == b"moScale_c") {
                        let readings = (
                            super::names::class_declarations(config, &lane.id),
                            super::names::object_names(ctx, config, &lane.id),
                        );
                        match readings {
                            (Ok(classes), Ok(names))
                                if !classes.is_empty() && !names.is_empty() =>
                            {
                                let have: std::collections::BTreeSet<String> =
                                    scales.iter().map(|(name, _)| name.clone()).collect();
                                scales.extend(super::scale_tail::interval_scales(
                                    config, &classes, &names, &have, losses,
                                ));
                            }
                            _ => losses.push(SldprtLossCode::FeatureScaleConfigUnread.note(format!(
                                "The {config_name} section of a lane that names moScale_c does not read as a class map and a name stream; the scale tails it holds are unread."
                            ))),
                        }
                    }
                }
            }
            exact.measured_lengths.insert(lane.id.clone(), lengths);
            let drafts = super::setbacks::draft_points(source.payload());
            exact.draft_points.insert(lane.id.clone(), drafts);
            scales_by_lane.push(scales);
            for cabinet in tails.cabinets {
                let features = histories
                    .iter_mut()
                    .flat_map(|history| &mut history.features)
                    .filter(|feature| cabinet.name.as_deref() == Some(feature.name.as_str()));
                if let Some(feature) = sole(features) {
                    let mut parameters = vec![
                        (
                            cadmpeg_core::nonblank_literal!("detail_cabinet.selector"),
                            cabinet.selector.to_string(),
                        ),
                        (
                            cadmpeg_core::nonblank_literal!("detail_cabinet.first"),
                            cabinet.values[0].to_string(),
                        ),
                        (
                            cadmpeg_core::nonblank_literal!("detail_cabinet.second"),
                            cabinet.values[1].to_string(),
                        ),
                        (
                            cadmpeg_core::nonblank_literal!("detail_cabinet.word"),
                            cabinet.word.to_string(),
                        ),
                    ];
                    if let Some(option) = cabinet.option {
                        parameters.push((
                            cadmpeg_core::nonblank_literal!("detail_cabinet.option"),
                            option.to_string(),
                        ));
                    }
                    for (key, value) in parameters {
                        feature.parameters.insert(key, value);
                    }
                }
                losses.push(SldprtLossCode::FeatureDetailCabinetTailUnresolved.note(
                    "the detail cabinet tail values remain native; the u16 word is read as a link before the next object"
                ));
            }
            if let Some(note) = stopped_chamfer_operand_loss(&marks, stopped_in) {
                losses.push(note);
            }
            mark_spans.insert(lane.id.clone(), edge_mark_spans(&marks, stopped_in));
            if let Some(name) = section_stem(section, RESOLVED_FEATURES_SUFFIX) {
                mark_owners.insert(
                    name.to_ascii_lowercase(),
                    crate::rollback::HeldMarks {
                        owners: marks,
                        complete: read_to_end_unmoved,
                    },
                );
            }
            if let Some(configuration) = configuration {
                configuration_maps.insert(lane.id.clone(), configuration);
            }
            if !patterns.is_empty() {
                walked_patterns.insert(lane.id.clone(), patterns);
            }
        }
        if !has_explicit_lanes {
            scales_by_lane.push(super::scale_tail::lane_scales(Vec::new(), &lane, losses));
        }
        super::parameter_classes::recover_lane_real_cells(&mut lane);
        result.push(lane);
    }
    super::scale_tail::store_scales(
        result.iter().zip(scales_by_lane),
        super::stream_votes::active_slot(scan, histories),
        histories,
        losses,
    );
    Ok((
        result,
        exact,
        mark_owners,
        mark_spans,
        configuration_maps,
        walked_patterns,
        base_bodies,
        sheet_allowances,
    ))
}

/// The version that the archive walk of `lane` reads with.
pub(crate) fn lane_version(scan: &ContainerScan<'_>, lane: &FeatureInputLane) -> Option<u32> {
    let config = lane
        .configuration
        .as_deref()
        .and_then(|index| section_payload(scan, &format!("Contents/Config-{index}")));
    walk_version(scan, config.unwrap_or_default())
}

fn type_scalars_from_archive(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    section: &str,
    resolved: &[u8],
    lane: &mut FeatureInputLane,
    exact: &mut super::profiles::ExactProfiles,
    losses: &mut Vec<LossNote>,
) -> Result<ArchiveReadings, cadmpeg_core::CodecError> {
    let Some(config_name) = section_stem(section, RESOLVED_FEATURES_SUFFIX) else {
        return Ok((
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            ArchiveTails::default(),
            None,
            false,
        ));
    };
    let Some(config) = section_named(scan, &config_name) else {
        return Ok((
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            ArchiveTails::default(),
            None,
            false,
        ));
    };
    let config_lane = config_lane_id(config);
    let config = config.payload();
    let version = walk_version(scan, config);
    let (map, confirmed, count, compound) =
        if let Some(count) = crate::archive::resolved_count(resolved) {
            let read = crate::carchive::configuration_map(ctx, config, resolved, version)?;
            let read = read.map(|read| {
                exact.config_walks.insert(config_lane.clone(), read.part);
                read.map
            });
            match read {
                Some(Ok((map, confirmed))) => {
                    for assumption in map.assumptions {
                        losses.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(assumption));
                    }
                    (map.classes, confirmed, count, None)
                }
                Some(Err(reached)) => {
                    losses.push(
                        SldprtLossCode::FeatureInputClassMapUnreconciled.note(format!(
                            "the class-index scan of {config_name} ended at map counter {reached} \
                         where {section} states {count}, so its archive walk did not run and \
                         its scalars keep no parameter class"
                        )),
                    );
                    return Ok((
                        Vec::new(),
                        None,
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        ArchiveTails::default(),
                        None,
                        false,
                    ));
                }
                None => {
                    return Ok((
                        Vec::new(),
                        None,
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        ArchiveTails::default(),
                        None,
                        false,
                    ))
                }
            }
        } else {
            let Some(CompoundMap {
                classes: map,
                count,
                basis,
            }) = compound_map(
                ctx,
                config,
                section,
                &config_name,
                resolved,
                version,
                losses,
            )?
            else {
                return Ok((
                    Vec::new(),
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    ArchiveTails::default(),
                    None,
                    false,
                ));
            };
            (
                map,
                matches!(basis, CompoundBasis::Reconciled { .. }),
                count,
                Some(basis),
            )
        };
    let mut configuration = confirmed.then(|| ConfigurationMap::reconciled(count, &map));
    let Some(version) = version else {
        losses.push(version_unstated(section, false));
        return Ok((
            Vec::new(),
            configuration,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            ArchiveTails::default(),
            None,
            false,
        ));
    };
    let opening = match compound {
        Some(_) => Some(crate::carchive::Opening::compound(count)),
        None => crate::carchive::Opening::stated(resolved),
    };
    let part = exact.config_walks.get(&config_lane);
    let strings = part.and_then(|part| Some(&part.as_ref()?.strings));
    let strings = match strings.filter(|strings| !strings.is_empty()) {
        Some(strings) => std::borrow::Cow::Borrowed(strings),
        None => std::borrow::Cow::Owned(crate::assembly::listed_strings(ctx, config)?),
    };
    let walked = opening
        .map(|opening| {
            crate::carchive::walk_configuration(
                ctx,
                crate::carchive::Carried {
                    classes: &map,
                    strings: Some(&strings),
                },
                resolved,
                opening,
                Some(version),
                &lane.names,
            )
        })
        .transpose()?;
    let reached_end = |walk: &crate::carchive::Walk| walk.status == crate::carchive::Status::End;
    let kept = |walk: &crate::carchive::Walk| match compound {
        None => keep_archive_walk(confirmed, &walk.status),
        Some(CompoundBasis::Reconciled { tag_at }) => reached_end(walk) || walk.stop_at > tag_at,
        Some(_) => reached_end(walk),
    };
    let Some(mut walk) = walked.filter(|walk| kept(walk)) else {
        if let Some(basis) = compound {
            let basis = match basis {
                CompoundBasis::Reconciled { .. } => format!(
                    "a tag of a class it declares pins count {count}, at which the class-index \
                     scan of {config_name} ends, and its walk from that count stops at or before \
                     that tag"
                ),
                CompoundBasis::Pinned => format!(
                    "a tag of a class it declares pins count {count}, which the class-index \
                     scans of {config_name} do not confirm, and its walk from that count stops"
                ),
                CompoundBasis::Scanned => format!(
                    "no tag of a class it declares pins a count, the class-index scan of \
                     {config_name} ends at {count}, and its walk from that count stops"
                ),
            };
            losses.push(SldprtLossCode::FeatureInputMapCountUnstated.note(format!(
                "{section} states no map count at which {config_name} ends: {basis}. The walk \
                 is not kept, so its scalars keep no class from the walk{TOKEN_CLASSES}"
            )));
        }
        return Ok((
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            ArchiveTails::default(),
            None,
            false,
        ));
    };
    if compound.is_some() && !confirmed && reached_end(&walk) {
        configuration = Some(ConfigurationMap::reconciled(count, &map));
    }
    if matches!(compound, Some(CompoundBasis::Reconciled { .. })) && !reached_end(&walk) {
        keep_settled_marks(&mut walk);
        losses.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(format!(
            "the walk of {section} opens at count {count}, which a tag of a class it declares \
             pins and the class-index scan of {config_name} reconciles; the walk stops, so no \
             walk to the end of the stream confirms the count, and only what it read before \
             the stop is kept, without the mark records that the objects open at the stop \
             hold"
        )));
    }
    let bodies = std::mem::take(&mut walk.base_bodies);
    let allowances = std::mem::take(&mut walk.sheet_allowances);
    if !walk.native_body_lists.is_empty() {
        losses.push(SldprtLossCode::FeatureBoundingBoxBodyListNative.note(format!(
            "{} bounding-box body lists retain their component pointers, body selectors, identifiers and trailing words in the native stream; their selection role is unresolved",
            walk.native_body_lists.len()
        )));
    }
    for assumption in std::mem::take(&mut walk.layout_assumptions) {
        losses.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(assumption));
    }
    losses.extend(chamfer_identity_tail_losses(std::mem::take(
        &mut walk.chamfer_identity_tails,
    )));
    losses.extend(fillet_zero_block_losses(std::mem::take(
        &mut walk.fillet_zero_blocks,
    )));
    losses.extend(std::mem::take(&mut walk.bend_tables).iter().map(|path| {
        SldprtLossCode::FeatureBendTableNative.note(format!(
            "a flange of {config_name} takes its bend radius from the bend table {path:?}, whose axes and values stay in the native stream"
        ))
    }));
    losses.extend(helix_range_losses(
        &config_name,
        std::mem::take(&mut walk.helix_ranges),
    ));
    let tails = ArchiveTails {
        cabinets: std::mem::take(&mut walk.cabinet_tails),
        scales: std::mem::take(&mut walk.scale_tails),
    };
    let mut marks = std::mem::take(&mut walk.marks);
    let stopped_in = walk.stopped_in;
    let patterns = std::mem::take(&mut walk.pattern_seeds);
    let value_offsets = scalar_value_offsets(&walk, lane);
    losses.extend(parameters_without_scalars(&walk, &value_offsets, section));
    losses.extend(same_circle_sizes(&walk, section));
    let object_ids = scalar_archive_object_ids(&walk);
    for (scalar, at) in lane.scalars.iter_mut().zip(&value_offsets) {
        scalar.archive_object_id = object_ids.get(at).copied();
    }
    let settled = if let Some(stopped) = walk.stop_description() {
        if let Some(site) = walk.stop_site.as_ref() {
            empty_unfinished_marks(&mut marks, site.at);
        }
        losses.push(SldprtLossCode::FeatureInputArchiveWalkStopped.note(format!(
            "the archive walk of {config_name} stopped before the end of the stream, so its \
             scalars keep no parameter class: it stopped in {section} on {stopped}"
        )));
        false
    } else {
        let classes = scalar_archive_classes(&walk);
        for (scalar, at) in lane.scalars.iter_mut().zip(&value_offsets) {
            scalar.archive_class = classes.get(at).copied();
        }
        !walk.jumped
    };
    exact.walks.insert(lane.id.clone(), walk);
    Ok((
        marks,
        configuration,
        patterns,
        bodies,
        allowances,
        tails,
        stopped_in,
        settled,
    ))
}

/// Keep what the walk of each lane with the objects of a `Config-N` stream reads. A feature can
/// have its object there and none in the `ResolvedFeatures` stream. The search for the class map of
/// a `ResolvedFeatures` stream already walks the stream; another one is walked here.
pub(crate) fn walk_config_lanes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    lanes: &[FeatureInputLane],
    exact: &mut super::profiles::ExactProfiles,
    patterns: &mut WalkedPatterns,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut walks = std::mem::take(&mut exact.config_walks);
    let mut fonts = Vec::new();
    let mut note_font = |walk: &crate::carchive::Walk| {
        let font = walk.document_text.as_ref();
        fonts.extend(font.filter(|font| !fonts.contains(*font)).cloned());
    };
    walks.values().flatten().for_each(&mut note_font);
    for lane in lanes {
        let walk = if let Some(walk) = walks.remove(&lane.id) {
            walk
        } else {
            let config = lane.native_payload.as_slice();
            let version = walk_version(scan, config);
            crate::carchive::walk_part(ctx, config, version)?
        };
        let Some(mut walk) = walk else {
            continue;
        };
        note_font(&walk);
        patterns.insert(lane.id.clone(), std::mem::take(&mut walk.pattern_seeds));
        exact.walks.insert(lane.id.clone(), walk);
    }
    exact.document_text = crate::sole::sole(fonts);
    Ok(())
}

/// Drop the `moPMarkRecord_c` records of a stopped walk whose holding object was still open at
/// the stop: the stop leaves that object's read unconfirmed (§2.2).
fn keep_settled_marks(walk: &mut crate::carchive::Walk) {
    let open = std::mem::take(&mut walk.open_at_stop);
    walk.marks
        .retain(|mark| mark.holder.is_none_or(|holder| !open.contains(&holder)));
}

/// What confirms the opening count of a compound-file lane (§2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompoundBasis {
    Reconciled { tag_at: usize },
    Pinned,
    Scanned,
}

struct CompoundMap {
    classes: std::collections::BTreeMap<u32, String>,
    count: u32,
    basis: CompoundBasis,
}

/// The class map a compound-file part's `ResolvedFeatures` stream continues,
/// the map count it opens at and what gives that count (§2.2). The map is
/// that of the class-index scan of `Config-N` that ends at the pinned count,
/// else that of the scan without a bound; the count is the pinned one or,
/// where the walk reads no tag of a class the stream declares, the count at
/// which the scan without a bound ends. `None`, with a loss, where the file
/// states no `swVersion`, the stream does not open as in a compound-file
/// part, the scan gives no end count, or no count can be pinned.
fn compound_map(
    ctx: &DecodeContext<'_>,
    config: &[u8],
    section: &str,
    config_name: &str,
    resolved: &[u8],
    version: Option<u32>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<CompoundMap>, cadmpeg_core::CodecError> {
    let unstated = |losses: &mut Vec<LossNote>, reason: &str| {
        losses.push(SldprtLossCode::FeatureInputMapCountUnstated.note(format!(
            "{section} states no map count at which {config_name} ends, and {reason}, so its \
             archive walk did not run and its scalars keep no class from the walk{TOKEN_CLASSES}"
        )));
    };
    if version.is_none() {
        losses.push(version_unstated(section, true));
        return Ok(None);
    }
    if !crate::archive::compound_opening(resolved) {
        unstated(
            losses,
            "it does not open with a u16 and a class declaration",
        );
        return Ok(None);
    }
    let Some((scanned, end)) = crate::archive::unbounded_class_index_map(config, resolved, ctx)?
    else {
        unstated(losses, "its class-index scan gives no end count");
        return Ok(None);
    };
    let counted =
        crate::carchive::compound_count(ctx, &scanned.classes, resolved, version, |ctx, count| {
            Ok(crate::archive::class_index_scan(config, count, resolved, ctx)?.ok())
        })?;
    let (map, count, basis) = match counted {
        crate::carchive::CompoundCount::Reconciled { count, map, tag_at } => {
            (map, count, CompoundBasis::Reconciled { tag_at })
        }
        crate::carchive::CompoundCount::Pinned(count) => (scanned, count, CompoundBasis::Pinned),
        crate::carchive::CompoundCount::Unreferenced => {
            losses.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(format!(
                "the walk of {section} opens at count {end}, where the class-index scan \
                     of {config_name} ends: no tag of a class the stream declares pins the count"
            )));
            (scanned, end, CompoundBasis::Scanned)
        }
        crate::carchive::CompoundCount::Unpinned(reason) => {
            unstated(losses, &reason.to_string());
            return Ok(None);
        }
    };
    for assumption in map.assumptions {
        losses.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(assumption));
    }
    Ok(Some(CompoundMap {
        classes: map.classes,
        count,
        basis,
    }))
}

const TOKEN_CLASSES: &str = "; a class assumed from the stream's class tokens is charged as \
                             design.parameter-class-assumed";

/// The loss of a lane whose file states no `swVersion`; the tokens of a
/// compound-file lane then take assumed classes.
fn version_unstated(section: &str, compound: bool) -> LossNote {
    let tokens = if compound { TOKEN_CLASSES } else { "" };
    SldprtLossCode::FeatureInputArchiveVersionUnstated.note(format!(
        "the file states no swVersion that selects the object layouts of {section}, so its \
         archive walk did not run and its scalars keep no class from the walk{tokens}"
    ))
}

fn empty_unfinished_marks(marks: &mut [crate::carchive::reader::MarkOwner], stopped_at: usize) {
    for mark in marks.iter_mut().filter(|mark| mark.at >= stopped_at) {
        mark.end = mark.at;
    }
}

/// Where the value of each scalar of `lane` begins, in the order of the scalars. The scalar of a
/// count behind the 18-byte header has the offset at which the 14-byte header ends, four bytes
/// before the count (`docs/formats/sldprt.md` §2). Its value begins at the count where the walk
/// reads an integer parameter there and no parameter at the offset.
fn scalar_value_offsets(walk: &crate::carchive::Walk, lane: &FeatureInputLane) -> Vec<u64> {
    let walked = scalar_archive_classes(walk);
    let payload = lane.native_payload.as_slice();
    let count_offset = |scalar: &FeatureInputScalar| {
        if scalar.value.is_some() || walked.contains_key(&scalar.offset) {
            return None;
        }
        let cell = count_cell(payload, usize::try_from(scalar.offset).ok()?)?;
        Some(u64_from_index(cell))
            .filter(|at| walked.get(at) == Some(&ArchiveParameterClass::Integer))
    };
    lane.scalars
        .iter()
        .map(|scalar| count_offset(scalar).unwrap_or(scalar.offset))
        .collect()
}

fn parameters_without_scalars(
    walk: &crate::carchive::Walk,
    value_offsets: &[u64],
    section: &str,
) -> Option<LossNote> {
    let scanned = value_offsets.iter().copied().collect::<HashSet<_>>();
    let missed = walk
        .parameters
        .iter()
        .filter(|parameter| {
            ArchiveParameterClass::from_class_name(&parameter.class).is_some()
                && !scanned.contains(&u64_from_index(parameter.value_at))
                && !parameter.is_same_circle_size()
        })
        .map(|parameter| match &parameter.name {
            crate::carchive::reader::V::Str(name) => format!("{name:?} at {}", parameter.at),
            _ => format!("the one at {}", parameter.at),
        });
    let missed = NamedCount::of(missed);
    (!missed.is_empty()).then(|| {
        SldprtLossCode::FeatureInputParameterWithoutScalar.note(format!(
            "the archive walk of {section} reads {} parameters that the scan of its named \
             scalars does not take, and no feature gets their values: {missed}",
            missed.count()
        ))
    })
}

/// The note for the parameters that belong to no feature: the unnamed second sizes of circles
/// that other dimensions of their sketches size.
fn same_circle_sizes(walk: &crate::carchive::Walk, section: &str) -> Option<LossNote> {
    let sizes = walk
        .parameters
        .iter()
        .filter(|parameter| parameter.is_same_circle_size())
        .map(|parameter| format!("the one at {}", parameter.at));
    let sizes = NamedCount::of(sizes);
    (!sizes.is_empty()).then(|| {
        SldprtLossCode::FeatureInputParameterUnowned.note(format!(
            "the archive walk of {section} reads {} parameters that belong to no feature, \
             because each is a second size of a circle in a sketch (sgSameCircleDim), with no \
             name and no object identifier: {sizes}",
            sizes.count()
        ))
    })
}

fn scalar_archive_object_ids(walk: &crate::carchive::Walk) -> HashMap<u64, u32> {
    walk.parameters
        .iter()
        .filter_map(|parameter| {
            let id = crate::brep::feature_source::FeatureSourceId::try_from(parameter.object_id?)
                .ok()?;
            Some((u64_from_index(parameter.value_at), id.value()))
        })
        .collect()
}

fn scalar_archive_classes(walk: &crate::carchive::Walk) -> HashMap<u64, ArchiveParameterClass> {
    walk.parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                u64_from_index(parameter.value_at),
                ArchiveParameterClass::from_class_name(&parameter.class)?,
            ))
        })
        .collect()
}

pub(crate) fn configuration_object_classes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<HashMap<u32, String>, cadmpeg_core::CodecError> {
    let mut classes = HashMap::<u32, Option<String>>::new();
    for source in scan.sections() {
        if !source.name().is_some_and(is_configuration) {
            continue;
        }
        let parent = format!("sldprt:feature-input:config-objects#{}", source.ordinal());
        let declarations = super::names::class_declarations(source.payload(), &parent)?;
        let names = super::names::object_names(ctx, source.payload(), &parent)?;
        for (object, class, _) in super::classes::declared_objects(&declarations, &names) {
            if classes
                .get(&object)
                .is_some_and(|existing| existing.is_none() || existing.as_deref() == Some(class))
            {
                continue;
            }
            insert_consistent(&mut classes, object, class.to_owned());
        }
    }
    Ok(classes
        .into_iter()
        .filter_map(|(object, class)| Some((object, class?)))
        .collect())
}

/// The length parameters of the `Contents/Config-N` streams that stand outside
/// a feature object, each a name and a length in metres.
pub(crate) fn configuration_parameters(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<Vec<(String, f64)>, cadmpeg_core::CodecError> {
    let mut parameters = Vec::new();
    for source in scan.sections() {
        let section = source.name().filter(|name| is_configuration(name));
        let Some(section) = section else {
            continue;
        };
        let payload = source.payload();
        let parent = format!("sldprt:feature-input:config-objects#{}", source.ordinal());
        let names = object_names(ctx, payload, &parent)?;
        let loose = names.iter();
        let loose = loose.filter(|name| super::scalars::is_loose(payload, name));
        let loose = loose
            .map(|name| (name.id.clone(), name.value.clone()))
            .collect::<HashMap<_, _>>();
        if loose.is_empty() {
            continue;
        }
        let lane = FeatureInputLane {
            configuration: configuration(section),
            native_payload: payload.to_vec().into(),
            classes: class_declarations(payload, &parent)?,
            scalars: named_scalars(payload, &parent, &names)?,
            names,
            id: parent,
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let stated = stated_parameters(&lane, None);
        parameters.extend(lane.scalars.iter().filter_map(|scalar| {
            let name = loose.get(&scalar.name)?;
            let stated = match stated.get(scalar.id.as_str())? {
                Statement::Parameter(stated) | Statement::Assumed(stated) => stated,
                Statement::Contested => return None,
            };
            let StatedParameter::Length(length) = stated else {
                return None;
            };
            Some((name.clone(), *length))
        }));
    }
    Ok(parameters)
}

pub(crate) fn supplemental_config_lanes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut Annotations,
) -> Result<Vec<FeatureInputLane>, cadmpeg_core::CodecError> {
    let has_explicit_lanes = scan.sections().any(|source| {
        source
            .name()
            .is_some_and(|name| contains_ascii_case_insensitive(name, "resolvedfeatures"))
    });
    if !has_explicit_lanes {
        return Ok(Vec::new());
    }
    let mut lanes = Vec::new();
    for source in scan.sections() {
        let Some(section) = source.name() else {
            continue;
        };
        if is_configuration(section) && legacy_sketch_object_stream(source.payload())? {
            let mut lane = feature_input_lane(ctx, source, section, CONFIG_OBJECTS, annotations)?;
            super::parameter_classes::recover_lane_real_cells(&mut lane);
            lanes.push(lane);
        }
    }
    Ok(lanes)
}

/// The family of the lanes with the objects of a `Config-N` stream.
const CONFIG_OBJECTS: &str = "config-objects";

fn config_lane_id(source: crate::container::Section<'_>) -> String {
    lane_id(CONFIG_OBJECTS, source)
}

fn lane_id(family: &str, source: crate::container::Section<'_>) -> String {
    format!("sldprt:feature-input:{family}#{}", source.ordinal())
}

fn feature_input_lane(
    ctx: &DecodeContext<'_>,
    source: crate::container::Section<'_>,
    section: &str,
    family: &str,
    annotations: &mut Annotations,
) -> Result<FeatureInputLane, cadmpeg_core::CodecError> {
    let parent = lane_id(family, source);
    let payload = source.payload();
    let classes = class_declarations(payload, &parent)?;
    let names = object_names(ctx, payload, &parent)?;
    let sketch_entities = admit_sketch_input_entities(payload, &parent)?;
    for entity in &sketch_entities {
        let signature = usize::try_from(entity.offset())
            .ok()
            .and_then(|offset| {
                let end = offset.checked_add(SKETCH_MARKER.len())?;
                payload.get(offset..end)
            })
            .map_or("sketch-marker", |prefix| {
                if prefix == LEGACY_SKETCH_MARKER {
                    "ff_ff_07_00_01"
                } else if prefix == LEGACY_EXTENDED_SKETCH_MARKER {
                    "ff_ff_1f_00_01"
                } else {
                    "ff_ff_1f_00_03"
                }
            });
        crate::annotations::note(
            annotations,
            crate::annotations::native_key(entity.id())?,
            source.source_stream(),
            entity.offset(),
            signature,
            Exactness::ByteExact,
        )?;
    }
    crate::annotations::note(
        annotations,
        crate::annotations::native_key(&parent)?,
        source.source_stream(),
        0,
        if family == "config-objects" {
            "ConfigObjects"
        } else {
            "ResolvedFeatures"
        },
        Exactness::ByteExact,
    )?;
    ctx.retain_bytes(
        u64_from_index(payload.len()),
        "retain SLDPRT feature input payload",
    )?;
    let mut lane = FeatureInputLane {
        id: parent,
        configuration: configuration(section),
        native_payload: payload.to_vec().into(),
        classes,
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities,
    };
    derive_scalar_tables(&mut lane)?;
    Ok(lane)
}

/// Reads the scalars of a lane from its payload, names and classes, and the
/// relation bindings and reference cells that follow from them.
pub(crate) fn derive_scalar_tables(
    lane: &mut FeatureInputLane,
) -> Result<(), cadmpeg_core::CodecError> {
    lane.scalars = named_scalars(&lane.native_payload, &lane.id, &lane.names)?;
    lane.relation_bindings = relation_bindings(&lane.id, &lane.classes, &lane.scalars, &[])?;
    lane.references = reference_cells(&lane.scalars, &lane.classes)?;
    Ok(())
}

pub(super) fn contains_ascii_case_insensitive(text: &str, needle: &str) -> bool {
    text.as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

fn legacy_sketch_object_stream(payload: &[u8]) -> Result<bool, cadmpeg_core::CodecError> {
    let classes = class_declarations(payload, "legacy-sketch-probe")?;
    Ok(classes.iter().any(|class| class.name == "sgSketch")
        && classes
            .iter()
            .any(|class| class.role() == FeatureInputClassRole::SketchEntity))
}

pub(crate) fn configuration_lane_assignments<'a>(
    slots: impl IntoIterator<Item = (Option<&'a str>, u32)>,
    lanes: &[crate::records::FeatureInputLane],
) -> Vec<(usize, usize)> {
    let mut lanes_by_configuration = BTreeMap::<u32, Vec<usize>>::new();
    for (lane_index, lane) in lanes
        .iter()
        .enumerate()
        .filter(|(_, lane)| configuration_state_lane(lane))
    {
        let Some(slot_index) = lane
            .configuration
            .as_deref()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let indices = lanes_by_configuration.entry(slot_index).or_default();
        indices.push(lane_index);
    }
    let slots = ConfigurationSlots::new(slots);
    let mut result = Vec::new();
    for (slot_index, lane_indices) in lanes_by_configuration {
        let [lane_index] = lane_indices.as_slice() else {
            continue;
        };
        if let Some(configuration_index) = slots.index_for_slot(slot_index) {
            result.push((configuration_index, *lane_index));
        }
    }
    result
}

pub(crate) fn configuration_state_lane(lane: &crate::records::FeatureInputLane) -> bool {
    !crate::resolved_features::assembly::is_supplemental_config_lane(lane)
}

struct ConfigurationSlots {
    explicit: HashMap<u32, SlotMatch>,
    ordinal: HashMap<u32, SlotMatch>,
}

impl ConfigurationSlots {
    fn new<'a>(slots: impl IntoIterator<Item = (Option<&'a str>, u32)>) -> Self {
        fn note(matches: &mut HashMap<u32, SlotMatch>, key: u32, index: usize) {
            matches
                .entry(key)
                .and_modify(|found| found.unique = false)
                .or_insert(SlotMatch {
                    first: index,
                    unique: true,
                });
        }
        let mut explicit = HashMap::new();
        let mut ordinal = HashMap::new();
        for (index, (id, position)) in slots.into_iter().enumerate() {
            match id.and_then(|value| value.parse::<u32>().ok()) {
                Some(id) => note(&mut explicit, id, index),
                None => note(&mut ordinal, position, index),
            }
        }
        Self { explicit, ordinal }
    }

    fn index_for_slot(&self, slot_index: u32) -> Option<usize> {
        let found = self
            .explicit
            .get(&slot_index)
            .or_else(|| self.ordinal.get(&slot_index))?;
        found.unique.then_some(found.first)
    }
}

#[derive(Clone, Copy)]
struct SlotMatch {
    first: usize,
    unique: bool,
}

#[cfg(test)]
mod assembly_tests;

fn keep_archive_walk(confirmed: bool, status: &crate::carchive::Status) -> bool {
    use crate::carchive::{reader::Stop, Status};
    confirmed || matches!(status, Status::End | Status::Stop(Stop::DepthLimit))
}
