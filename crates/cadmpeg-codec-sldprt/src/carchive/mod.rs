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

mod profile_inputs;
use profile_inputs::recover_profile_inputs;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::archive::{ClassIndexScan, ObjectStream};
use cadmpeg_core::decode::{DecodeContext, View};

#[cfg(test)]
mod tests;

pub(crate) mod declaration;
mod layered_map;
pub(crate) mod reader;
pub(crate) mod references;
pub(crate) mod rules;
pub(crate) mod word;

use layered_map::LayeredMap;

/// The first map index that a class tag states in its long form.
const LONG_TAG_INDEX_FROM: u32 = 0x7fff;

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

/// How a walk ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Status {
    /// Every top-level object was read to the end of the stream.
    End,
    /// A rule stopped the walk.
    Stop(reader::Stop),
}

/// A walk of one `ResolvedFeatures` stream.
#[derive(Debug, Clone)]
pub(crate) struct Walk {
    pub(crate) status: Status,
    /// Every object opened, in order.
    #[cfg(test)]
    pub(crate) trace: Vec<reader::Trace>,
    /// Parameter objects read.
    pub(crate) parameters: Vec<reader::ParameterRecord>,
    pub(crate) base_bodies: Vec<reader::BaseBody>,
    /// The sketch profile bodies read, each with the extent of the
    /// profile-family object that holds it.
    pub(crate) sketch_profiles: Vec<SketchProfile>,
    /// The plane pointers of the `sgSketch` tails read, in stream order.
    pub(crate) sketch_planes: Vec<reader::SketchPlanePointer>,
    /// The sketch texts read to their end, in stream order.
    pub(crate) texts: Vec<reader::WalkedText>,
    /// The sweeps read, by the features of their section and path.
    pub(crate) sweeps: Vec<reader::WalkedSweep>,
    /// Walked `moFaceRef_c` face references, in stream order.
    pub(crate) face_refs: Vec<reader::WalkedFaceReference>,
    /// What each component of a reference names, with the position after it, in stream order.
    pub(crate) entities: Vec<(usize, Option<reader::WalkedEntity>)>,
    /// What the components of each object list of a fillet name, by the tag position of the list.
    pub(crate) fillet_lists: Vec<reader::WalkedList>,
    /// The radii of single edges of fillets, in stream order.
    pub(crate) edge_radii: Vec<reader::WalkedRadius>,
    /// The edge references whose every entry has a list, by the place of their marker.
    pub(crate) edge_refs: Vec<(usize, Vec<Vec<u32>>)>,
    /// Every `moEndSpec_c` object read, in stream order.
    pub(crate) end_specs: Vec<reader::WalkedEndSpec>,
    /// Where each component in an assembly context stands.
    pub(crate) contexts: Vec<reader::WalkedContext>,
    /// The modeled threads read.
    pub(crate) threads: Vec<reader::WalkedThread>,
    /// The name of each flat pattern read and the list of its fixed face.
    pub(crate) flat_faces: Vec<(String, Vec<u32>)>,
    /// The sketch lines that references name and hold.
    pub(crate) lines: Vec<reader::WalkedLine>,
    /// The values of the cosmetic threads read, in stream order.
    pub(crate) thread_values: Vec<reader::ThreadValues>,
    /// Where each thin wall spec starts, and its wall type.
    pub(crate) thin_walls: Vec<(usize, u32)>,
    /// Where each end of a revolution starts, and its end condition.
    pub(crate) turn_ends: Vec<(usize, u32)>,
    /// Where the data of each revolved surface starts, and its reverse byte.
    pub(crate) surface_turns: Vec<(usize, u32)>,
    /// The counted lists of references read, in stream order.
    pub(crate) reference_lists: Vec<references::ReferenceList>,
    /// The chamfers read.
    pub(crate) chamfers: Vec<reader::WalkedChamfer>,
    /// Where the closing word of each combine stands, and that word.
    pub(crate) combine_words: Vec<(usize, u32)>,
    /// The macro features that take the mesh of another feature, with the number of that feature,
    /// and those that hold a mesh of their own.
    pub(crate) mesh_sources: Vec<(u32, reader::MeshSource)>,
    /// The lengths that `moDisplayDistanceDim_c` objects show, in metres, each with the position of its
    /// object, and none for a display object of another class.
    pub(crate) displayed: Vec<(usize, Option<f64>)>,
    /// The numbers of the child features that each feature object names, by its own number.
    pub(crate) feature_children: Vec<(u32, Vec<u32>)>,
    /// The surface extensions read, in stream order.
    pub(crate) extensions: Vec<reader::WalkedExtension>,
    /// The curves of the contacts of fill surfaces, in stream order.
    pub(crate) curve_contacts: Vec<reader::WalkedCurveContact>,
    /// The name of each solid loft read and the word that states whether it merges its result, in
    /// stream order.
    pub(crate) loft_merges: Vec<(String, u32)>,
    /// The body mirrors whose plane names one entity, in stream order.
    pub(crate) mirrors: Vec<reader::WalkedMirror>,
    /// Every `moFromEndSpec_c` object read that starts at a named entity, in stream order.
    pub(crate) starts: Vec<reader::WalkedStart>,
    /// Where the start type of each `moFromEndSpec_c` object read stands, and that type.
    pub(crate) start_types: Vec<(usize, u32)>,
    /// Indices into `face_refs` by enclosing `moCompRefPlane_c` tag position.
    pub(crate) plane_face_refs: std::collections::HashMap<usize, Vec<usize>>,
    /// Class names known from `Config-N` and walked declarations, by u16 map tag.
    pub(crate) known_tags: std::collections::HashMap<u16, String>,
    /// The classes whose map index only a long class tag states (`0x7fff` and above), by index.
    pub(crate) long_tags: std::collections::HashMap<u32, String>,
    /// The `moPMarkRecord_c` objects read, each with the named object that
    /// holds it.
    pub(crate) marks: Vec<reader::MarkOwner>,
    /// Whether the walk moved over bytes it did not read, so an object inside
    /// those bytes has no record of its own.
    pub(crate) jumped: bool,
    pub(crate) native_body_lists: Vec<reader::V>,
    /// The body identifiers each hole wizard cuts, by its object id.
    pub(crate) hole_scopes: Vec<(u32, Vec<u32>)>,
    /// The identifiers of the bodies that each named feature makes in its body head.
    pub(crate) made_bodies: Vec<(String, Vec<u32>)>,
    /// The object identifier of each hole whose scope lists bodies, where the list starts, and
    /// its count.
    pub(crate) hole_targets: Vec<(u32, usize, usize)>,
    pub(crate) cabinet_tails: Vec<reader::CabinetTail>,
    /// The offset of the suppression flag of each feature block read whose
    /// twelve bytes follow its inputs, with the object identifier of its named
    /// object, in stream order.
    pub(crate) block_flags: Vec<(u32, usize)>,
    /// The scale factors of the `moScale_c` objects read.
    pub(crate) scale_tails: Vec<reader::ScaleTail>,
    /// `(vertex_count, face_count)` of walked `moMacroFeature_c` mesh parts.
    pub(crate) macro_meshes: Vec<(u32, u32)>,
    pub(crate) layout_assumptions: Vec<String>,
    /// The identity rep and edge reference counts of each chamfer surface-identity tail read, in
    /// stream order.
    pub(crate) chamfer_identity_tails: Vec<(u32, u16)>,
    /// The position and the u32 of each zero block that a fillet below the zero-block version
    /// writes in place of its end block, in stream order.
    pub(crate) fillet_zero_blocks: Vec<(usize, u32)>,
    pub(crate) profile_inputs: Vec<(String, String)>,
    /// The seed lists of the feature patterns read, by name.
    pub(crate) pattern_seeds: Vec<PatternSeeds>,
    pub(crate) sheet_allowances: Vec<(String, [u8; 5])>,
    /// Top-level pointers read.
    #[cfg(test)]
    pub(crate) tops: usize,
    /// The object the walk stopped in, where it stopped.
    pub(crate) stop_site: Option<reader::StopSite>,
    /// The read position at the stop.
    pub(crate) stop_at: usize,
    /// The map counter where the walk ended or stopped.
    pub(crate) counter: u32,
    /// The tag positions of the objects open at the stop, outermost first; empty for a walk that
    /// reached the end.
    pub(crate) open_at_stop: Vec<usize>,
    /// Tag of the `Chamfer_c` open at the stop after a fillet of `swVersion` 6000 to 9000 was
    /// read through its radius entries or its short end block. `None` otherwise. The chamfer's
    /// mark stays in `marks`; edge spans omit it.
    pub(crate) stopped_in: Option<usize>,
}

