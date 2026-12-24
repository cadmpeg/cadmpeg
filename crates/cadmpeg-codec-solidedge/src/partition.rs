// SPDX-License-Identifier: Apache-2.0
//! Parasolid stream framing.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{ParseError, View};
use cadmpeg_core::CodecError;
use cadmpeg_parasolid::deltas::pmark_state::PmarkState;
use cadmpeg_parasolid::deltas::section::SectionKind;
use cadmpeg_parasolid::records::deltas::{DeltasEnd, EventContent, Metadata};
use cadmpeg_parasolid::records::DeltasRecords;

#[derive(Debug)]
pub(crate) struct PartitionError(CodecError);

impl From<ParseError> for PartitionError {
    fn from(error: ParseError) -> Self {
        Self(error.into())
    }
}

impl From<PartitionError> for CodecError {
    fn from(error: PartitionError) -> Self {
        error.0
    }
}

pub(crate) fn payload(mut stream: View<'_>) -> Result<View<'_>, PartitionError> {
    if stream.window().starts_with(b"PS") {
        return Ok(stream);
    }
    let marker = b"**END_OF_HEADER";
    let bytes = stream.window();
    let start = bytes
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "Parasolid text header is incomplete".into(),
            ))
        })?;
    let end = bytes
        .get(start..)
        .and_then(|bytes| bytes.iter().position(|byte| *byte == b'\n'))
        .and_then(|length| start.checked_add(length + 1))
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "Parasolid header line is incomplete".into(),
            ))
        })?;
    stream.req_take(end)?;
    let payload = stream.req_take_child(stream.remaining())?;
    if !payload.window().starts_with(b"PS") {
        return Err(PartitionError(CodecError::Malformed(
            "Parasolid binary signature is absent".into(),
        )));
    }
    Ok(payload)
}

pub(crate) fn schema(
    mut payload: View<'_>,
) -> Result<cadmpeg_parasolid::OwnedSchemaToken, PartitionError> {
    payload.req_take(2)?;
    let description_len = payload.req_u32_be()?;
    let count = payload
        .counted(u64::from(description_len), 1)
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "invalid Parasolid description length".into(),
            ))
        })?;
    payload.req_take(count.get())?;
    let schema_len = payload.req_u32_be()?;
    let count = payload.counted(u64::from(schema_len), 1).ok_or_else(|| {
        PartitionError(CodecError::Malformed(
            "invalid Parasolid schema length".into(),
        ))
    })?;
    let bytes = payload.req_take(count.get())?;
    cadmpeg_parasolid::find_schema_token(bytes)
        .filter(|token| token.value().len() == bytes.len())
        .map(Into::into)
        .ok_or_else(|| {
            PartitionError(CodecError::Malformed(
                "invalid Parasolid schema declaration".into(),
            ))
        })
}

/// Verify that a paired Parasolid delta stream proves the primary stream holds
/// the sole current tip state (§10). Returns `Ok(None)` when proven, or
/// `Ok(Some(reason))` explaining why `partition.primary-state-assumed` stays
/// charged.
pub(crate) fn delta_state_assumption(
    delta: View<'_>,
    label: &str,
) -> Result<Option<String>, CodecError> {
    let payload = match payload(delta) {
        Ok(payload) => payload,
        Err(PartitionError(error @ CodecError::ResourceLimit(_))) => return Err(error),
        Err(PartitionError(error)) => {
            return Ok(Some(format!(
                "primary {label} paired delta stream header is incomplete or malformed: {error}; \
                 whether another saved delta or rollback state exists is unconfirmed"
            )));
        }
    };
    let records = match DeltasRecords::read(payload.window()) {
        Ok(records) => records,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            return Ok(Some(format!(
                "primary {label} paired delta stream does not read: {error}; whether another \
                 saved delta or rollback state exists is unconfirmed"
            )));
        }
    };
    if *records.end() != DeltasEnd::Complete {
        return Ok(Some(format!(
            "primary {label} paired delta stream did not frame completely; whether another saved \
             delta or rollback state exists is unconfirmed"
        )));
    }
    if let Err(reason) = verify_delta_marks(&records) {
        return Ok(Some(format!(
            "primary {label} {reason}; whether another saved delta or rollback state exists is \
             unconfirmed"
        )));
    }
    Ok(None)
}

