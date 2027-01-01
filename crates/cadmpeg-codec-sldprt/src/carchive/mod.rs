//! A reader of the MFC `CArchive` object graph in a configuration's
//! `Contents/Config-N-ResolvedFeatures` stream (`docs/formats/sldprt.md` §2.3).
//!
//! The stream continues the class map of `Contents/Config-N`: its leading u32
//! is the map count at which that stream ended, and its class tags name that
//! stream's indices ([`crate::archive::class_index_map`]). Each object is read
//! by the rule of its class, and each object read adds to the class map, so a
//! class tag inside the stream names one class. Where a rule's layout has
//! alternative forms, the rule takes the form that an object start (a class
//! declaration or the tag of a mapped class) follows; some rules search
//! forward, within a bound, for the next object start. A rule that fits no
//! form stops the walk.

pub(crate) mod molds;
mod profile_inputs;
use crate::word::LONG_TAG_WORD;
use profile_inputs::recover_profile_inputs;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::archive::{ClassIndexScan, ObjectStream};
use cadmpeg_core::decode::{DecodeContext, View};

pub(crate) type WalkedFields = BTreeMap<u32, usize>;

#[cfg(test)]
mod tests;

pub(crate) mod boundary;
pub(crate) mod display_states;
pub(crate) mod face_moves;
pub(crate) mod flex;
mod layered_map;
pub(crate) mod lofts;
pub(crate) mod reader;
pub(crate) mod references;
pub(crate) mod rules;
pub(crate) mod start_blocks;
pub(crate) mod surface_cuts;
pub(crate) mod surface_words;

use layered_map::LayeredMap;

pub(crate) fn depth_refusal(ctx: &DecodeContext<'_>) -> cadmpeg_core::CodecError {
    use cadmpeg_core::decode::{ResourceDimension, ResourceLimit};
    let limit = ctx.policy().limits.max_recursion_depth;
    ResourceLimit::budget_exceeded(
        ResourceDimension::RecursionDepth,
        limit,
        limit,
        1,
        "recover SLDPRT archive object",
    )
    .into()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) enum Status {
    #[default]
    End,
    Stop(reader::Stop),
}

/// The number of an object that is no feature.
const UNNUMBERED: u32 = u32::MAX;