/// Where a walk that did not reach the end of its stream stopped: the read
/// position and the map counter there. A class declared after the stop has a
/// map index at or above that counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WalkStop {
    pub(crate) at: usize,
    pub(crate) counter: u32,
}

impl WalkStop {
    /// The stop of a `ResolvedFeatures` stream that no walk read: its start,
    /// with the map count the stream opens with, or `0` where it states none.
    pub(crate) fn unread(resolved: &[u8]) -> Self {
        Self {
            at: 0,
            counter: crate::archive::resolved_count(resolved).unwrap_or(0),
        }
    }
}

impl Walk {
    /// Where the walk stopped, `None` for a walk that reached the end.
    pub(crate) fn stop(&self) -> Option<WalkStop> {
        matches!(self.status, Status::Stop(_)).then_some(WalkStop {
            at: self.stop_at,
            counter: self.counter,
        })
    }

    /// What stopped the walk: the object's class (or its raw tag where the
    /// tag names no class), its offset in the stream, and the check that
    /// refused it. `None` for a walk that reached the end.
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
    /// The pattern's name, when its header gave one.
    pub(crate) pattern: Option<String>,
    /// Each seed's name, `None` where the entry names no object this stream
    /// read under a name.
    pub(crate) seeds: Vec<Option<String>>,
    /// The parameter objects the pattern holds.
    pub(crate) parameters: Vec<reader::ParameterRecord>,
    /// A circular pattern's axis tail: its seven f64 and the byte after them.
    pub(crate) axis: Option<([f64; 7], u8)>,
    /// Whether the circular pattern's axis reference is an `moLineRef_w`,
    /// whose tail states a segment of its line.
    pub(crate) axis_line: bool,
    /// Whether the pattern's object holds a seed identity record or a
    /// temporary-axis carrier.
    pub(crate) other_sources: bool,
    /// The serialized body list position and its member count.
    pub(crate) body_sources: Option<(usize, usize)>,
    /// The position of the serialized axis pointer.
    pub(crate) axis_reference: Option<usize>,
    /// What the axis reference names.
    pub(crate) axis_entity: Option<reader::WalkedEntity>,
    /// What the direction references of a linear pattern name, first and second
    /// direction.
    pub(crate) directions: [Option<reader::WalkedEntity>; 2],
    /// The native values of a body pattern.
    pub(crate) body_carrier: Option<reader::PatternBodyCarrier>,
    /// The feature source id of the mirror pattern's `moCompRefPlane_c`.
    pub(crate) mirror_plane: Option<u32>,
    /// A linear pattern's reverse flags, first and second direction.
    pub(crate) reverse: Option<[bool; 2]>,
}