#[derive(Clone, Copy)]
enum DeltaState {
    Incomplete,
    Empty,
    NonEmpty,
}

#[derive(Clone, Copy)]
enum PendingSection {
    Start,
    AfterLeading(bool),
    AfterSection,
    AfterPmark { last: PmarkState, has_nodes: bool },
}

fn finish_pmark_state(last: PmarkState, has_nodes: bool) -> DeltaState {
    if last.preceding().is_some() {
        DeltaState::Incomplete
    } else if has_nodes {
        DeltaState::NonEmpty
    } else {
        DeltaState::Empty
    }
}

fn verify_delta_marks(records: &DeltasRecords<'_>) -> Result<(), String> {
    let mut current: Option<PmarkState> = None;
    let mut current_delta = DeltaState::Incomplete;
    let mut marks = BTreeMap::<u32, PmarkState>::new();
    let mut delta_states = BTreeMap::<u32, DeltaState>::new();
    let mut pending = PendingSection::Start;
    let mut has_content = false;
    let mut section_marks = Vec::<PmarkState>::new();

    let open_pmark =
        |sec_marks: Vec<PmarkState>, sec_nonempty: bool, states: &mut BTreeMap<u32, DeltaState>| {
            if let Some((&last, earlier)) = sec_marks.split_last() {
                for mark in earlier {
                    states.insert(mark.xmt(), DeltaState::Empty);
                }
                PendingSection::AfterPmark {
                    last,
                    has_nodes: sec_nonempty,
                }
            } else {
                PendingSection::AfterSection
            }
        };

    for event in records.events() {
        match event.content() {
            EventContent::PartitionPrefix(prefix)
                if current.replace(prefix.current_pmark()).is_some() =>
            {
                return Err("paired delta stream has more than one partition prefix".to_owned());
            }
            EventContent::Instance(_) => has_content = true,
            EventContent::Metadata(Metadata::Map { entries, .. }) => {
                if !entries.is_empty() {
                    has_content = true;
                }
            }
            EventContent::Metadata(Metadata::Pmark(mark)) => {
                if marks.insert(mark.xmt(), *mark).is_some() {
                    return Err(format!("paired delta stream repeats mark {}", mark.xmt()));
                }
                section_marks.push(*mark);
            }
            EventContent::Metadata(Metadata::Terminator { closes, .. }) => {
                let sec_nonempty = std::mem::take(&mut has_content);
                let sec_marks = std::mem::take(&mut section_marks);
                pending = match (pending, *closes) {
                    (PendingSection::Start, SectionKind::Leading) => {
                        PendingSection::AfterLeading(sec_nonempty)
                    }
                    (PendingSection::Start, SectionKind::Map) => {
                        current_delta = if sec_nonempty {
                            DeltaState::NonEmpty
                        } else {
                            DeltaState::Empty
                        };
                        PendingSection::AfterSection
                    }
                    (PendingSection::AfterLeading(lead), SectionKind::Map) => {
                        current_delta = if lead || sec_nonempty {
                            DeltaState::NonEmpty
                        } else {
                            DeltaState::Empty
                        };
                        PendingSection::AfterSection
                    }
                    (PendingSection::Start | PendingSection::AfterLeading(_), kind) => {
                        current_delta = DeltaState::Incomplete;
                        if kind == SectionKind::Pmark {
                            open_pmark(sec_marks, sec_nonempty, &mut delta_states)
                        } else {
                            PendingSection::AfterSection
                        }
                    }
                    (PendingSection::AfterPmark { last, has_nodes }, SectionKind::Map) => {
                        delta_states.insert(
                            last.xmt(),
                            if has_nodes || sec_nonempty {
                                DeltaState::NonEmpty
                            } else {
                                DeltaState::Empty
                            },
                        );
                        PendingSection::AfterSection
                    }
                    (PendingSection::AfterPmark { last, has_nodes }, kind) => {
                        delta_states.insert(last.xmt(), finish_pmark_state(last, has_nodes));
                        if kind == SectionKind::Pmark {
                            open_pmark(sec_marks, sec_nonempty, &mut delta_states)
                        } else {
                            PendingSection::AfterSection
                        }
                    }
                    (PendingSection::AfterSection, SectionKind::Pmark) => {
                        open_pmark(sec_marks, sec_nonempty, &mut delta_states)
                    }
                    (PendingSection::AfterSection, _) => PendingSection::AfterSection,
                };
            }
            _ => {}
        }
    }
    match pending {
        PendingSection::Start | PendingSection::AfterLeading(_) => {
            current_delta = DeltaState::Incomplete;
        }
        PendingSection::AfterPmark { last, has_nodes } => {
            delta_states.insert(last.xmt(), finish_pmark_state(last, has_nodes));
        }
        PendingSection::AfterSection => {}
    }

    let Some(current) = current else {
        return Err("paired delta stream has no partition prefix".to_owned());
    };
    if marks.insert(current.xmt(), current).is_some() {
        return Err(format!(
            "paired delta stream repeats current mark {}",
            current.xmt()
        ));
    }
    delta_states.insert(current.xmt(), current_delta);
    if current.delta_is_forward() {
        return Err(format!(
            "current mark {} carries a forward delta",
            current.xmt()
        ));
    }
    if let Some(following) = current.first_following() {
        return Err(format!(
            "current mark {} has a following mark ({following}) in the paired delta stream",
            current.xmt()
        ));
    }
    if let Some(sibling) = current.next_sibling().or(current.prev_sibling()) {
        return Err(format!(
            "current mark {} has a sibling mark ({sibling}) in the paired delta stream",
            current.xmt()
        ));
    }
    check_pmark_tree(&marks)?;
    let mut cursor = Some(current.xmt());
    while let Some(xmt) = cursor {
        let mark = marks[&xmt];
        let state = delta_states.get(&xmt).copied();
        if mark.preceding().is_none() {
            if matches!(state, Some(DeltaState::NonEmpty)) {
                return Err(format!(
                    "paired delta stream main line is invalid: initial mark {} carries delta \
                     content",
                    mark.identifier()
                ));
            }
            break;
        }
        if mark.delta_is_forward() {
            return Err(format!(
                "paired delta stream main line is invalid: main-line mark {} has a forward delta",
                mark.identifier()
            ));
        }
        if !matches!(state, Some(DeltaState::Empty | DeltaState::NonEmpty)) {
            return Err(format!(
                "paired delta stream main line is invalid: delta of mark {} is incomplete",
                mark.identifier()
            ));
        }
        cursor = mark.preceding();
    }
    Ok(())
}