/// The object of a feature: its map index, the number of the feature and where its tag stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NumberedObject {
    pub(crate) index: u32,
    pub(crate) number: u32,
    pub(crate) at: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Walk {
    /// Where the stream names an object of an earlier stream in place of one of its own, and the
    /// map index of that object.
    pub(crate) top_references: Vec<(usize, u32)>,
    pub(crate) numbered: Vec<NumberedObject>,
    /// The strings of the objects of a `Config-N` stream, by map index.
    pub(crate) strings: BTreeMap<u32, String>,
    pub(crate) status: Status,
    #[cfg(test)]
    pub(crate) trace: Vec<reader::Trace>,
    pub(crate) parameters: Vec<reader::ParameterRecord>,
    pub(crate) base_bodies: Vec<reader::BaseBody>,
    pub(crate) sketch_profiles: Vec<SketchProfile>,
    pub(crate) sketch_planes: Vec<reader::SketchPlanePointer>,
    pub(crate) texts: Vec<reader::WalkedText>,
    /// The text font of the detailing settings.
    pub(crate) document_text: Option<reader::DocumentText>,
    pub(crate) sweeps: Vec<reader::WalkedSweep>,
    /// The lofts read whose guide curves are contours of sketches.
    pub(crate) guides: Vec<reader::WalkedGuides>,
    /// The parts of its sketch that each profile feature takes.
    pub(crate) selections: Vec<reader::WalkedSelection>,
    pub(crate) face_refs: Vec<reader::WalkedFaceReference>,
    pub(crate) entities: Vec<(usize, Option<reader::WalkedEntity>)>,
    /// What each sketch record projected from outside its sketch names, in stream order.
    pub(crate) projections: Vec<reader::WalkedProjection>,
    pub(crate) sketches: Vec<reader::WalkedSketch>,
    /// Where the record head of each `sgSlot_c` object stands.
    pub(crate) slots: Vec<usize>,
    /// The profile features whose sketch object an earlier stream holds, by name, each with the
    /// index of that object in the object map.
    pub(crate) shared_sketches: Vec<(String, u32)>,
    /// Each profile feature that reuses the sketch of another one, with the name of that one.
    pub(crate) reused_profiles: Vec<(String, String)>,
    pub(crate) groups: Vec<(usize, Vec<reader::WalkedEntity>)>,
    pub(crate) fillet_lists: Vec<reader::WalkedList>,
    pub(crate) edge_radii: Vec<reader::WalkedRadius>,
    pub(crate) edge_refs: std::collections::HashMap<usize, Vec<Vec<u32>>>,
    pub(crate) end_specs: Vec<reader::WalkedEndSpec>,
    pub(crate) contexts: Vec<reader::WalkedContext>,
    pub(crate) threads: Vec<reader::WalkedThread>,
    pub(crate) flat_faces: Vec<(String, Option<reader::FixedFace>)>,
    pub(crate) flange_edges: Vec<(String, Option<reader::WalkedEntity>)>,
    /// The edges of each hem edge chain, with where the chain starts, in stream order.
    pub(crate) hem_chains: Vec<(usize, references::Named)>,
    pub(crate) lines: Vec<reader::WalkedLine>,
    pub(crate) member_parts: Vec<(usize, reader::MemberPart)>,
    pub(crate) thread_values: Vec<reader::ThreadValues>,
    pub(crate) thin_walls: Vec<(usize, u32)>,
    pub(crate) wall_caps: Vec<usize>,
    /// The motions of the moves and copies of bodies.
    pub(crate) body_moves: Vec<reader::WalkedBodyMove>,
    pub(crate) turn_ends: Vec<(usize, u32)>,
    /// What the face reference in the end of each revolution that ends at a face names, by where
    /// that end starts.
    pub(crate) turn_faces: Vec<(usize, Option<reader::WalkedEntity>)>,
    pub(crate) surface_turns: Vec<(usize, u32)>,
    pub(crate) flexes: Vec<flex::WalkedFlex>,
    pub(crate) reference_lists: Vec<references::ReferenceList>,
    /// What the walk read of the surface features.
    pub(crate) surfaces: surface_words::WalkedSurfaces,
    pub(crate) weld_beads: Vec<(usize, Option<references::WalkedBead>)>,
    pub(crate) molds: Vec<(usize, Option<molds::WalkedMold>)>,
    pub(crate) chamfers: Vec<reader::WalkedChamfer>,
    pub(crate) unlisted_edges: Vec<(reader::WalkedEntity, [Vec<u32>; 2])>,
    pub(crate) combine_words: Vec<(usize, u32)>,
    pub(crate) mesh_sources: Vec<(u32, reader::MeshSource)>,
    pub(crate) macros: Vec<(u32, reader::WalkedMacro)>,
    pub(crate) displayed: Vec<(usize, Option<f64>)>,
    pub(crate) feature_children: Vec<(u32, Vec<u32>)>,
    /// The features that stand in place in the object of another feature, by where they end.
    pub(crate) nested_features: Vec<reader::NestedFeature>,
    pub(crate) extensions: Vec<reader::WalkedExtension>,
    pub(crate) curve_contacts: Vec<reader::WalkedCurveContact>,
    pub(crate) loft_merges: Vec<(String, u32)>,
    /// The split lines read, in stream order.
    pub(crate) split_lines: Vec<reader::WalkedSplitLine>,
    /// The wraps read, in stream order.
    pub(crate) wraps: Vec<reader::WalkedWrap>,
    /// The drafts read, in stream order.
    pub(crate) drafts: Vec<reader::WalkedDraft>,
    /// The references of the planes that constraints place, in stream order.
    pub(crate) plane_references: Vec<reader::WalkedPlane>,
    /// The turn words of each helix read, in stream order.
    pub(crate) helices: Vec<reader::HelixWords>,
    /// The references of points, in stream order.
    pub(crate) point_references: Vec<reader::WalkedPoint>,
    /// The number of the feature of each dome read whose closing option bytes are zero.
    pub(crate) plain_domes: Vec<u32>,
    pub(crate) mirrors: Vec<reader::WalkedMirror>,
    /// The fill patterns, in stream order.
    pub(crate) fills: Vec<reader::WalkedFill>,
    pub(crate) starts: Vec<reader::WalkedStart>,
    pub(crate) start_types: Vec<(usize, u32)>,
    pub(crate) plane_face_refs: std::collections::HashMap<usize, Vec<usize>>,
    pub(crate) known_tags: std::collections::HashMap<u16, String>,
    /// The classes whose map index only a long class tag states (`0x7fff` and above), by index.
    pub(crate) long_tags: std::collections::HashMap<u32, String>,
    pub(crate) marks: Vec<reader::MarkOwner>,
    pub(crate) jumped: bool,
    pub(crate) native_body_lists: Vec<reader::V>,
    pub(crate) hole_scopes: Vec<(u32, Vec<u32>)>,
    pub(crate) made_bodies: Vec<(String, Vec<u32>)>,
    pub(crate) hole_targets: Vec<(u32, usize, usize)>,
    pub(crate) cabinet_tails: Vec<reader::CabinetTail>,
    /// Where the suppression flag of each feature stands, by the number of the feature.
    pub(crate) block_flags: WalkedFields,
    pub(crate) scale_tails: Vec<reader::ScaleTail>,
    pub(crate) macro_meshes: Vec<reader::MacroMesh>,
    pub(crate) layout_assumptions: Vec<String>,
    pub(crate) chamfer_identity_tails: Vec<(u32, u16)>,
    pub(crate) bend_tables: Vec<String>,
    pub(crate) helix_ranges: Vec<(Option<u32>, Vec<Vec<f64>>)>,
    pub(crate) fillet_zero_blocks: Vec<(usize, u32)>,
    pub(crate) profile_inputs: Vec<(String, String)>,
    pub(crate) pattern_seeds: Vec<PatternSeeds>,
    pub(crate) sheet_allowances: Vec<(String, [u8; 5])>,
    #[cfg(test)]
    pub(crate) tops: usize,
    pub(crate) stop_site: Option<reader::StopSite>,
    pub(crate) stop_at: usize,
    pub(crate) counter: u32,
    pub(crate) open_at_stop: Vec<usize>,
    /// Tag of the `Chamfer_c` open at the stop after a fillet of `swVersion` 6000 to 9000 was
    /// read through its radius entries or its short end block. `None` otherwise. The chamfer's
    /// mark stays in `marks`; edge spans omit it.
    pub(crate) stopped_in: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WalkStop {
    pub(crate) at: usize,
    pub(crate) counter: u32,
}

impl WalkStop {
    pub(crate) fn unread(resolved: &[u8]) -> Self {
        Self {
            at: 0,
            counter: crate::archive::resolved_count(resolved).unwrap_or(0),
        }
    }
}

impl Walk {
    pub(crate) fn stop(&self) -> Option<WalkStop> {
        matches!(self.status, Status::Stop(_)).then_some(WalkStop {
            at: self.stop_at,
            counter: self.counter,
        })
    }

    pub(crate) fn stop_description(&self) -> Option<String> {
        let Status::Stop(stop) = &self.status else {
            return None;
        };
        let (object, at) = match &self.stop_site {
            Some(site) => (
                site.class.as_ref().map_or_else(
                    || format!("an object of tag {:#06x}", site.tag),
                    |class| format!("an object of class {class}"),
                ),
                site.at,
            ),
            None => ("no object".to_owned(), self.stop_at),
        };
        let reason = match stop {
            reader::Stop::Bad(message) => format!("a rule refused it: {message}"),
            reader::Stop::Unknown(class) => format!("no rule for class {class}"),
            reader::Stop::End(at) => format!("a read ran past the end of the stream at +{at}"),
            reader::Stop::DepthLimit => "the archive object nesting limit stopped it".to_owned(),
            reader::Stop::Refused(_) => "the decode limits refused it".to_owned(),
        };
        Some(format!("{object} at offset {at}: {reason}"))
    }
}

/// A feature pattern's seeds, named through the map indices its seed list
/// references (sldprt.md §2.2, §2.3).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PatternSeeds {
    pub(crate) at: usize,
    pub(crate) pattern: Option<String>,
    pub(crate) seeds: Vec<Option<String>>,
    pub(crate) parameters: Vec<reader::ParameterRecord>,
    /// A circular pattern's axis tail: its seven f64 and the byte after them.
    pub(crate) axis: Option<([f64; 7], u8)>,
    pub(crate) axis_line: bool,
    pub(crate) other_sources: bool,
    /// The u16 after the seed lists of a sketch-driven pattern.
    pub(crate) copy_word: Option<u16>,
    pub(crate) body_sources: Option<(usize, usize)>,
    pub(crate) axis_reference: Option<usize>,
    pub(crate) axis_entity: Option<reader::WalkedEntity>,
    pub(crate) directions: [Option<reader::WalkedEntity>; 2],
    pub(crate) body_carrier: Option<reader::PatternBodyCarrier>,
    pub(crate) mirror_plane: Option<u32>,
    pub(crate) reverse: Option<[bool; 2]>,
    pub(crate) table_pattern: Option<reader::TablePatternData>,
}