/// The seeds of `lists`, named through `positions` and `names`.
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
            body_sources: list.body_sources,
            axis_line: list.axis_line,
            axis_reference: list.axis_reference,
            axis_entity: list.axis_entity.clone(),
            directions: list.directions.clone(),
            body_carrier: list.body_carrier.clone(),
            mirror_plane: list.mirror_plane.and_then(|plane| plane.feature),
            reverse: list.reverse,
        })
        .collect()
}

/// A sketch's profile body and the stream extent of the profile-family object
/// that holds it (§2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SketchProfile {
    /// Where the body's nested stream starts.
    pub(crate) stream: usize,
    /// Where the holding object's tag starts.
    pub(crate) owner_start: usize,
    /// Where the holding object ends.
    pub(crate) owner_end: usize,
}

/// The profile bodies of `bodies` whose holding object was read to its end.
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
    fn stated(stream: &[u8]) -> Option<Self> {
        Some(Self {
            counter: View::u32_le_at(stream, 0)?,
            at: STATED_OPENING_LEN,
            passed_indices: true,
        })
    }

    /// The opening of a compound-file part's `ResolvedFeatures` stream: a
    /// u16, then the first object, at `counter`, the count at which
    /// `Config-N` ends.
    pub(crate) fn compound(counter: u32) -> Self {
        Self {
            counter,
            at: crate::archive::COMPOUND_OPENING_LEN,
            passed_indices: true,
        }
    }

    /// The opening of a walk that tests a candidate counter: it names no class from a tag above the
    /// index its declaration took, so that reading cannot move the counter a probe chooses.
    fn probe(counter: u32) -> Self {
        Self {
            counter,
            at: crate::archive::COMPOUND_OPENING_LEN,
            passed_indices: false,
        }
    }
}