/// Verify that `marks` forms one rooted ordered tree reachable from its unique
/// initial mark via `first_following` and `next_sibling`, with matching
/// `preceding` and `prev_sibling` back-links and no detached nodes or cycles.
fn check_pmark_tree(marks: &BTreeMap<u32, PmarkState>) -> Result<(), String> {
    let mut root: Option<u32> = None;
    for (&xmt, &mark) in marks {
        if mark.preceding().is_none() {
            if root.replace(xmt).is_some() {
                return Err("paired delta stream has more than one initial mark".to_owned());
            }
            if mark.prev_sibling().is_some() || mark.next_sibling().is_some() {
                return Err(format!("initial mark {xmt} carries a sibling link"));
            }
        }
    }
    let Some(root) = root else {
        return Err("paired delta stream has 0 initial marks".to_owned());
    };
    let mut visited = BTreeSet::new();
    let mut stack = vec![(root, None, None)];
    while let Some((xmt, expected_parent, expected_prev)) = stack.pop() {
        if !visited.insert(xmt) {
            return Err(format!(
                "paired delta stream has a cyclic link at mark {xmt}"
            ));
        }
        let Some(mark) = marks.get(&xmt) else {
            return Err(format!("paired delta stream names absent mark {xmt}"));
        };
        if mark.preceding() != expected_parent {
            return Err(format!("mark {xmt} has an inconsistent preceding link"));
        }
        if mark.prev_sibling() != expected_prev {
            return Err(format!(
                "mark {xmt} has an inconsistent previous sibling link"
            ));
        }
        if let Some(next) = mark.next_sibling() {
            stack.push((next, expected_parent, Some(xmt)));
        }
        if let Some(child) = mark.first_following() {
            stack.push((child, Some(xmt), None));
        }
    }
    if visited.len() != marks.len() {
        return Err(
            "paired delta stream contains unreachable or inconsistently linked marks".to_owned(),
        );
    }
    Ok(())
}