fn pattern_seeds(
    lists: &[reader::PatternSeedList],
    positions: &LayeredMap<u32, usize>,
    names: &LayeredMap<usize, String>,
) -> Vec<PatternSeeds> {
    lists
        .iter()
        .map(|list| PatternSeeds {
            at: list.at,
            pattern: names.get(&list.at).cloned(),
            seeds: list
                .seeds
                .iter()
                .map(|seed| {
                    seed.and_then(|index| positions.get(&index))
                        .and_then(|at| names.get(at))
                        .cloned()
                })
                .collect(),
            parameters: list.parameters.clone(),
            axis: list.axis,
            other_sources: list.other_sources,
            copy_word: list.copy_word,
            body_sources: list.body_sources,
            axis_line: list.axis_line,
            axis_reference: list.axis_reference,
            axis_entity: list.axis_entity.clone(),
            directions: list.directions.clone(),
            body_carrier: list.body_carrier.clone(),
            mirror_plane: list.mirror_plane.and_then(|plane| plane.feature),
            reverse: list.reverse,
            table_pattern: list.table_pattern.clone(),
        })
        .collect()
}

/// A sketch's profile body and the stream extent of the profile-family object
/// that holds it (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SketchProfile {
    pub(crate) stream: usize,
    pub(crate) owner_start: usize,
    pub(crate) owner_end: usize,
}

fn sketch_profiles(
    bodies: &[reader::ProfileBody],
    ends: &LayeredMap<usize, usize>,
) -> Vec<SketchProfile> {
    bodies
        .iter()
        .filter_map(|body| {
            Some(SketchProfile {
                stream: body.stream,
                owner_start: body.owner,
                owner_end: *ends.get(&body.owner)?,
            })
        })
        .collect()
}

/// Where the walk of an object stream starts: the map counter at its first
/// object, and that object's offset (§2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Opening {
    pub(crate) counter: u32,
    pub(crate) at: usize,
    /// Whether the walk names a class from a tag that lies above the index its declaration took
    /// (§2.3).
    passed_indices: bool,
}

/// Bytes before the first object of a stream that states its map count: the
/// u32 count and a u16.
const STATED_OPENING_LEN: usize = 6;

impl Opening {
    /// The opening of a stream that states its map count: the u32 count, a
    /// u16, then the first object.
    pub(crate) fn stated(stream: &[u8]) -> Option<Self> {
        Some(Self {
            counter: View::u32_le_at(stream, 0)?,
            at: STATED_OPENING_LEN,
            passed_indices: true,
        })
    }