/// Walk `resolved` (a `Config-N-ResolvedFeatures` stream) with the class map
/// `known` its `Config-N` stream ended with (`ftop.run`): the map count u32,
/// a u16, then top-level objects to the end.
pub(crate) fn walk<'b>(
    ctx: &'b DecodeContext<'b>,
    known: &BTreeMap<u32, String>,
    resolved: &'b [u8],
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> Option<Walk> {
    Some(read(ctx, known, resolved, Opening::stated(resolved)?, ver, names).0)
}

/// What a walk leaves besides its [`Walk`].
struct Rest {
    /// The mate objects read, as [`rules::feature::mate`] summarises them.
    mates: Vec<reader::V>,
    /// The class map when the walk ended.
    known: HashMap<u32, Arc<str>>,
    /// The map counter when the walk ended.
    counter: u32,
    /// The offset and word of the last tag the walk read.
    last_tag: Option<(usize, u16)>,
}

fn read<'b>(
    ctx: &'b DecodeContext<'b>,
    known: &BTreeMap<u32, String>,
    resolved: &'b [u8],
    opening: Opening,
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> (Walk, Rest) {
    let known = known
        .iter()
        .map(|(&index, name)| (index, Arc::<str>::from(name.as_str())))
        .collect::<HashMap<_, _>>();
    let mut r = reader::Reader::new(ctx, resolved, opening.at, known, opening.counter, ver);
    if !opening.passed_indices {
        r.without_passed_indices();
    }
    #[cfg(test)]
    let mut tops = 0;
    let mut status = loop {
        if r.p + 1 >= resolved.len() {
            break Status::End;
        }
        match r.ptr(None) {
            Ok(_) => {
                #[cfg(test)]
                {
                    tops += 1;
                }
            }
            Err(stop) => break Status::Stop(stop),
        }
    };
    if status == Status::End && r.p > resolved.len() {
        // A rule moved past the end of the stream, so the walk misread its last object.
        status = Status::Stop(reader::Stop::End(r.p));
    }
    let stop_site = r.stop_site.clone().or_else(|| {
        r.last_tag.map(|(at, tag)| reader::StopSite {
            class: None,
            at,
            tag,
        })
    });
    // Profile recovery restores the reader and clears the stop. Take the chamfer first.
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
    let made_bodies = r.made_bodies.iter();
    let made_bodies = made_bodies
        .filter_map(|(at, ids)| Some((r.names.get(at)?.clone(), ids.clone())))
        .collect();
    let known_tags = r
        .known
        .iter()
        .filter_map(|(&index, name)| u16::try_from(index).ok().map(|tag| (tag, name.to_string())))
        .collect();
    let long_tags = r
        .known
        .iter()
        .filter(|(&index, _)| index >= LONG_TAG_INDEX_FROM)
        .map(|(&index, class)| (index, class.to_string()))
        .collect();
    let walk = Walk {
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
        sweeps: r.sweeps,
        face_refs: r.face_refs,
        end_specs: r.end_specs,
        edge_refs: r.edge_refs,
        entities: r.entity_reads,
        contexts: r.contexts,
        fillet_lists: r.fillet_lists,
        edge_radii: r.edge_radii,
        threads: r.threads,
        flat_faces: r.flat_faces,
        lines: r.lines,
        thread_values: r.thread_values,
        reference_lists,
        thin_walls: r.thin_walls,
        turn_ends: r.turn_ends,
        surface_turns: r.surface_turns,
        chamfers: r.chamfers,
        combine_words: r.combine_words,
        mesh_sources: r.mesh_sources,
        displayed: r.displayed,
        feature_children: r.feature_children,
        extensions: r.extensions,
        curve_contacts: r.curve_contacts,
        loft_merges: r.loft_merges,
        mirrors: r.mirrors,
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
        block_flags: r.block_flags,
        scale_tails: r.scale_tails,
        macro_meshes: r.macro_meshes,
        layout_assumptions: r.layout_assumptions,
        chamfer_identity_tails: r.chamfer_identity_tails,
        fillet_zero_blocks: r.fillet_zero_blocks,
        #[cfg(test)]
        trace: r.trace,
        #[cfg(test)]
        tops,
    };
    let rest = Rest {
        mates: r.mates,
        known: r.known.into_map(),
        counter: r.counter,
        last_tag: r.last_tag,
    };
    (walk, rest)
}

