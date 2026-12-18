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

use cadmpeg_core::decode::{DecodeContext, View};

#[cfg(test)]
mod tests;

pub(crate) mod reader;
pub(crate) mod rules;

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
    /// Walked `moFaceRef_c` face references, in stream order.
    pub(crate) face_refs: Vec<reader::WalkedFaceReference>,
    /// Indices into `face_refs` by enclosing `moCompRefPlane_c` tag position.
    pub(crate) plane_face_refs: std::collections::HashMap<usize, Vec<usize>>,
    /// Class names known from `Config-N` and walked declarations, by u16 map tag.
    pub(crate) known_tags: std::collections::HashMap<u16, String>,
    /// The `moPMarkRecord_c` objects read, each with the named object that
    /// holds it.
    pub(crate) marks: Vec<reader::MarkOwner>,
    pub(crate) native_body_lists: Vec<reader::V>,
    /// The body identifiers each hole wizard cuts, by its object id.
    pub(crate) hole_scopes: Vec<(u32, Vec<u32>)>,
    pub(crate) cabinet_tails: Vec<reader::CabinetTail>,
    /// The scale factors of the `moScale_c` objects read.
    pub(crate) scale_tails: Vec<reader::ScaleTail>,
    /// `(vertex_count, face_count)` of walked `moMacroFeature_c` mesh parts.
    pub(crate) macro_meshes: Vec<(u32, u32)>,
    pub(crate) layout_assumptions: Vec<String>,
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
}

impl Walk {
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
    /// Whether the pattern's object holds a seed identity record or a
    /// temporary-axis carrier.
    pub(crate) other_sources: bool,
    /// The serialized body list position and its member count.
    pub(crate) body_sources: Option<(usize, usize)>,
    /// The position of the serialized axis pointer.
    pub(crate) axis_reference: Option<usize>,
    /// The native values of a body pattern.
    pub(crate) body_carrier: Option<reader::PatternBodyCarrier>,
    /// The feature source id of the mirror pattern's `moCompRefPlane_c`.
    pub(crate) mirror_plane: Option<u32>,
}

/// The seeds of `lists`, named through `positions` and `names`.
fn pattern_seeds(
    lists: &[reader::PatternSeedList],
    positions: &HashMap<u32, usize>,
    names: &HashMap<usize, String>,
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
            axis_reference: list.axis_reference,
            body_carrier: list.body_carrier.clone(),
            mirror_plane: list.mirror_plane.and_then(|plane| plane.feature),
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
    ends: &HashMap<usize, usize>,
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
    read(ctx, known, resolved, ver, names).map(|(walk, _)| walk)
}

/// What a walk leaves besides its [`Walk`].
struct Rest {
    /// The mate objects read, as [`rules::feature::mate`] summarises them.
    mates: Vec<reader::V>,
    /// The class map when the walk ended.
    known: HashMap<u32, Arc<str>>,
    /// The map counter when the walk ended.
    counter: u32,
}

fn read<'b>(
    ctx: &'b DecodeContext<'b>,
    known: &BTreeMap<u32, String>,
    resolved: &'b [u8],
    ver: Option<u32>,
    names: &[crate::records::FeatureInputName],
) -> Option<(Walk, Rest)> {
    let counter = View::u32_le_at(resolved, 0)?;
    let known = known
        .iter()
        .map(|(&index, name)| (index, Arc::<str>::from(name.as_str())))
        .collect::<HashMap<_, _>>();
    let mut r = reader::Reader::new(ctx, resolved, 6, known, counter, ver);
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
    let stop_site = r.stop_site.clone().or_else(|| {
        r.last_tag.map(|(at, tag)| reader::StopSite {
            class: None,
            at,
            tag,
        })
    });
    if matches!(&status, Status::Stop(stop) if !matches!(stop, reader::Stop::Refused(_))) {
        if let Err(refusal) = recover_profile_inputs(&mut r, names) {
            status = Status::Stop(refusal);
        }
    }
    let known_tags = r
        .known
        .iter()
        .filter_map(|(&index, name)| u16::try_from(index).ok().map(|tag| (tag, name.to_string())))
        .collect();
    let walk = Walk {
        stop_site,
        stop_at: r.p,
        sketch_profiles: sketch_profiles(&r.profile_bodies, &r.ends),
        sketch_planes: r.sketch_planes,
        face_refs: r.face_refs,
        plane_face_refs: r.plane_face_refs,
        known_tags,
        status,
        pattern_seeds: pattern_seeds(&r.pattern_seeds, &r.positions, &r.names),
        sheet_allowances: r.sheet_allowances,
        profile_inputs: r.profile_inputs,
        parameters: r.parameters,
        base_bodies: r.base_bodies,
        marks: r.marks,
        native_body_lists: r.native_body_lists,
        hole_scopes: r.hole_scopes,
        cabinet_tails: r.cabinet_tails,
        scale_tails: r.scale_tails,
        macro_meshes: r.macro_meshes,
        layout_assumptions: r.layout_assumptions,
        #[cfg(test)]
        trace: r.trace,
        #[cfg(test)]
        tops,
    };
    let rest = Rest {
        mates: r.mates,
        known: r.known,
        counter: r.counter,
    };
    Some((walk, rest))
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
    let Some((first, rest)) = read(ctx, map, resolved, ver, &[]) else {
        return Ok(None);
    };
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
    let Some((walk, rest)) = read(ctx, &known, mates, ver, &[]) else {
        return Ok(None);
    };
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
    let walk = walk(ctx, map, resolved, ver, names);
    if let Some(Status::Stop(reader::Stop::Refused(limit))) = walk.as_ref().map(|walk| &walk.status)
    {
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
    let exact = exact_class_index_map(ctx, config, resolved, count, ver)?;
    Ok(Some(match exact {
        ExactMap::Read(map) | ExactMap::Seeded(map) => {
            Ok((crate::archive::ClassIndexMap::stated(map), true))
        }
        ExactMap::None => match crate::archive::class_index_scan(config, count, resolved, ctx)? {
            Ok(map) => Ok((map, true)),
            Err(reached) => {
                match crate::archive::count_matched_class_index_map(config, count, resolved, ctx)? {
                    Some(map) => Ok((crate::archive::ClassIndexMap::stated(map), false)),
                    None => Err(reached),
                }
            }
        },
    }))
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
    resolved: &[u8],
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
        if let Some(map) =
            crate::archive::seeded_class_index_map(config, count, resolved, ctx, seed)?
        {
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
/// when it lies in 9000..=40000. `None` when the file declares neither: the
/// walk does not substitute a grammar for an undeclared dialect.
pub(crate) fn walk_version(declared: Option<&str>, config: &[u8]) -> Option<u32> {
    if let Some(version) = declared.and_then(|value| value.trim().parse::<u32>().ok()) {
        return Some(version);
    }
    View::u32_le_at(config, 22).filter(|value| (9000..=40000).contains(value))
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
    for relative in memchr::memmem::find_iter(search, &[0, 0xff, 0xff, 0, 0]) {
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
            rules::feature::base_body::basebody_head(&mut r)?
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