    pub(crate) fn compound(counter: u32) -> Self {
        Self {
            counter,
            at: crate::archive::COMPOUND_OPENING_LEN,
            passed_indices: true,
        }
    }

    fn probe(counter: u32) -> Self {
        Self {
            counter,
            at: crate::archive::COMPOUND_OPENING_LEN,
            passed_indices: false,
        }
    }
}

struct Rest {
    mates: Vec<reader::V>,
    known: HashMap<u32, Arc<str>>,
    counter: u32,
    last_tag: Option<(usize, u16)>,
}

/// What a stream continues of the stream before it.
pub(crate) struct Carried<'a> {
    /// The class of each map index.
    pub(crate) classes: &'a BTreeMap<u32, String>,
    /// The strings of the objects, by map index.
    pub(crate) strings: Option<&'a BTreeMap<u32, String>>,
}

impl<'a> From<&'a BTreeMap<u32, String>> for Carried<'a> {
    fn from(classes: &'a BTreeMap<u32, String>) -> Self {
        Self {
            classes,
            strings: None,
        }
    }
}

fn read<'b, 'a>(
    ctx: &'b DecodeContext<'b>,
    carried: impl Into<Carried<'a>>,
    resolved: &'b [u8],
    opening: Opening,
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> (Walk, Rest) {
    let carried = carried.into();
    let known = carried
        .classes
        .iter()
        .map(|(&index, name)| (index, Arc::<str>::from(name.as_str())))
        .collect::<HashMap<_, _>>();
    let mut r = reader::Reader::new(ctx, resolved, opening.at, known, opening.counter, ver);
    if !opening.passed_indices {
        r.without_passed_indices();
    }
    if let Some(strings) = carried.strings {
        r.carry_strings(strings);
    }
    let mut top_references = Vec::new();
    #[cfg(test)]
    let mut tops = 0;
    let status = loop {
        if r.p
            .checked_add(1_usize)
            .is_none_or(|next| next >= resolved.len())
        {
            break Status::End;
        }
        let at = r.p;
        match r.ptr(None) {
            Ok(object) => {
                if let reader::Ptr::Ref { index, .. } = object {
                    top_references.push((at, index));
                }
                #[cfg(test)]
                {
                    tops += 1;
                }
            }
            Err(stop) => break Status::Stop(stop),
        }
    };
    let (mut walk, rest) = finish(r, status, names);
    walk.top_references = top_references;
    #[cfg(test)]
    {
        walk.tops = tops;
    }
    (walk, rest)
}

/// What the reader `r` read of its stream, where it ended with `status`.
fn finish(
    mut r: reader::Reader<'_>,
    mut status: Status,
    names: &[crate::records::FeatureInputName],
) -> (Walk, Rest) {
    if status == Status::End && r.p > r.len() {
        status = Status::Stop(reader::Stop::End(r.p));
    }
    let stop_site = r.stop_site.clone().or_else(|| {
        r.last_tag.map(|(at, tag)| reader::StopSite {
            class: None,
            at,
            tag,
        })
    });
    let stopped_in = if matches!(status, Status::Stop(_)) {
        r.stopped_chamfer_after_short_end()
    } else {
        None
    };
    if matches!(&status, Status::Stop(stop) if !matches!(stop, reader::Stop::Refused(_))) {
        if let Err(refusal) = recover_profile_inputs(&mut r, names) {
            status = Status::Stop(refusal);
        }
    }
    let reference_lists = references::lists(&r);
    let weld_beads = references::weld_beads(&r);
    let molds = molds::molds(&r);
    let made_bodies = r.made_bodies.iter();
    let made_bodies = made_bodies
        .filter_map(|(at, ids)| Some((r.names.get(at)?.clone(), ids.clone())))
        .collect();
    let surfaces = surface_words::surfaces(&r);
    let known_tags = r
        .known
        .iter()
        .filter_map(|(&index, name)| u16::try_from(index).ok().map(|tag| (tag, name.to_string())))
        .collect();
    let mut sketches = std::mem::take(&mut r.sketches);
    let indices = r.positions.iter().map(|(&index, &at)| (at, index));
    let indices = indices.collect::<HashMap<_, _>>();
    for sketch in &mut sketches {
        sketch.index = indices.get(&sketch.at).copied();
    }
    let long_tags = r
        .known
        .iter()
        .filter(|(&index, _)| index >= u32::from(LONG_TAG_WORD))
        .map(|(&index, class)| (index, class.to_string()))
        .collect();
    let numbered = r.positions.iter().filter_map(|(&index, at)| {
        let number = *r.feature_numbers.get(at)?;
        (number != UNNUMBERED).then_some(NumberedObject {
            index,
            number,
            at: *at,
        })
    });
    let numbered = numbered.collect();
    let flexes = flex::flexes(&r);
    let walk = Walk {
        strings: BTreeMap::new(),
        top_references: Vec::new(),
        numbered,
        stop_site,
        stop_at: r.p,
        counter: r.counter,
        open_at_stop: if matches!(status, Status::Stop(_)) && r.stop_site.is_some() {
            r.stop_open
        } else {
            Vec::new()
        },
        stopped_in,
        sketch_profiles: sketch_profiles(&r.profile_bodies, &r.ends),
        sketch_planes: r.sketch_planes,
        texts: r.texts,
        document_text: r.document_text,
        sweeps: r.sweeps,
        guides: r.guides,
        selections: r.selections,
        face_refs: r.face_refs,
        end_specs: r.end_specs,
        edge_refs: r.edge_refs.into_iter().collect(),
        entities: r.entity_reads,
        projections: r.projections,
        sketches,
        slots: r.slots,
        shared_sketches: r.shared_sketches,
        reused_profiles: r.reused_profiles,
        groups: r.group_reads,
        contexts: r.contexts,
        fillet_lists: r.fillet_lists,
        edge_radii: r.edge_radii,
        threads: r.threads,
        flat_faces: r.flat_faces,
        flange_edges: r.flange_edges,
        hem_chains: r.hem_chains,
        lines: r.lines,
        member_parts: r.member_parts,
        thread_values: r.thread_values,
        reference_lists,
        surfaces,
        weld_beads,
        molds,
        thin_walls: r.thin_walls,
        wall_caps: r.wall_caps,
        body_moves: r.body_moves,
        turn_ends: r.turn_ends,
        turn_faces: r.turn_faces,
        surface_turns: r.surface_turns,
        flexes,
        chamfers: r.chamfers,
        unlisted_edges: r.unlisted_edges,
        combine_words: r.combine_words,
        mesh_sources: r.mesh_sources,
        macros: r.macros,
        displayed: r.displayed,
        feature_children: r.feature_children,
        nested_features: r.nested_features,
        extensions: r.extensions,
        curve_contacts: r.curve_contacts,
        loft_merges: r.loft_merges,
        split_lines: r.split_lines,
        wraps: r.wraps,
        drafts: r.drafts,
        plane_references: r.plane_references,
        helices: r.helices,
        point_references: r.point_references,
        plain_domes: r.plain_domes,
        mirrors: r.mirrors,
        fills: r.fills,
        starts: r.starts,
        start_types: r.start_types,
        plane_face_refs: r.plane_face_refs.into_map(),
        known_tags,
        long_tags,
        status,
        pattern_seeds: pattern_seeds(&r.pattern_seeds, &r.positions, &r.names),
        sheet_allowances: r.sheet_allowances,
        profile_inputs: r.profile_inputs,
        parameters: r.parameters,
        base_bodies: r.base_bodies,
        marks: r.marks,
        jumped: r.jumped,
        native_body_lists: Arc::unwrap_or_clone(r.native_body_lists),
        hole_scopes: r.hole_scopes,
        made_bodies,
        hole_targets: r.hole_targets,
        cabinet_tails: r.cabinet_tails,
        // The first field of a number counts.
        block_flags: r.block_flags.into_iter().rev().collect(),
        scale_tails: r.scale_tails,
        macro_meshes: r.macro_meshes,
        layout_assumptions: r.layout_assumptions,
        chamfer_identity_tails: r.chamfer_identity_tails,
        bend_tables: r.bend_tables,
        helix_ranges: r.helix_ranges,
        fillet_zero_blocks: r.fillet_zero_blocks,
        #[cfg(test)]
        trace: r.trace,
        #[cfg(test)]
        tops: 0,
    };
    let rest = Rest {
        mates: r.mates,
        known: r.known.into_map(),
        counter: r.counter,
        last_tag: r.last_tag,
    };
    (walk, rest)
}

#[derive(Debug, Clone)]
pub(crate) struct MateWalk {
    pub(crate) status: Status,
    pub(crate) mates: Vec<reader::V>,
}

pub(crate) fn walk_mates(
    ctx: &DecodeContext<'_>,
    map: &BTreeMap<u32, String>,
    resolved: &[u8],
    mates: &[u8],
    ver: Option<u32>,
) -> Result<Option<MateWalk>, cadmpeg_core::CodecError> {
    let Some(opening) = Opening::stated(resolved) else {
        return Ok(None);
    };
    let (first, rest) = read(ctx, map, resolved, opening, ver, &[]);
    if let Status::Stop(reader::Stop::Refused(limit)) = &first.status {
        return Err((*limit).into());
    }
    if first.status == Status::Stop(reader::Stop::DepthLimit) {
        return Err(depth_refusal(ctx));
    }
    if first.status != Status::End || View::u32_le_at(mates, 0) != Some(rest.counter) {
        return Ok(None);
    }
    let known = rest
        .known
        .iter()
        .map(|(&index, name)| (index, name.to_string()))
        .collect::<BTreeMap<_, _>>();
    let Some(opening) = Opening::stated(mates) else {
        return Ok(None);
    };
    let (walk, rest) = read(ctx, &known, mates, opening, ver, &[]);
    if let Status::Stop(reader::Stop::Refused(limit)) = &walk.status {
        return Err((*limit).into());
    }
    Ok(Some(MateWalk {
        status: walk.status,
        mates: rest.mates,
    }))
}

/// What the walk of the `Config-N` stream `config` of a part reads. `None` where the walk does not
/// read the stream to its end.
pub(crate) fn walk_part(
    ctx: &DecodeContext<'_>,
    config: &[u8],
    ver: Option<u32>,
) -> Result<Option<Walk>, cadmpeg_core::CodecError> {
    let first = crate::archive::first_map_index(config);
    let mut r = reader::Reader::new(ctx, config, 0, HashMap::new(), first, ver);
    let read = r.ptr(Some(&["moPart_c"]));
    if let Err(reader::Stop::Refused(limit)) = read {
        return Err(limit.into());
    }
    if r.check_depth_stop().is_err() {
        return Err(depth_refusal(ctx));
    }
    Ok(part_walk(r, read.is_ok()))
}

/// Walk `resolved` (a `Config-N-ResolvedFeatures` stream) from `opening` with
/// what its `Config-N` stream ended with (`ftop.run`).
pub(crate) fn walk_configuration<'a>(
    ctx: &DecodeContext<'_>,
    carried: impl Into<Carried<'a>>,
    resolved: &[u8],
    opening: Opening,
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> Result<Walk, cadmpeg_core::CodecError> {
    refusal_as_error(read(ctx, carried, resolved, opening, ver, names).0)
}

fn refusal_as_error(walk: Walk) -> Result<Walk, cadmpeg_core::CodecError> {
    if let Status::Stop(reader::Stop::Refused(limit)) = &walk.status {
        return Err((*limit).into());
    }
    Ok(walk)
}

pub(crate) type ConfirmedMap = (crate::archive::ClassIndexMap, bool);

pub(crate) struct ConfigurationMap {
    pub(crate) map: Result<ConfirmedMap, i64>,
    /// What the walk of the `Config-N` stream reads, where it holds a part and the walk reads it
    /// to its end.
    pub(crate) part: Option<Walk>,
}

pub(crate) fn configuration_map(
    ctx: &DecodeContext<'_>,
    config: &[u8],
    resolved: &[u8],
    ver: Option<u32>,
) -> Result<Option<ConfigurationMap>, cadmpeg_core::CodecError> {
    let Some(count) = crate::archive::resolved_features_count(resolved) else {
        return Ok(None);
    };
    let stream = ObjectStream::new(config, resolved, ctx);
    let (exact, part) = exact_class_index_map(ctx, config, &stream, count, ver)?;
    let map = match exact {
        ExactMap::Read(map) | ExactMap::Seeded(map) => {
            Ok((crate::archive::ClassIndexMap::stated(map), true))
        }
        ExactMap::None => match crate::archive::scan_object_stream(&stream, count)? {
            ClassIndexScan::Reconciled(map) => Ok((map, true)),
            ClassIndexScan::Ended { reached, classes } if reached == i64::from(count) => {
                Ok((crate::archive::ClassIndexMap::stated(classes), false))
            }
            ClassIndexScan::Ended { reached, .. } => Err(reached),
        },
    };
    Ok(Some(ConfigurationMap { map, part }))
}

/// The map counter of a compound-file part's `ResolvedFeatures` stream
/// (§2.2).
#[derive(Debug)]
pub(crate) enum CompoundCount {
    Reconciled {
        count: u32,
        map: crate::archive::ClassIndexMap,
        tag_at: usize,
    },
    Pinned(u32),
    Unreferenced,
    Unpinned(Unpinned),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unpinned {
    MapPastProbe,
    NoTag,
    Candidates(usize),
    NoneReadsPast,
    Tie(u32, u32),
    Refused,
}

impl std::fmt::Display for Unpinned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MapPastProbe => f.write_str(
                "its class map reaches the counter from which the pin probes the stream",
            ),
            Self::NoTag => f.write_str(
                "its walk stops before a tag of a class it declares, so no tag pins a count",
            ),
            Self::Candidates(candidates) => write!(
                f,
                "the tag that would pin the count gives {candidates} candidate counts, more \
                 than {PIN_CANDIDATES}"
            ),
            Self::NoneReadsPast => {
                f.write_str("no walk from a candidate count reads past the tag that would pin it")
            }
            Self::Tie(first, second) => write!(
                f,
                "the walks from candidate counts {first} and {second} read equally far, so no \
                 tag pins a count"
            ),
            Self::Refused => f.write_str(
                "the budget of the walks and scans that test the candidate counts refuses them",
            ),
        }
    }
}

