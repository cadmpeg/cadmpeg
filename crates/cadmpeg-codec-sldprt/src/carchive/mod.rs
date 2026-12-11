//! An exact reader of the MFC `CArchive` object graph in a configuration's
//! `Contents/Config-N-ResolvedFeatures` stream (`docs/formats/sldprt.md` § 2.3).
//!
//! The stream continues the class map of `Contents/Config-N`: its leading u32
//! is the map count at which that stream ended, and its class tags name that
//! stream's indices ([`crate::archive::class_index_map`]). From there every
//! object is read by its class's rule, so the map counter stays exact and a
//! class tag inside the stream names one class.

mod profile_inputs;
use profile_inputs::recover_profile_inputs;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, View};

#[cfg(test)]
mod tests;

pub(crate) mod reader;
pub(crate) mod rules;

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
    /// The `moPMarkRecord_c` objects read, each with the named object that
    /// holds it.
    pub(crate) marks: Vec<reader::MarkOwner>,
    pub(crate) native_body_lists: Vec<reader::V>,
    pub(crate) cabinet_tails: Vec<reader::CabinetTail>,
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
    Some(Walk {
        stop_site,
        stop_at: r.p,
        sketch_profiles: sketch_profiles(&r.profile_bodies, &r.ends),
        status,
        pattern_seeds: pattern_seeds(&r.pattern_seeds, &r.positions, &r.names),
        sheet_allowances: r.sheet_allowances,
        profile_inputs: r.profile_inputs,
        parameters: r.parameters,
        base_bodies: r.base_bodies,
        marks: r.marks,
        native_body_lists: r.native_body_lists,
        cabinet_tails: r.cabinet_tails,
        layout_assumptions: r.layout_assumptions,
        #[cfg(test)]
        trace: r.trace,
        #[cfg(test)]
        tops,
    })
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

pub(crate) fn recover_base_body(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    name_offset: usize,
    expected_name: &str,
    version: Option<u32>,
) -> Result<Option<reader::BaseBody>, cadmpeg_core::CodecError> {
    use crate::layout::{
        feature_object_block_tail_compact as compact, feature_object_block_tail_short as short,
    };

    ctx.charge_entities(1, "read standalone SLDPRT imported head")?;
    let _guard = ctx.enter_nested_limit("read standalone SLDPRT imported head")?;
    if let Some(body) = read_base_body(ctx, payload, name_offset, expected_name, version, None)? {
        return Ok(Some(body));
    }
    let Some(search) = payload.get(name_offset..) else {
        return Ok(None);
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
            if let Some(body) = read_base_body(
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
            )? {
                return Ok(Some(body));
            }
        }
    }
    Ok(None)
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
) -> Result<Option<reader::BaseBody>, cadmpeg_core::CodecError> {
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
            (name, rules::feature::basebody_head_fields(&mut r)?)
        } else {
            rules::feature::basebody_head(&mut r)?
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
            .and_then(|()| rules::feature::basebody_tail(&mut r, &mut properties));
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
        Ok(value) => Ok(value),
        Err(reader::Stop::Refused(limit)) => Err(limit.into()),
        Err(_) => Ok(None),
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