/// The walk of a configuration's `MatesList` stream.
#[derive(Debug, Clone)]
pub(crate) struct MateWalk {
    pub(crate) status: Status,
    /// The mate objects read, as [`rules::feature::mate`] summarises them.
    pub(crate) mates: Vec<reader::V>,
}

/// Walk a configuration's `MatesList` stream `mates`, which continues the
/// class map that its `ResolvedFeatures` stream `resolved` ends with when
/// read from `map`. `None` when that walk does not reach the end of its
/// stream or ends at another map count than the list's header states. A
/// decode-context refusal is an error, not a stop.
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

/// Walk a configuration's `ResolvedFeatures` stream from `map`, the class
/// map of its `Config-N` stream that reconciles with the stream's count
/// ([`crate::archive::class_index_map`]). A decode-context refusal is an
/// error, not a stop.
pub(crate) fn walk_configuration(
    ctx: &DecodeContext<'_>,
    map: &BTreeMap<u32, String>,
    resolved: &[u8],
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> Result<Option<Walk>, cadmpeg_core::CodecError> {
    walk(ctx, map, resolved, ver, names)
        .map(refusal_as_error)
        .transpose()
}

/// [`walk_configuration`] from `opening`.
pub(crate) fn walk_configuration_from(
    ctx: &DecodeContext<'_>,
    map: &BTreeMap<u32, String>,
    resolved: &[u8],
    opening: Opening,
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> Result<Walk, cadmpeg_core::CodecError> {
    refusal_as_error(read(ctx, map, resolved, opening, ver, names).0)
}

/// `walk`, or the decode-context refusal that stopped it as an error.
fn refusal_as_error(walk: Walk) -> Result<Walk, cadmpeg_core::CodecError> {
    if let Status::Stop(reader::Stop::Refused(limit)) = &walk.status {
        return Err((*limit).into());
    }
    Ok(walk)
}

/// A class map, and whether it reconciles with its stream's map count. The
/// map names the readings its class-index walk assumed.
pub(crate) type ConfirmedMap = (crate::archive::ClassIndexMap, bool);

/// The class map of `config` that the walk of its `ResolvedFeatures` stream
/// `resolved` reads with, and whether the map reconciles with the stream's
/// map count. A map that only matches the count is unconfirmed. `Err` holds
/// the map counter the class-index scan ended at when no map reconciles or
/// matches the count.
pub(crate) fn configuration_map(
    ctx: &DecodeContext<'_>,
    config: &[u8],
    resolved: &[u8],
    ver: Option<u32>,
) -> Result<Option<Result<ConfirmedMap, i64>>, cadmpeg_core::CodecError> {
    let Some(count) = crate::archive::resolved_features_count(resolved) else {
        return Ok(None);
    };
    let stream = ObjectStream::new(config, resolved, ctx);
    let exact = exact_class_index_map(ctx, config, &stream, count, ver)?;
    Ok(Some(match exact {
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
    }))
}

/// The map counter of a compound-file part's `ResolvedFeatures` stream
/// (§2.2).
#[derive(Debug)]
pub(crate) enum CompoundCount {
    /// A tag of a class the stream declares pins the counter, and the
    /// class-index scan of `Config-N` reconciles with it.
    Reconciled {
        /// The counter.
        count: u32,
        /// The map of the class-index scan bounded at the counter.
        map: crate::archive::ClassIndexMap,
        /// The offset of the tag that pins the counter on that map.
        tag_at: usize,
    },
    /// A tag of a class the stream declares pins the counter, and the
    /// class-index scans of `Config-N` do not reconcile with it.
    Pinned(u32),
    /// The walk reads no tag of a class the stream declares, so no tag pins
    /// the counter.
    Unreferenced,
    /// No counter is pinned, for the reason given.
    Unpinned(Unpinned),
}

/// Why no map counter of a compound-file part's `ResolvedFeatures` stream is
/// pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unpinned {
    /// The class map reaches [`PROBE_COUNTER`].
    MapPastProbe,
    /// The walk from [`PROBE_COUNTER`] stops before a tag of a class the
    /// stream declares.
    NoTag,
    /// The tag gives this many candidates, more than [`PIN_CANDIDATES`].
    Candidates(usize),
    /// No candidate's walk reads past the tag.
    NoneReadsPast,
    /// The walks from these two candidates score equally.
    Tie(u32, u32),
    /// The budget of the walks and scans refuses them.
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

/// A map counter above every index a compound-file part's map reaches.
const PROBE_COUNTER: u32 = 0x4000;
/// The most candidate counters the pin walks; a tag that gives more pins
/// none.
const PIN_CANDIDATES: usize = 64;

/// The counter at which `resolved`, a compound-file part's
/// `ResolvedFeatures` stream that continues `map`, opens ([`pin`]). `scan`
/// gives the map of the class-index scan of `Config-N` bounded at a count,
/// where that scan ends at the count. A pinned counter reconciles when
/// `scan` gives a map at it, the pin from that map gives the same counter,
/// and `scan` gives no map at any other candidate whose walk reads past the
/// tag. All these walks and scans charge one budget of their own under
/// `ctx`'s policy, not `ctx`, and a refusal of that budget pins none.
///
/// # Errors
///
/// A refusal of `ctx` itself, or an error of `scan` other than a refusal.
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

/// What the walks of [`pin`] give.
enum Pin {
    /// The counter whose walk scores highest, the offset of the tag that pins
    /// it, and the other candidates whose walks read past that tag.
    Pinned {
        count: u32,
        tag_at: usize,
        others: Vec<u32>,
    },
    /// The walk reads no tag of a class the stream declares.
    Unreferenced,
    /// No counter is pinned.
    Unpinned(Unpinned),
}

/// The pin of the counter at which `resolved` opens on `map`, every walk
/// charged to `ctx`. A walk from [`PROBE_COUNTER`] gives each class the
/// stream declares its offset from the opening; the first tag that names no
/// mapped class names one of those classes, at the opening counter plus its
/// offset. Each offset gives a candidate counter. The stream continues
/// `map`, whose last class declaration also takes the index after it, so a
/// candidate below the last index of `map` plus
/// [`crate::archive::DECLARATION_INDICES`] is no candidate. Of the
/// candidates whose walk reads past the tag, a walk that reads to the end of
/// the stream scores above one that stops, and a walk that stops further
/// scores above one that stops sooner; the highest score pins the counter,
/// and a tie pins none. A refusal is an error.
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
    let first = i64::from(last) + crate::archive::DECLARATION_INDICES;
    let (probe, rest) = read(ctx, map, resolved, Opening::probe(PROBE_COUNTER), ver, &[]);
    let probe = refusal_as_error(probe)?;
    if probe.status == Status::End {
        return Ok(Pin::Unreferenced);
    }
    let Some((at, word)) = rest.last_tag else {
        return Ok(Pin::Unpinned(Unpinned::NoTag));
    };
    let index = u32::from(word & 0x7fff);
    if word == 0xffff
        || word & 0x8000 == 0
        || probe.stop_at != at + 2
        || rest.known.contains_key(&index)
    {
        return Ok(Pin::Unpinned(Unpinned::NoTag));
    }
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

/// The class map the configuration grammar gives.
enum ExactMap {
    /// The grammar read the whole stream and ended at the expected count.
    Read(BTreeMap<u32, String>),
    /// The class-map walk from the grammar's last exact position reached the
    /// expected count.
    Seeded(BTreeMap<u32, String>),
    /// Neither.
    None,
}

/// The class map of `config` read by the configuration grammar
/// ([`rules::config::part`]). A part read to the stream's end gives its map
/// when its counter is `count`. A part read in part gives the map the
/// class-map walk takes from the latest exact position from which that walk
/// reaches `count`.
fn exact_class_index_map(
    ctx: &DecodeContext<'_>,
    config: &[u8],
    stream: &ObjectStream<'_, '_, '_>,
    count: u32,
    ver: Option<u32>,
) -> Result<ExactMap, cadmpeg_core::CodecError> {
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
    let Some(last) = checkpoints.last() else {
        return Ok(ExactMap::None);
    };
    if read.is_ok() && last.at == config.len() && last.counter == count {
        return Ok(ExactMap::Read(known_map(last)));
    }
    for checkpoint in checkpoints.iter().rev() {
        let seed = crate::archive::Seed {
            at: checkpoint.at,
            known: known_map(checkpoint),
            next: checkpoint.counter,
        };
        if let Some(map) = crate::archive::seeded_class_index_map(stream, count, seed)? {
            return Ok(ExactMap::Seeded(map));
        }
    }
    Ok(ExactMap::None)
}

/// A checkpoint's class map.
fn known_map(checkpoint: &reader::Checkpoint) -> BTreeMap<u32, String> {
    checkpoint
        .known
        .iter()
        .map(|(&index, name)| (index, name.to_string()))
        .collect()
}

/// The version the walk reads a configuration with: the declared `swVersion`
/// when it is a number, else the u32 at offset 22 of the `Config-N` stream
/// when it lies in 9000..=40000, else `storage`, the version that the
/// `_MO_VERSION_<n>` storage names give. `None` when the file states none of
/// them: the walk does not substitute a grammar for an undeclared dialect.
pub(crate) fn walk_version(
    declared: Option<&str>,
    config: &[u8],
    storage: Option<&str>,
) -> Option<u32> {
    let decimal = |value: &str| value.trim().parse::<u32>().ok();
    declared
        .and_then(decimal)
        .or_else(|| View::u32_le_at(config, 22).filter(|value| (9000..=40000).contains(value)))
        .or_else(|| storage.and_then(decimal))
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
        let marker = name_offset + relative;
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
            let bytes = r.copy_bytes(frame.tail, frame.head - frame.tail)?;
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
    let saved = r.p;
    let index = (|| {
        let token = r.u16()?;
        Ok::<_, reader::Stop>(if token == 0x7fff {
            let long = r.u32()?;
            (long & 0x8000_0000 != 0).then_some(long & 0x7fff_ffff)
        } else if token != 0xffff && token & 0x8000 != 0 {
            Some(u32::from(token & 0x7fff))
        } else {
            None
        })
    })();
    r.p = saved;
    if let Some(index) = index? {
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