const PROBE_COUNTER: u32 = 0x4000;
const PIN_CANDIDATES: usize = 64;

pub(crate) fn compound_count(
    ctx: &DecodeContext<'_>,
    map: &BTreeMap<u32, String>,
    resolved: &[u8],
    ver: Option<u32>,
    scan: impl Fn(
        &DecodeContext<'_>,
        u32,
    ) -> Result<Option<crate::archive::ClassIndexMap>, cadmpeg_core::CodecError>,
) -> Result<CompoundCount, cadmpeg_core::CodecError> {
    let counted = ctx.scratch(resolved.len(), |scratch| {
        let (count, others) = match pin(scratch, map, resolved, ver)? {
            Pin::Pinned { count, others, .. } => (count, others),
            Pin::Unreferenced => return Ok(CompoundCount::Unreferenced),
            Pin::Unpinned(reason) => return Ok(CompoundCount::Unpinned(reason)),
        };
        let Some(bounded) = scan(scratch, count)? else {
            return Ok(CompoundCount::Pinned(count));
        };
        for other in others {
            if scan(scratch, other)?.is_some() {
                return Ok(CompoundCount::Pinned(count));
            }
        }
        Ok(match pin(scratch, &bounded.classes, resolved, ver)? {
            Pin::Pinned {
                count: repinned,
                tag_at,
                ..
            } if repinned == count => CompoundCount::Reconciled {
                count,
                map: bounded,
                tag_at,
            },
            _ => CompoundCount::Pinned(count),
        })
    })?;
    Ok(counted.unwrap_or(CompoundCount::Unpinned(Unpinned::Refused)))
}