/// What the bodies of a saved partition or transmit are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Content {
    /// `STREAM<n>`: the body state of the document.
    Primary,
    /// `CNSTRCT<n>`: construction bodies only.
    Construction,
}

/// The framing kind of a saved kernel body stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A `.P_B` partition stream.
    Partition,
    /// A `.X_B` part transmit stream.
    Transmit,
}

/// One classified kernel body stream under `PARASOLID/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stream<'a> {
    pub(crate) content: Content,
    pub(crate) kind: Kind,
    pub(crate) index: &'a str,
}

/// Classify the saved partition or transmit stream at `path`.
pub(crate) fn classify(path: &str) -> Option<Stream<'_>> {
    let (storage, name) = path.split_once('/')?;
    if !storage.eq_ignore_ascii_case("PARASOLID") {
        return None;
    }
    let split = name.len().checked_sub(4)?;
    let stem = name.get(..split)?;
    let ext = name.get(split..)?;
    let kind = if ext.eq_ignore_ascii_case(".P_B") {
        Kind::Partition
    } else if ext.eq_ignore_ascii_case(".X_B") {
        Kind::Transmit
    } else {
        return None;
    };
    let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|byte| byte.is_ascii_digit());
    let prefix_match = |prefix: &str| {
        (stem.len() > prefix.len() && stem[..prefix.len()].eq_ignore_ascii_case(prefix))
            .then(|| &stem[prefix.len()..])
            .filter(|index| is_digits(index))
    };
    if let Some(index) = prefix_match("STREAM") {
        return Some(Stream {
            content: Content::Primary,
            kind,
            index,
        });
    }
    if kind == Kind::Partition {
        if let Some(index) = prefix_match("CNSTRCT") {
            return Some(Stream {
                content: Content::Construction,
                kind,
                index,
            });
        }
    }
    None
}

/// The content of the saved partition or transmit at `path`, or `None` for another stream.
pub(crate) fn content(path: &str) -> Option<Content> {
    classify(path).map(|stream| stream.content)
}

/// Role classification of a non-primary partition or transmit stream under
/// `PARASOLID/` (§10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OtherKind {
    /// `SKETCH.P_B`: wire or general-body cache of sketch curves.
    SketchCache,
    /// `DESIGNREGIONS.P_B`: sheet-body cache of planar sketch and face regions.
    DesignRegionsCache,
    /// `STREAM<n>S<m>.P_B`: simplified body state.
    Simplified,
    /// `STREAM<n>FLAT<m>.P_B`: flat-pattern body state.
    FlatPattern,
    /// `REFERENCE.P_B`: reference body partition.
    Reference,
    /// `SVSKETCH.P_B`: section-view sketch wire body.
    SectionViewSketch,
    /// Any other non-primary `.P_B` or `.X_B` stream.
    Other,
}