enum Pin {
    Pinned {
        count: u32,
        tag_at: usize,
        others: Vec<u32>,
    },
    Unreferenced,
    Unpinned(Unpinned),
}

fn pin(
    ctx: &DecodeContext<'_>,
    map: &BTreeMap<u32, String>,
    resolved: &[u8],
    ver: Option<u32>,
) -> Result<Pin, cadmpeg_core::CodecError> {
    let last = map.keys().next_back().copied().unwrap_or(0);
    if last >= PROBE_COUNTER {
        return Ok(Pin::Unpinned(Unpinned::MapPastProbe));
    }
    let Some(first) = i64::from(last).checked_add(crate::archive::DECLARATION_INDICES) else {
        return Ok(Pin::Unpinned(Unpinned::MapPastProbe));
    };
    let (probe, rest) = read(ctx, map, resolved, Opening::probe(PROBE_COUNTER), ver, &[]);
    let probe = refusal_as_error(probe)?;
    if probe.status == Status::End {
        return Ok(Pin::Unreferenced);
    }
    let Some((at, _)) = rest.last_tag else {
        return Ok(Pin::Unpinned(Unpinned::NoTag));
    };
    let Some((index, _)) = crate::word::class_tag_at(resolved, at)
        .filter(|&(index, end)| probe.stop_at == end && !rest.known.contains_key(&index))
    else {
        return Ok(Pin::Unpinned(Unpinned::NoTag));
    };
    let candidates = rest
        .known
        .keys()
        .filter_map(|&key| key.checked_sub(PROBE_COUNTER))
        .filter_map(|offset| index.checked_sub(offset))
        .filter(|&counter| i64::from(counter) >= first)
        .collect::<std::collections::BTreeSet<_>>();
    if candidates.len() > PIN_CANDIDATES {
        return Ok(Pin::Unpinned(Unpinned::Candidates(candidates.len())));
    }
    let mut scored = Vec::new();
    for counter in candidates {
        let walk = refusal_as_error(read(ctx, map, resolved, Opening::probe(counter), ver, &[]).0)?;
        if at < walk.stop_at && walk.stop_at <= resolved.len() {
            let ended = walk.status == Status::End;
            let reach = if ended { resolved.len() } else { walk.stop_at };
            scored.push(((ended, reach), counter));
        }
    }
    scored.sort_unstable();
    Ok(match scored.as_slice() {
        [] => Pin::Unpinned(Unpinned::NoneReadsPast),
        [.., (second, other), (best, count)] if second == best => {
            Pin::Unpinned(Unpinned::Tie(*other, *count))
        }
        [others @ .., (_, count)] => Pin::Pinned {
            count: *count,
            tag_at: at,
            others: others.iter().map(|&(_, counter)| counter).collect(),
        },
    })
}

enum ExactMap {
    Read(BTreeMap<u32, String>),
    Seeded(BTreeMap<u32, String>),
    None,
}

fn exact_class_index_map(
    ctx: &DecodeContext<'_>,
    config: &[u8],
    stream: &ObjectStream<'_, '_, '_>,
    count: u32,
    ver: Option<u32>,
) -> Result<(ExactMap, Option<Walk>), cadmpeg_core::CodecError> {
    let first = crate::archive::first_map_index(config);
    let mut r = reader::Reader::new(ctx, config, 0, HashMap::new(), first, ver);
    let read = r.ptr(Some(&["moPart_c", "moAssembly_c"]));
    if let Err(reader::Stop::Refused(limit)) = read {
        return Err(limit.into());
    }
    if r.check_depth_stop().is_err() {
        return Err(depth_refusal(ctx));
    }
    let checkpoints = std::mem::take(&mut r.checkpoints);
    let read = read.is_ok();
    let part = part_walk(r, read);
    let Some(last) = checkpoints.last() else {
        return Ok((ExactMap::None, part));
    };
    if read && last.at == config.len() && last.counter == count {
        return Ok((ExactMap::Read(known_map(last)), part));
    }
    for checkpoint in checkpoints.iter().rev() {
        let seed = crate::archive::Seed {
            at: checkpoint.at,
            known: known_map(checkpoint),
            next: checkpoint.counter,
        };
        if let Some(map) = crate::archive::seeded_class_index_map(stream, count, seed)? {
            return Ok((ExactMap::Seeded(map), part));
        }
    }
    Ok((ExactMap::None, part))
}

/// What `r` read from a `Config-N` stream, where the stream holds a part and `r` read it to its end.
fn part_walk(r: reader::Reader<'_>, read: bool) -> Option<Walk> {
    let part = r.trace.first();
    let part = part.is_some_and(|object| &*object.class == "moPart_c");
    (read && part && r.p == r.len()).then(|| {
        let strings = r.strings_by_index();
        let (walk, _) = finish(r, Status::End, &[]);
        Walk { strings, ..walk }
    })
}

fn known_map(checkpoint: &reader::Checkpoint) -> BTreeMap<u32, String> {
    checkpoint
        .known
        .iter()
        .map(|(&index, name)| (index, name.to_string()))
        .collect()
}