fn has_stream_subindex(stem: &str, marker: char) -> bool {
    let Some(rest) = stem.strip_prefix("STREAM") else {
        return false;
    };
    let Some((first, second)) = rest.split_once(marker) else {
        return false;
    };
    !first.is_empty()
        && first.bytes().all(|byte| byte.is_ascii_digit())
        && !second.is_empty()
        && second.bytes().all(|byte| byte.is_ascii_digit())
}

fn has_stream_flat(stem: &str) -> bool {
    let Some(rest) = stem.strip_prefix("STREAM") else {
        return false;
    };
    let Some((first, second)) = rest.split_once("FLAT") else {
        return false;
    };
    !first.is_empty()
        && first.bytes().all(|byte| byte.is_ascii_digit())
        && !second.is_empty()
        && second.bytes().all(|byte| byte.is_ascii_digit())
}

/// Classify a non-primary partition or transmit stream under `PARASOLID/`.
pub(crate) fn classify_other(path: &str) -> Option<OtherKind> {
    let upper = path.to_ascii_uppercase();
    let rest = upper.strip_prefix("PARASOLID/")?;
    if !(rest.ends_with(".P_B") || rest.ends_with(".X_B")) || content(&upper).is_some() {
        return None;
    }
    if rest.contains('/') {
        return Some(OtherKind::Other);
    }
    let Some(stem) = rest.strip_suffix(".P_B") else {
        return Some(OtherKind::Other);
    };
    Some(match stem {
        "SKETCH" => OtherKind::SketchCache,
        "DESIGNREGIONS" => OtherKind::DesignRegionsCache,
        "REFERENCE" => OtherKind::Reference,
        "SVSKETCH" => OtherKind::SectionViewSketch,
        _ if has_stream_subindex(stem, 'S') => OtherKind::Simplified,
        _ if has_stream_flat(stem) => OtherKind::FlatPattern,
        _ => OtherKind::Other,
    })
}