#[derive(Debug, Default)]
pub(crate) struct BaseBodyRecovery {
    pub(crate) body: Option<reader::BaseBody>,
    pub(crate) depth_stopped: bool,
}

pub(crate) fn recover_base_body(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    name_offset: usize,
    expected_name: &str,
    version: Option<u32>,
) -> Result<BaseBodyRecovery, cadmpeg_core::CodecError> {
    use crate::layout::{
        feature_object_block_tail_compact as compact, feature_object_block_tail_short as short,
    };

    ctx.charge_entities(1, "read standalone SLDPRT imported head")?;
    let _guard = ctx.enter_nested_limit("read standalone SLDPRT imported head")?;
    let reading = read_base_body(ctx, payload, name_offset, expected_name, version, None)?;
    if reading.body.is_some() || reading.depth_stopped {
        return Ok(reading);
    }
    let Some(search) = payload.get(name_offset..) else {
        return Ok(BaseBodyRecovery::default());
    };
    for relative in memchr::memmem::find_iter(search, &[0xff, 0xff, 0, 0]) {
        let Some(relative) = relative.checked_sub(1).filter(|&at| {
            search
                .get(at..)
                .is_some_and(rules::feature::opens_with_tail_marker)
        }) else {
            continue;
        };
        let Some(marker) = name_offset.checked_add(relative) else {
            continue;
        };
        for (length, compact) in [(short::LEN, false), (compact::LEN, true)] {
            if !compact
                && marker
                    .checked_add(short::TWO)
                    .and_then(|at| View::u16_le_at(payload, at))
                    != Some(2)
            {
                continue;
            }
            let Some(head) = marker
                .checked_add(length)
                .filter(|start| *start < payload.len())
            else {
                continue;
            };
            let reading = read_base_body(
                ctx,
                payload,
                name_offset,
                expected_name,
                version,
                Some(BodyFrame {
                    tail: marker,
                    head,
                    compact,
                }),
            )?;
            if reading.body.is_some() || reading.depth_stopped {
                return Ok(reading);
            }
        }
    }
    Ok(BaseBodyRecovery::default())
}

#[derive(Clone, Copy)]
struct BodyFrame {
    tail: usize,
    head: usize,
    compact: bool,
}

fn read_base_body(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    name_offset: usize,
    expected_name: &str,
    version: Option<u32>,
    body_offset: Option<BodyFrame>,
) -> Result<BaseBodyRecovery, cadmpeg_core::CodecError> {
    let mut r = reader::Reader::new(
        ctx,
        payload,
        name_offset,
        HashMap::new(),
        0x8000_0000,
        version,
    );
    r.compact_base_body = body_offset.is_some_and(|frame| frame.compact);
    r.open.push((Arc::from("moBaseBody_c"), name_offset));
    r.depth = 1;
    let result = (|| {
        expected_field_class(&mut r, "moNodeName_c")?;
        let (name, mut properties) = if let Some(frame) = body_offset {
            let name = match r.ptr(Some(&["moNodeName_c"]))? {
                reader::Ptr::Obj { value, .. } => value.as_str().map(str::to_owned),
                _ => None,
            };
            r.p = frame.head;
            (
                name,
                rules::feature::base_body::basebody_head_fields(&mut r)?,
            )
        } else {
            let (name, head) = rules::feature::base_body::basebody_head(&mut r)?;
            (name, head.unwrap_or_default())
        };
        if name.as_deref() != Some(expected_name)
            || [("h", "1"), ("f", "0"), ("t", "0"), ("g", "0"), ("x", "0")]
                .iter()
                .any(|(key, value)| {
                    properties
                        .get(&format!("BaseBodyHead_{key}"))
                        .map(String::as_str)
                        != Some(*value)
                })
        {
            return Ok(None);
        }
        if let Some(frame) = body_offset {
            let len = frame
                .head
                .checked_sub(frame.tail)
                .ok_or_else(|| reader::bad("base body frame tail past head"))?;
            let bytes = r.copy_bytes(frame.tail, len)?;
            properties.insert("BaseBodyBlockTailData".into(), r.hex_bytes(&bytes)?);
        }
        let tail = expected_field_class(&mut r, "moPMarkRecord_c")
            .and_then(|()| rules::feature::base_body::basebody_tail(&mut r, &mut properties));
        let tail_unread = tail.is_err();
        if let Err(reader::Stop::Refused(limit)) = tail {
            return Err(reader::Stop::Refused(limit));
        }
        Ok(Some(reader::BaseBody {
            lane: String::new(),
            name: expected_name.to_owned(),
            properties,
            assumed: true,
            tail_unread,
        }))
    })();
    match result {
        Err(reader::Stop::Refused(limit)) => Err(limit.into()),
        result => Ok(BaseBodyRecovery {
            depth_stopped: r.check_depth_stop().is_err(),
            body: result.unwrap_or_default(),
        }),
    }
}

fn expected_field_class(r: &mut reader::Reader<'_>, expected: &str) -> reader::Res<()> {
    if let Some(index) = r.class_tag_at(r.p) {
        if let Some(class) = r.known.get(&index) {
            if &**class != expected {
                return Err(reader::bad("inconsistent imported field class"));
            }
        } else {
            r.known.insert(index, Arc::from(expected));
        }
    }
    Ok(())
}