/// Whether `path` names a partition or transmit stream of another role than [`Content`].
#[cfg(test)]
pub(crate) fn is_other(path: &str) -> bool {
    classify_other(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_parasolid::pointer;
    use cadmpeg_parasolid::test_support::transmit::transmit_prefix;

    fn write_linked_mark(out: &mut Vec<u8>, mark: TestMark) {
        for value in [
            mark.xmt,
            mark.preceding,
            mark.first_following,
            mark.next_sibling,
            mark.prev_sibling,
        ] {
            pointer::write(out, value).expect("valid test XMT");
        }
        for _ in 0..4 {
            out.extend_from_slice(&0_u32.to_be_bytes());
        }
        out.push(u8::from(mark.forward));
        out.extend_from_slice(&mark.identifier.to_be_bytes());
    }

    fn write_empty_map(out: &mut Vec<u8>) {
        out.extend_from_slice(&[0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 1]);
    }

    #[derive(Clone, Copy)]
    struct TestMark {
        xmt: u32,
        preceding: u32,
        first_following: u32,
        next_sibling: u32,
        prev_sibling: u32,
        forward: bool,
        identifier: u32,
    }

    fn synthetic_delta_stream(current: TestMark, others: &[TestMark]) -> Vec<u8> {
        let mut bytes =
            b"**PART1;\nFORMAT=binary;\nGUISE=transmit_deltas;\n**END_OF_HEADER****\n".to_vec();
        bytes.extend_from_slice(&transmit_prefix(
            b": TRANSMIT FILE (deltas) created by test",
            b"SCH_3201222_32001_13006",
        ));
        bytes.extend_from_slice(&229_u16.to_be_bytes());
        bytes.extend_from_slice(&0_u32.to_be_bytes());
        bytes.extend_from_slice(&3_u16.to_be_bytes());
        bytes.push(0xff);
        pointer::write(&mut bytes, 2).expect("partition XMT");
        pointer::write(&mut bytes, current.xmt).expect("current XMT");
        bytes.extend_from_slice(&current.identifier.to_be_bytes());
        bytes.extend_from_slice(&4_u16.to_be_bytes());
        bytes.push(0xff);
        write_linked_mark(&mut bytes, current);
        // Leading section terminator + empty map section + map terminator.
        write_empty_map(&mut bytes);
        for &mark in others {
            bytes.extend_from_slice(&4_u16.to_be_bytes());
            write_linked_mark(&mut bytes, mark);
            if mark.preceding == 1 {
                // Close final PMARK section at EOF.
                bytes.extend_from_slice(&[0, 1, 0, 1]);
            } else {
                write_empty_map(&mut bytes);
            }
        }
        bytes
    }

    fn check_delta(bytes: &[u8]) -> Option<String> {
        delta_state_assumption(View::over_retained(bytes), "partition")
            .expect("synthetic delta check")
    }

    #[test]
    fn delta_tip_mark_without_following_or_siblings_clears_assumption() {
        let current = TestMark {
            xmt: 12,
            preceding: 11,
            first_following: 1,
            next_sibling: 1,
            prev_sibling: 1,
            forward: false,
            identifier: 3,
        };
        let middle = TestMark {
            xmt: 11,
            preceding: 10,
            first_following: 12,
            next_sibling: 1,
            prev_sibling: 1,
            forward: false,
            identifier: 2,
        };
        let initial = TestMark {
            xmt: 10,
            preceding: 1,
            first_following: 11,
            next_sibling: 1,
            prev_sibling: 1,
            forward: false,
            identifier: 1,
        };
        let stream = synthetic_delta_stream(current, &[middle, initial]);
        assert_eq!(check_delta(&stream), None);
    }

    #[test]
    fn delta_tip_mark_with_following_mark_keeps_assumption() {
        let current = TestMark {
            xmt: 11,
            preceding: 10,
            first_following: 12,
            next_sibling: 1,
            prev_sibling: 1,
            forward: false,
            identifier: 2,
        };
        let following = TestMark {
            xmt: 12,
            preceding: 11,
            first_following: 1,
            next_sibling: 1,
            prev_sibling: 1,
            forward: true,
            identifier: 3,
        };
        let initial = TestMark {
            xmt: 10,
            preceding: 1,
            first_following: 11,
            next_sibling: 1,
            prev_sibling: 1,
            forward: false,
            identifier: 1,
        };
        let stream = synthetic_delta_stream(current, &[following, initial]);
        let note = check_delta(&stream).expect("following mark keeps assumption");
        assert!(note.contains("following mark (12)"), "{note}");
    }

    #[test]
    fn delta_tip_mark_with_sibling_mark_keeps_assumption() {
        let next_case = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 12,
                prev_sibling: 1,
                forward: false,
                identifier: 2,
            },
            &[
                TestMark {
                    xmt: 12,
                    preceding: 10,
                    first_following: 1,
                    next_sibling: 1,
                    prev_sibling: 11,
                    forward: true,
                    identifier: 3,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        let note = check_delta(&next_case).expect("next sibling keeps assumption");
        assert!(note.contains("sibling mark (12)"), "{note}");

        let prev_case = synthetic_delta_stream(
            TestMark {
                xmt: 12,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 11,
                forward: false,
                identifier: 3,
            },
            &[
                TestMark {
                    xmt: 11,
                    preceding: 10,
                    first_following: 1,
                    next_sibling: 12,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 2,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        let note = check_delta(&prev_case).expect("prev sibling keeps assumption");
        assert!(note.contains("sibling mark (11)"), "{note}");
    }

    #[test]
    fn delta_damaged_links_and_incomplete_streams_keep_assumption() {
        let hidden_child = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 2,
            },
            &[
                TestMark {
                    xmt: 12,
                    preceding: 11,
                    first_following: 1,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 3,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        assert!(check_delta(&hidden_child).is_some());

        let broken_sibling = synthetic_delta_stream(
            TestMark {
                xmt: 12,
                preceding: 11,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 3,
            },
            &[
                TestMark {
                    xmt: 11,
                    preceding: 10,
                    first_following: 12,
                    next_sibling: 13,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 2,
                },
                TestMark {
                    xmt: 13,
                    preceding: 10,
                    first_following: 1,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 4,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        assert!(check_delta(&broken_sibling).is_some());

        let bad_parent_ffol = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 2,
            },
            &[TestMark {
                xmt: 10,
                preceding: 1,
                first_following: 99,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 1,
            }],
        );
        assert!(check_delta(&bad_parent_ffol).is_some());

        let forward_current = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: true,
                identifier: 2,
            },
            &[TestMark {
                xmt: 10,
                preceding: 1,
                first_following: 11,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 1,
            }],
        );
        assert!(check_delta(&forward_current).is_some());

        let mut truncated = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 2,
            },
            &[TestMark {
                xmt: 10,
                preceding: 1,
                first_following: 11,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 1,
            }],
        );
        truncated.pop();
        assert!(check_delta(&truncated).is_some());

        let detached_self = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 2,
            },
            &[
                TestMark {
                    xmt: 12,
                    preceding: 12,
                    first_following: 12,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 3,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        assert!(check_delta(&detached_self).is_some());

        let detached_cycle = synthetic_delta_stream(
            TestMark {
                xmt: 11,
                preceding: 10,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 2,
            },
            &[
                TestMark {
                    xmt: 12,
                    preceding: 13,
                    first_following: 13,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 3,
                },
                TestMark {
                    xmt: 13,
                    preceding: 12,
                    first_following: 12,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 4,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        assert!(check_delta(&detached_cycle).is_some());

        let forward_ancestor = synthetic_delta_stream(
            TestMark {
                xmt: 12,
                preceding: 11,
                first_following: 1,
                next_sibling: 1,
                prev_sibling: 1,
                forward: false,
                identifier: 3,
            },
            &[
                TestMark {
                    xmt: 11,
                    preceding: 10,
                    first_following: 12,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: true,
                    identifier: 2,
                },
                TestMark {
                    xmt: 10,
                    preceding: 1,
                    first_following: 11,
                    next_sibling: 1,
                    prev_sibling: 1,
                    forward: false,
                    identifier: 1,
                },
            ],
        );
        let note = check_delta(&forward_ancestor).expect("forward ancestor keeps assumption");
        assert!(note.contains("forward delta"), "{note}");
    }

    #[test]
    fn header_length_follows_its_terminal_line() {
        for prefix in [b"**PART1;\n".as_slice(), b"**PART1;\nKEY=STREAM12;\n"] {
            let mut bytes = prefix.to_vec();
            bytes.extend_from_slice(b"**END_OF_HEADER****\nPS\0\0");
            let root = View::over_retained(&bytes);
            let inner = payload(root).expect("complete transmit header");
            assert_eq!(inner.window(), b"PS\0\0");
            assert_eq!(inner.location().space, root.location().space);
        }
        assert!(payload(View::over_retained(b"**END_OF_HEADER")).is_err());
        assert!(payload(View::over_retained(b"**END_OF_HEADER\nZZ")).is_err());
    }

    #[test]
    fn schema_uses_the_declared_header_field() {
        let description = b": TRANSMIT FILE (partition) SCH_DESCRIPTION";
        let declared = b"SCH_999_13006";
        let bytes = transmit_prefix(description, declared);
        assert_eq!(
            schema(View::over_retained(&bytes))
                .expect("schema field")
                .value(),
            "SCH_999_13006"
        );
    }

    #[test]
    fn other_partitions_are_classified_by_role() {
        assert_eq!(
            classify_other("PARASOLID/SKETCH.P_B"),
            Some(OtherKind::SketchCache)
        );
        assert_eq!(
            classify_other("parasolid/designregions.p_b"),
            Some(OtherKind::DesignRegionsCache)
        );
        assert_eq!(
            classify_other("parasolid/stream0s2.p_b"),
            Some(OtherKind::Simplified)
        );
        assert_eq!(
            classify_other("parasolid/stream0flat1.p_b"),
            Some(OtherKind::FlatPattern)
        );
        assert_eq!(
            classify_other("PARASOLID/REFERENCE.P_B"),
            Some(OtherKind::Reference)
        );
        assert_eq!(
            classify_other("PARASOLID/SVSKETCH.P_B"),
            Some(OtherKind::SectionViewSketch)
        );
        assert_eq!(
            classify_other("PARASOLID/SKETCH.X_B"),
            Some(OtherKind::Other)
        );
        assert_eq!(
            classify_other("PARASOLID/CNSTRCT0.X_B"),
            Some(OtherKind::Other)
        );
        assert_eq!(
            classify_other("PARASOLID/sub/SKETCH.P_B"),
            Some(OtherKind::Other)
        );
        assert_eq!(classify_other("PARASOLID/STREAM0.P_B"), None);
    }

    #[test]
    fn other_partitions_are_kernel_partitions_without_a_stream_index() {
        for path in [
            "PARASOLID/SKETCH.P_B",
            "PARASOLID/SKETCH.X_B",
            "PARASOLID/CNSTRCT0.X_B",
            "parasolid/stream0flat1.p_b",
            "parasolid/stream0s2.p_b",
            "PARASOLID/sub/STREAM0.P_B",
        ] {
            assert!(is_other(path), "{path}");
        }
        for path in [
            "PARASOLID/STREAM0.P_B",
            "PARASOLID/STREAM0.X_B",
            "PARASOLID/CNSTRCT0.P_B",
            "PARASOLID/STREAM0.D_B",
            "PARASOLID/SKETCH.D_B",
            "other/SKETCH.P_B",
        ] {
            assert!(!is_other(path), "{path}");
        }
    }

    #[test]
    fn partition_paths_have_a_numeric_stream_index() {
        for path in ["PARASOLID/STREAM0.P_B", "parasolid/stream12.p_b"] {
            assert_eq!(content(path), Some(Content::Primary));
            assert_eq!(
                classify(path).map(|stream| stream.kind),
                Some(Kind::Partition)
            );
        }
        for path in ["PARASOLID/STREAM0.X_B", "parasolid/stream12.x_b"] {
            assert_eq!(content(path), Some(Content::Primary));
            assert_eq!(
                classify(path).map(|stream| stream.kind),
                Some(Kind::Transmit)
            );
        }
        for path in ["PARASOLID/CNSTRCT0.P_B", "parasolid/cnstrct12.p_b"] {
            assert_eq!(content(path), Some(Content::Construction));
        }
        for path in [
            "STREAM0.P_B",
            "STREAM0.X_B",
            "PARASOLID/STREAM.P_B",
            "PARASOLID/STREAM.X_B",
            "PARASOLID/STREAM0.D_B",
            "PARASOLID/STREAM0A.P_B",
            "PARASOLID/STREAM0A.X_B",
            "PARASOLID/STREAM0.P_B.bak",
            "PARASOLID/STREAM0.X_B.bak",
            "PARASOLID/sub/STREAM0.P_B",
            "PARASOLID/sub/STREAM0.X_B",
            "other/STREAM0.P_B",
            "other/STREAM0.X_B",
            "PARASOLID/CNSTRCT.P_B",
            "PARASOLID/CNSTRCT0.X_B",
            "PARASOLID/CNSTRCT0.D_B",
            "PARASOLID/SKETCH.P_B",
            "PARASOLID/a\u{00e9}bxy",
        ] {
            assert_eq!(content(path), None, "{path}");
        }
    }
}
