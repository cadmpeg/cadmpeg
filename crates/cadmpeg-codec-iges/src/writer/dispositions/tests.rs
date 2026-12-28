// SPDX-License-Identifier: Apache-2.0

mod readback;

use crate::test_support::decode;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder, NativeDisposition};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::{appearances, Sources, ENTITY_VIEW_ARENAS};
use crate::IgesCodec;
use readback::{Charged, Compared, Facts, GlobalFacts};

const EXPECTED_UNSUPPORTED: &[(&str, &str)] = &[];

const UNATTRIBUTED: &[(&str, &str)] = &[(
    "compressed_ascii_5_3",
    "Compressed ASCII holds no fixed-column Directory entry to replace by a null entity",
)];

const COMPARED_ARENAS: &[&str] = &["cards", "display_attributes", "entities"];

#[test]
fn every_golden_declaration_reads_back_from_the_written_file() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixtures");
    let mut paths = std::fs::read_dir(&fixtures)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "igs"))
        .collect::<Vec<_>>();
    paths.sort();
    let mut failures = Vec::new();
    let mut unsupported = Vec::new();
    let (mut regenerated, mut dropped) = (0_usize, 0_usize);
    for path in paths {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        match check(&name, &bytes, &mut failures) {
            Ok(counts) => {
                regenerated += counts.0;
                dropped += counts.1;
            }
            Err(step) => unsupported.push((name, step)),
        }
    }
    let unexpected = unsupported
        .iter()
        .filter(|(name, step)| !EXPECTED_UNSUPPORTED.contains(&(name.as_str(), *step)))
        .collect::<Vec<_>>();
    let missing = EXPECTED_UNSUPPORTED
        .iter()
        .filter(|(name, step)| {
            !unsupported
                .iter()
                .any(|(other, other_step)| other == name && other_step == step)
        })
        .collect::<Vec<_>>();
    assert!(
        failures.is_empty() && unexpected.is_empty() && missing.is_empty(),
        "{failures:#?}\nunexpected refusals {unexpected:?}\nlisted refusals that pass {missing:?}"
    );
    assert!(regenerated > 0 && dropped > 0, "{regenerated} {dropped}");
}

fn check(
    name: &str,
    bytes: &[u8],
    failures: &mut Vec<String>,
) -> Result<(usize, usize), &'static str> {
    let checked = readback::write_and_read_back(bytes)?;
    let readback::Checked {
        source,
        native,
        output,
        output_global,
        losses,
        appearances,
    } = &checked;
    let namespace = source.native.namespace_any("iges").unwrap();
    let arenas = namespace.arenas();
    let of = |arena: &str, id: &str| native.disposition("iges", arena, id);
    for (arena, records) in arenas {
        let arena = arena.as_str();
        if COMPARED_ARENAS.contains(&arena) || ENTITY_VIEW_ARENAS.contains(&arena) {
            continue;
        }
        for record in records {
            if of(arena, record.id()) != NativeDisposition::Dropped {
                failures.push(format!(
                    "{name} {}: {arena} is not compared and is not Dropped",
                    record.id()
                ));
            }
        }
    }
    let mut entity_dispositions = BTreeMap::new();
    let mut charged = Charged {
        face_names: losses
            .iter()
            .filter(|loss| loss.starts_with("IGES face name "))
            .filter_map(|loss| loss.rsplit_once(": "))
            .map(|(_, face)| face.to_owned())
            .collect(),
        ..Charged::default()
    };
    let mut sequences = Vec::new();
    for record in arenas.get("entities").into_iter().flatten() {
        let disposition = of("entities", record.id());
        entity_dispositions.insert(record.id().to_owned(), disposition);
        let Some(sequence) = super::directory_sequence(record) else {
            failures.push(format!("{name} {}: no Directory sequence", record.id()));
            continue;
        };
        if disposition != NativeDisposition::Regenerated {
            charged.entities.insert(sequence);
        }
        sequences.push((record.id(), disposition, sequence));
    }
    for record in arenas.get("display_attributes").into_iter().flatten() {
        let source_entity = record.field("source_entity").unwrap();
        let source_entity = source_entity.as_str().unwrap();
        if of("display_attributes", record.id()) == NativeDisposition::Regenerated {
            if entity_dispositions.get(source_entity) != Some(&NativeDisposition::Regenerated) {
                failures.push(format!(
                    "{name} {}: Regenerated, its entity is not",
                    record.id()
                ));
            }
        } else if let Some(sequence) = super::DirectoryId::sequence(source_entity) {
            charged.displays.insert(sequence);
        }
    }
    let source_facts = Facts::of(source, &charged);
    let output_facts = Facts::of(output, &Charged::default());
    let unattributed = UNATTRIBUTED
        .iter()
        .any(|(unattributed, _)| *unattributed == name);
    let mut owned = Vec::new();
    for (id, disposition, sequence) in sequences {
        if unattributed {
            continue;
        }
        let Some(without) = readback::without_entity(bytes, sequence) else {
            failures.push(format!("{name} {id}: no fixed-column Directory entry"));
            continue;
        };
        owned.push((id, disposition, source_facts.changed_in(&without)));
    }
    let claimed = owned
        .iter()
        .filter(|(_, disposition, _)| *disposition == NativeDisposition::Regenerated)
        .flat_map(|(_, _, facts)| facts.keys())
        .collect::<BTreeSet<_>>();
    let claimed_facts = source_facts.claimed(claimed.iter().copied());
    let written_facts = output_facts.buckets(Compared::Regenerated);
    let stated_source = source_facts.buckets(Compared::Dropped);
    let stated_output = output_facts.buckets(Compared::Dropped);
    let entity_charged = |id: &str| {
        readback::decoded_from(id).is_some_and(|sequence| charged.entities.contains(&sequence))
    };
    let (mut regenerated, mut dropped) = (0_usize, 0_usize);
    for (id, disposition, facts) in &owned {
        if *disposition == NativeDisposition::Regenerated {
            regenerated += 1;
            if facts.is_empty() {
                failures.push(format!("{name} {id} Regenerated, states no fact"));
                continue;
            }
            let absent = facts
                .iter()
                .filter(|(_, fact)| written_facts.count(fact) < claimed_facts.count(fact))
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>();
            if absent.len() == facts.len() {
                failures.push(format!(
                    "{name} {id} Regenerated, no fact reads back: {absent:?}"
                ));
            }
            let absent = absent
                .into_iter()
                .filter(|fact_id| !entity_charged(fact_id))
                .collect::<Vec<_>>();
            if !absent.is_empty() {
                failures.push(format!("{name} {id} Regenerated, facts absent: {absent:?}"));
            }
        } else {
            dropped += 1;
            let changed = facts
                .values()
                .any(|fact| stated_output.count(fact) < stated_source.count(fact));
            if !facts.is_empty() && !changed {
                failures.push(format!(
                    "{name} {id} Dropped, every fact reads back: {:?}",
                    facts.keys().collect::<Vec<_>>()
                ));
            }
        }
    }
    for arena in ENTITY_VIEW_ARENAS {
        for record in arenas.get(*arena).into_iter().flatten() {
            let Some(source) = record.field("source_entity") else {
                continue;
            };
            let Some(owner) = entity_dispositions.get(source.as_str().unwrap()) else {
                continue;
            };
            if of(arena, record.id()) != *owner {
                failures.push(format!("{name} {} differs from its entity", record.id()));
            }
        }
    }
    for (arena, written, stated) in [
        (
            "display_attributes",
            readback::display_values(output),
            readback::display_values(source),
        ),
        (
            "colors",
            readback::color_values(output),
            readback::color_values(source),
        ),
    ] {
        let entity_written = arenas
            .get(arena)
            .into_iter()
            .flatten()
            .filter(|record| {
                record
                    .field("source_entity")
                    .and_then(|source| entity_dispositions.get(source.as_str()?).copied())
                    == Some(NativeDisposition::Regenerated)
            })
            .map(cadmpeg_ir::NativeRecord::id)
            .collect::<BTreeSet<_>>();
        for (id, value) in &stated {
            match of(arena, id) {
                NativeDisposition::Regenerated if !readback::holds(written.values(), value) => {
                    failures.push(format!(
                        "{name} {id} Regenerated, its values do not read back: {value}"
                    ));
                }
                NativeDisposition::Dropped
                    if entity_written.contains(id.as_str())
                        && readback::tally(written.values(), value)
                            >= readback::tally(stated.values(), value) =>
                {
                    failures.push(format!(
                        "{name} {id} Dropped while its entity is Regenerated, its values read \
                         back: {value}"
                    ));
                }
                _ => {}
            }
        }
    }
    for (arena, drops, compared, stated, written) in [
        (
            "appearances",
            &appearances.appearances,
            readback::appearance_values(source),
            readback::appearance_values(source),
            readback::appearance_values(output),
        ),
        (
            "appearance_bindings",
            &appearances.bindings,
            readback::binding_values(source, &charged),
            readback::binding_values(source, &Charged::default()),
            readback::binding_values(output, &Charged::default()),
        ),
    ] {
        let kept = compared
            .iter()
            .filter(|(id, _)| !drops.contains_key(*id))
            .map(|(_, value)| value)
            .collect::<Vec<_>>();
        for (id, value) in &compared {
            let Some(reason) = drops.get(id) else {
                if readback::tally(written.values(), value)
                    < readback::tally(kept.iter().copied(), value)
                {
                    failures.push(format!(
                        "{name} {arena} {id} written, does not read back: {value}"
                    ));
                }
                continue;
            };
            let value = &stated[id];
            if readback::tally(written.values(), value) >= readback::tally(stated.values(), value) {
                failures.push(format!(
                    "{name} {arena} {id} charged {reason:?}, reads back: {value}"
                ));
            }
            let charges = |loss: &String| {
                loss.contains(reason)
                    && loss
                        .rsplit_once(": ")
                        .is_some_and(|(_, ids)| ids.split(", ").any(|charged| charged == id))
            };
            if !losses.iter().any(charges) {
                failures.push(format!("{name} {arena} {id} has no loss for {reason:?}"));
            }
        }
    }
    if let Some(source) = GlobalFacts::of(source) {
        match output_global {
            None => failures.push(format!(
                "{name}: the written Global section does not resolve"
            )),
            Some(output) => {
                for names in source.unrestated_in(output) {
                    let charge = |field: &&str| {
                        let prefix = format!("IGES Global {field} ");
                        losses.iter().any(|loss| loss.starts_with(&prefix))
                    };
                    if !names.iter().any(charge) {
                        failures.push(format!("{name}: Global {names:?} changes uncharged"));
                    }
                }
            }
        }
    }
    let owners = card_owners(namespace);
    for card in arenas.get("cards").into_iter().flatten() {
        let section = card.field("section").unwrap();
        let section = section.as_str().unwrap();
        let sequence = card.field("sequence").and_then(|value| value.as_u64());
        let expected = match (section, sequence) {
            ("global" | "terminate", _) => NativeDisposition::Regenerated,
            ("directory" | "parameter", Some(sequence)) => match owners.get(&(section, sequence)) {
                Some(owner) => entity_dispositions[*owner],
                None => NativeDisposition::Dropped,
            },
            _ => NativeDisposition::Dropped,
        };
        if of("cards", card.id()) != expected {
            failures.push(format!("{name} {}: expected {expected:?}", card.id()));
        }
    }
    Ok((regenerated, dropped))
}

fn card_owners(
    namespace: &cadmpeg_ir::native::NativeNamespace,
) -> BTreeMap<(&'static str, u64), &str> {
    let arenas = namespace.arenas();
    let mut pending = BTreeSet::new();
    for card in arenas.get("cards").into_iter().flatten() {
        let section = match card.field("section").unwrap().as_str() {
            Some("directory") => "directory",
            Some("parameter") => "parameter",
            _ => continue,
        };
        if let Some(sequence) = card.field("sequence").and_then(|value| value.as_u64()) {
            pending.insert((section, sequence));
        }
    }
    let mut owners = BTreeMap::new();
    for record in arenas.get("entities").into_iter().flatten() {
        let field = |name: &str| record.field(name).and_then(|value| value.as_u64());
        for (section, start, count) in [
            ("directory", field("directory_sequence"), Some(2)),
            (
                "parameter",
                field("parameter_start"),
                field("parameter_line_count"),
            ),
        ] {
            let Some((start, count)) = start.zip(count) else {
                continue;
            };
            let Some(end) = start.checked_add(count) else {
                continue;
            };
            let range = (section, start)..(section, end);
            while let Some(key) = pending.range(range.clone()).next().copied() {
                pending.remove(&key);
                owners.insert(key, record.id());
            }
        }
    }
    owners
}

const NAMED_BODY: &str = concat!(
    "original fixture                                                        S      1\n",
    "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMG      1\n",
    "M,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;      G      2\n",
    "     116       1       0       0       0       0       0       000010000D      1\n",
    "     116       0       0       1       0                  CENTER       0D      2\n",
    "     196       2       0       0       0       0       0       000010000D      3\n",
    "     196       0       0       1       0                  SPHERE       0D      4\n",
    "     502       3       0       0       0       0       0       000010000D      5\n",
    "     502       0       0       1       1                    POLE       0D      6\n",
    "     508       4       0       0       0       0       0       000010000D      7\n",
    "     508       0       0       1       1                   VLOOP       0D      8\n",
    "     510       5       0       0       0       0       0       000010000D      9\n",
    "     510       0     -13       1       1                    FACE       0D     10\n",
    "     514       6       0       0       0       0       0       000000000D     11\n",
    "     514       0     -13       1       2                   SHELL       0D     12\n",
    "     314       7       0       0       0       0       0       000000200D     13\n",
    "     314       0       0       1       0                   COLOR       0D     14\n",
    "     406       8       0       0       0       0       0       000010000D     15\n",
    "     406       0       0       1      15                    NAME       0D     16\n",
    "116,0,0,0,0;                                                           1P      1\n",
    "196,1,1;                                                               3P      2\n",
    "502,1,0,0,1;                                                           5P      3\n",
    "508,1,1,5,1,0,0;                                                       7P      4\n",
    "510,3,1,1,7;                                                           9P      5\n",
    "514,1,9,1,0,1,15;                                                     11P      6\n",
    "314,20,40,60,6Hcustom;                                                13P      7\n",
    "406,1,7HBRACKET;                                                      15P      8\n",
    "S0000001G0000002D0000016P0000008                                        T      1\n",
);

#[test]
fn a_named_body_colour_and_a_body_name_read_back() {
    let mut failures = Vec::new();
    check("named_body", NAMED_BODY.as_bytes(), &mut failures).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(NAMED_BODY.as_bytes())
        .ok()
        .unwrap();
    let native = &checked.native;
    for (arena, id, disposition) in [
        (
            "entities",
            "iges:entity:directory#13",
            NativeDisposition::Regenerated,
        ),
        (
            "entities",
            "iges:entity:directory#15",
            NativeDisposition::Regenerated,
        ),
        (
            "colors",
            "iges:presentation:color#D13",
            NativeDisposition::Regenerated,
        ),
        (
            "display_attributes",
            "iges:presentation:display-attributes#D11",
            NativeDisposition::Regenerated,
        ),
        (
            "display_attributes",
            "iges:presentation:display-attributes#D13",
            NativeDisposition::Regenerated,
        ),
        (
            "display_attributes",
            "iges:presentation:display-attributes#D9",
            NativeDisposition::Regenerated,
        ),
    ] {
        assert_eq!(native.disposition("iges", arena, id), disposition, "{id}");
    }
    assert!(
        checked.appearances.appearances.is_empty() && checked.appearances.bindings.is_empty(),
        "{:?} {:?}",
        checked.appearances.appearances,
        checked.appearances.bindings
    );
    assert_eq!(checked.source.model.appearance_bindings.len(), 2);
    assert_eq!(
        checked
            .output
            .native
            .namespace_any("iges")
            .unwrap()
            .arenas()
            .get("entities")
            .into_iter()
            .flatten()
            .filter(|record| super::entity_type(record) == Some(314))
            .count(),
        1
    );
    let global = crate::writer::source_global::source_global_bytes(
        cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
        &checked.output,
    )
    .unwrap();
    assert!(
        matches!(
            crate::global::source_fields(&global).unwrap().get(19),
            Some(crate::global::SourceField::Real(maximum)) if maximum.get() == 1.0
        ),
        "the Type 314 has no coordinates, so the Global maximum coordinate is the vertex at 1"
    );
}

fn numbered_color(level: u32) -> String {
    NAMED_BODY
        .replace(
            "     314       0       0       1       0 ",
            "     314       0       3       1       0 ",
        )
        .replace(
            "     314       7       0       0       0 ",
            &format!("     314       7       0       0{level:>8} "),
        )
}

fn recolored(file: &str, [red, green, blue]: [f64; 3]) -> cadmpeg_ir::CadIr {
    let mut ir = IgesCodec
        .decode(&mut Cursor::new(file.as_bytes()), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone();
    ir.model.appearances[0].base_color = cadmpeg_ir::topology::Color::new(red, green, blue, 1.0);
    ir
}

fn naming<'a>(messages: impl IntoIterator<Item = &'a String>, id: &str) -> Vec<String> {
    messages
        .into_iter()
        .filter(|message| {
            message
                .split_whitespace()
                .any(|token| token.trim_end_matches([',', ':', ';']) == id)
        })
        .cloned()
        .collect()
}

/// The file `ir` is written as at IGES 5.3, its declarations, the messages
/// of its losses, and those of them that name `id`.
fn charges_naming(
    ir: &cadmpeg_ir::CadIr,
    id: &str,
) -> (
    Vec<u8>,
    cadmpeg_ir::codec::write::NativeDispositions,
    Vec<String>,
    Vec<String>,
) {
    let (_, native) =
        crate::writer::tests::synthesis_and_dispositions(ir, crate::IgesVersion::V5_3)
            .ok()
            .unwrap();
    let plan = IgesCodec
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(
                crate::IgesVersion::V5_3.descriptor().id.as_str(),
            )),
        )
        .unwrap();
    let messages = plan
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    let charges = naming(&messages, id);
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    (bytes, native, messages, charges)
}

fn fallback_numbers(ir: &cadmpeg_ir::CadIr) -> Vec<Option<i64>> {
    ir.native
        .namespace_any("iges")
        .and_then(|namespace| namespace.arenas().get("colors"))
        .into_iter()
        .flatten()
        .map(|record| {
            record
                .field("fallback_color_number")
                .and_then(|value| value.as_i64())
        })
        .collect()
}

#[test]
fn a_source_colour_number_is_written_on_the_restated_colour_definition() {
    let file = numbered_color(0);
    let mut failures = Vec::new();
    check("numbered_color", file.as_bytes(), &mut failures).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(file.as_bytes()).ok().unwrap();
    for (arena, id) in [
        ("colors", "iges:presentation:color#D13"),
        (
            "display_attributes",
            "iges:presentation:display-attributes#D13",
        ),
    ] {
        assert_eq!(
            checked.native.disposition("iges", arena, id),
            NativeDisposition::Regenerated,
            "{id}"
        );
        assert!(
            naming(&checked.losses, id).is_empty(),
            "{:#?}",
            checked.losses
        );
    }
    assert_eq!(fallback_numbers(&checked.output), [Some(3)]);
}

#[test]
fn an_edited_colour_definition_is_charged_for_its_colour_number() {
    let ir = recolored(&numbered_color(0), [0.3, 0.4, 0.6]);
    let (bytes, native, messages, charges) =
        charges_naming(&ir, "iges:presentation:display-attributes#D13");
    assert_eq!(
        native.disposition(
            "iges",
            "display_attributes",
            "iges:presentation:display-attributes#D13"
        ),
        NativeDisposition::Dropped
    );
    assert_eq!(charges.len(), 1, "{messages:#?}");
    assert!(
        charges[0].contains("Directory colour numbers of colour definitions")
            && charges[0].contains("iges:presentation:color#D13 "),
        "{charges:#?}"
    );
    let output = decode(bytes).ir().clone();
    assert_eq!(fallback_numbers(&output), [Some(0)]);
}

fn percents(ir: &cadmpeg_ir::CadIr) -> Vec<[Option<f64>; 3]> {
    ir.native
        .namespace_any("iges")
        .and_then(|namespace| namespace.arenas().get("colors"))
        .into_iter()
        .flatten()
        .map(|record| {
            ["red_percent", "green_percent", "blue_percent"]
                .map(|field| record.field(field).and_then(|value| value.as_f64()))
        })
        .collect()
}

#[test]
fn source_colour_percentages_are_written_unchanged() {
    let file = NAMED_BODY.replace("314,20,40,60,6Hcustom;", "314,29,57,58,6Hcustom;");
    let mut failures = Vec::new();
    check("inexact_percents", file.as_bytes(), &mut failures).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(file.as_bytes()).ok().unwrap();
    assert_eq!(
        checked
            .native
            .disposition("iges", "colors", "iges:presentation:color#D13"),
        NativeDisposition::Regenerated
    );
    assert_eq!(
        percents(&checked.output),
        [[Some(29.0), Some(57.0), Some(58.0)]]
    );
}

#[test]
fn an_edited_colour_is_written_as_the_shortest_percentages_that_read_back() {
    let ir = recolored(NAMED_BODY, [0.29, 0.57, 0.58]);
    let (bytes, _, _, _) = charges_naming(&ir, "iges:presentation:color#D13");
    let output = decode(bytes).ir().clone();
    assert_eq!(percents(&output), [[Some(29.0), Some(57.0), Some(58.0)]]);
}

#[test]
fn a_component_that_no_percentage_reads_back_as_is_written_times_100() {
    let component = 15.0 / 255.0;
    let percent = crate::writer::color_percent(component);
    assert_eq!(percent, component * 100.0);
    assert!((percent / 100.0 - component).abs() <= f64::EPSILON * component);
}

#[test]
fn a_colour_definition_level_is_charged_whatever_its_colour_number() {
    let file = numbered_color(5);
    let decoded = IgesCodec
        .decode(&mut Cursor::new(file.as_bytes()), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone();
    for (ir, colour_number) in [(decoded, false), (recolored(&file, [0.3, 0.4, 0.6]), true)] {
        let (_, _, messages, charges) =
            charges_naming(&ir, "iges:presentation:display-attributes#D13");
        assert_eq!(charges.len(), 1, "{messages:#?}");
        assert!(charges[0].contains(super::DISPLAY_FIELDS), "{charges:#?}");
        assert_eq!(
            charges[0].contains("Directory colour numbers of colour definitions"),
            colour_number,
            "{charges:#?}"
        );
    }
}

const RED_TRIMMED_PLANE: &str = concat!(
    "original fixture                                                        S      1\n",
    "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMG      1\n",
    "M,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;      G      2\n",
    "     108       1       0       0       0       0       0       000010000D      1\n",
    "     108       0       0       1       0                   PLANE       0D      2\n",
    "     106       2       0       0       0       0       0       000010000D      3\n",
    "     106       0       0       1      63                   MODEL       0D      4\n",
    "     106       3       0       0       0       0       0       000010500D      5\n",
    "     106       0       0       1      63                  PCURVE       0D      6\n",
    "     142       4       0       0       0       0       0       000010000D      7\n",
    "     142       0       0       1       0                 ON_SURF       0D      8\n",
    "     144       5       0       0       0       0       0       000000000D      9\n",
    "     144       0       2       1       0                 TRIMMED       0D     10\n",
    "108,0,0,1,0,0,0,0,0,0;                                                 1P      1\n",
    "106,1,5,0,0,0,1,0,1,1,0,1,0,0;                                         3P      2\n",
    "106,1,5,0,0,0,1,0,1,1,0,1,0,0;                                         5P      3\n",
    "142,0,1,5,3,3;                                                         7P      4\n",
    "144,1,1,0,7;                                                           9P      5\n",
    "S0000001G0000002D0000010P0000005                                        T      1\n",
);

#[test]
fn a_trimmed_surface_colour_binds_the_body_and_the_face() {
    let mut failures = Vec::new();
    check(
        "red_trimmed_plane",
        RED_TRIMMED_PLANE.as_bytes(),
        &mut failures,
    )
    .unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(RED_TRIMMED_PLANE.as_bytes())
        .ok()
        .unwrap();
    assert_eq!(
        checked
            .source
            .model
            .appearance_bindings
            .iter()
            .map(|binding| binding.id.as_str())
            .collect::<Vec<_>>(),
        [
            "iges:model:appearance-binding#body-D9",
            "iges:model:appearance-binding#face-D9"
        ]
    );
    assert!(
        checked.appearances.appearances.is_empty() && checked.appearances.bindings.is_empty(),
        "{:?} {:?}",
        checked.appearances.appearances,
        checked.appearances.bindings
    );
}

const RED_LINE: &str = concat!(
    "original fixture                                                        S      1\n",
    "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMG      1\n",
    "M,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;      G      2\n",
    "     110       1       0       0       0       0       0       000000000D      1\n",
    "     110       0       2       1       0                    LINE       0D      2\n",
    "110,0,0,0,1,0,0;                                                       1P      1\n",
    "S0000001G0000002D0000002P0000001                                        T      1\n",
);

#[test]
fn a_curve_colour_is_charged_with_its_appearance() {
    let mut failures = Vec::new();
    check("red_line", RED_LINE.as_bytes(), &mut failures).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(RED_LINE.as_bytes())
        .ok()
        .unwrap();
    let bindings = checked
        .source
        .model
        .appearance_bindings
        .iter()
        .map(|binding| {
            (
                binding.id.as_str().to_owned(),
                appearances::BINDING_TARGET.to_owned(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(bindings.len(), 1);
    assert_eq!(checked.appearances.bindings, bindings);
    assert_eq!(
        checked.appearances.appearances,
        BTreeMap::from([(
            "iges:appearance:standard#2".to_owned(),
            appearances::APPEARANCE_UNUSED.to_owned()
        )])
    );
}

const FACE_AND_BODY_NAMES: &str = concat!(
    "original fixture                                                        S      1\n",
    "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMG      1\n",
    "M,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;      G      2\n",
    "     116       1       0       0       0       0       0       000010000D      1\n",
    "     116       0       0       1       0                LOCATION       0D      2\n",
    "     123       2       0       0       0       0       0       000010000D      3\n",
    "     123       0       0       1       0                  NORMAL       0D      4\n",
    "     190       3       0       0       0       0       0       000010000D      5\n",
    "     190       0       0       1       0                 SURFACE       0D      6\n",
    "     110       4       0       0       0       0       0       000010000D      7\n",
    "     110       0       0       1       0                   EDGE1       0D      8\n",
    "     110       5       0       0       0       0       0       000010000D      9\n",
    "     110       0       0       1       0                   EDGE2       0D     10\n",
    "     110       6       0       0       0       0       0       000010000D     11\n",
    "     110       0       0       1       0                   EDGE3       0D     12\n",
    "     110       7       0       0       0       0       0       000010000D     13\n",
    "     110       0       0       1       0                   EDGE4       0D     14\n",
    "     502       8       0       0       0       0       0       000010000D     15\n",
    "     502       0       0       1       1                VERTICES       0D     16\n",
    "     504       9       0       0       0       0       0       000010001D     17\n",
    "     504       0       0       1       1                   EDGES       0D     18\n",
    "     508      10       0       0       0       0       0       000010000D     19\n",
    "     508       0       0       1       1                    LOOP       0D     20\n",
    "     510      11       0       0       0       0       0       000010000D     21\n",
    "     510       0       0       1       1                    FACE       0D     22\n",
    "     514      12       0       0       0       0       0       000000000D     23\n",
    "     514       0       0       1       2                   SHELL       0D     24\n",
    "     406      13       0       0       0       0       0       000010000D     25\n",
    "     406       0       0       1      15                    NAME       0D     26\n",
    "     406      14       0       0       0       0       0       000010000D     27\n",
    "     406       0       0       1      15                    NAME       0D     28\n",
    "116,0,0,0,0;                                                           1P      1\n",
    "123,0,0,1;                                                             3P      2\n",
    "190,1,3;                                                               5P      3\n",
    "110,0,0,0,1,0,0;                                                       7P      4\n",
    "110,1,0,0,1,1,0;                                                       9P      5\n",
    "110,1,1,0,0,1,0;                                                      11P      6\n",
    "110,0,1,0,0,0,0;                                                      13P      7\n",
    "502,4,0,0,0,1,0,0,1,1,0,0,1,0;                                        15P      8\n",
    "504,4,7,15,1,15,2,9,15,2,15,3,11,15,3,15,4,13,15,4,15,1;              17P      9\n",
    "508,4,0,17,1,1,0,0,17,2,1,0,0,17,3,1,0,0,17,4,1,0;                    19P     10\n",
    "510,5,1,1,19,0,1,25;                                                  21P     11\n",
    "514,1,21,1,0,1,27;                                                    23P     12\n",
    "406,1,8HFACENAME;                                                     25P     13\n",
    "406,1,8HBODYNAME;                                                     27P     14\n",
    "S0000001G0000002D0000028P0000014                                        T      1\n",
);

#[test]
fn a_body_name_written_on_a_trimmed_surface_restates_the_shell_name() {
    let mut failures = Vec::new();
    check(
        "face_and_body_names",
        FACE_AND_BODY_NAMES.as_bytes(),
        &mut failures,
    )
    .unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(FACE_AND_BODY_NAMES.as_bytes())
        .ok()
        .unwrap();
    for (id, disposition) in [
        ("iges:entity:directory#25", NativeDisposition::Dropped),
        ("iges:entity:directory#27", NativeDisposition::Regenerated),
        ("iges:entity:directory#23", NativeDisposition::Dropped),
        ("iges:entity:directory#21", NativeDisposition::Regenerated),
    ] {
        assert_eq!(
            checked.native.disposition("iges", "entities", id),
            disposition,
            "{id}"
        );
    }
    let face_names = checked
        .losses
        .iter()
        .filter(|loss| loss.starts_with("IGES face name "))
        .collect::<Vec<_>>();
    assert_eq!(face_names.len(), 1, "{:#?}", checked.losses);
    let named = |ir: &cadmpeg_ir::CadIr| {
        (
            ir.geometry
                .faces
                .iter()
                .filter_map(|face| face.name.clone())
                .collect::<Vec<_>>(),
            ir.geometry
                .bodies
                .iter()
                .filter_map(|body| body.name.clone())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        named(&checked.source),
        (vec!["FACENAME".to_owned()], vec!["BODYNAME".to_owned()])
    );
    assert_eq!(
        named(&checked.output),
        (Vec::new(), vec!["BODYNAME".to_owned()])
    );
    assert!(face_names[0]
        .contains("the Type 143 or 144 that writes the face states the name of its sheet body"));
}

const BLANKED_LINE: &str = concat!(
    "original fixture                                                        S      1\n",
    "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMG      1\n",
    "M,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;      G      2\n",
    "     110       1       0       0       0       0       0       001000000D      1\n",
    "     110       0       0       1       0                    LINE       0D      2\n",
    "110,0,0,0,1,0,0;                                                       1P      1\n",
    "S0000001G0000002D0000002P0000001                                        T      1\n",
);

#[test]
fn a_blank_status_the_write_does_not_state_is_dropped() {
    let mut failures = Vec::new();
    check("blanked_line", BLANKED_LINE.as_bytes(), &mut failures).unwrap();
    assert!(failures.is_empty(), "{failures:#?}");
    let checked = readback::write_and_read_back(BLANKED_LINE.as_bytes())
        .ok()
        .unwrap();
    for (arena, id, disposition) in [
        (
            "entities",
            "iges:entity:directory#1",
            NativeDisposition::Regenerated,
        ),
        (
            "display_attributes",
            "iges:presentation:display-attributes#D1",
            NativeDisposition::Dropped,
        ),
    ] {
        assert_eq!(
            checked.native.disposition("iges", arena, id),
            disposition,
            "{id}"
        );
    }
}

#[test]
fn a_binding_that_states_its_source_object_is_written_with_its_target_and_colour() {
    let mut ir = IgesCodec
        .decode(
            &mut Cursor::new(NAMED_BODY.as_bytes()),
            &DecodeOptions::default(),
        )
        .unwrap()
        .ir()
        .clone();
    ir.native = cadmpeg_ir::native::Native::default();
    let paint =
        cadmpeg_ir::ids::AppearanceId::try_from("test:model:appearance#paint".to_owned()).unwrap();
    assert_eq!(ir.model.appearances.len(), 1);
    let appearance = &mut ir.model.appearances[0];
    appearance.id = paint.clone();
    appearance.name = Some("paint".to_owned());
    appearance.schema = None;
    let color = appearance.base_color.unwrap();
    for (ordinal, binding) in ir.model.appearance_bindings.iter_mut().enumerate() {
        binding.appearance = paint.clone();
        binding.source_entity_id = Some(format!("#{}", ordinal + 40));
        binding.channels = BTreeMap::from([(
            cadmpeg_core::nonblank_literal!("geometry"),
            "0123".to_owned(),
        )]);
    }
    let (synthesis, _) =
        crate::writer::tests::synthesis_and_dispositions(&ir, crate::IgesVersion::V5_3)
            .ok()
            .unwrap();
    let drops = appearances::AppearanceDrops::of(&ir, &synthesis);
    assert!(
        drops.appearances.is_empty() && drops.bindings.is_empty(),
        "{:?} {:?}",
        drops.appearances,
        drops.bindings
    );
    let output = decode(synthesis.bytes).ir().clone();
    let named = output
        .model
        .appearances
        .iter()
        .filter(|appearance| appearance.name.as_deref() == Some("paint"))
        .collect::<Vec<_>>();
    assert_eq!(named.len(), 1, "{:?}", output.model.appearances);
    assert_eq!(named[0].base_color, Some(color));
    assert_eq!(
        output
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.appearance == named[0].id)
            .count(),
        2
    );
}

#[test]
fn a_curve_endpoint_does_not_resolve_to_the_curve() {
    let file = crate::test_support::test_owned::owned_test_file(&[
        crate::test_support::test_owned::OwnedTestEntity::new(
            110,
            0,
            "LINE",
            "00000000",
            "110,0,0,0,1,0,0;",
        ),
    ]);
    let ir = decode(file).ir().clone();
    let sources = Sources::new(
        cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
        &ir,
        ir.native.namespace_any("iges").unwrap(),
    );
    let curve = &ir.geometry.curves[0].id;
    assert_eq!(sources.resolve(curve.as_str()), Some(1));
    for id in [
        "iges:model:point#D1-start",
        "iges:model:point#D1-end",
        "iges:model:vertex#D1-start",
        "iges:model:vertex#D1:end",
    ] {
        assert_eq!(sources.resolve(id), None, "{id}");
    }
}

#[test]
fn binding_drop_reports_both_precedence_and_different_colour() {
    let mut ir = IgesCodec
        .decode(
            &mut Cursor::new(NAMED_BODY.as_bytes()),
            &DecodeOptions::default(),
        )
        .unwrap()
        .ir()
        .clone();
    ir.native = cadmpeg_ir::native::Native::default();
    let base_appearance = ir.model.appearances[0].clone();
    let red_id =
        cadmpeg_ir::ids::AppearanceId::try_from("test:model:appearance#red".to_owned()).unwrap();
    let blue_id =
        cadmpeg_ir::ids::AppearanceId::try_from("test:model:appearance#blue".to_owned()).unwrap();
    let red = cadmpeg_ir::appearance::Appearance {
        id: red_id.clone(),
        base_color: Some(cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0)),
        ..base_appearance.clone()
    };
    let blue = cadmpeg_ir::appearance::Appearance {
        id: blue_id.clone(),
        base_color: Some(cadmpeg_ir::topology::Color::new(0.0, 0.0, 1.0, 1.0)),
        ..base_appearance
    };
    ir.model.appearances = vec![red, blue];
    let target = ir.model.appearance_bindings[0].target.clone();
    let mut red_binding = ir.model.appearance_bindings[0].clone();
    red_binding.id =
        cadmpeg_ir::ids::AppearanceBindingId::try_from("test:model:binding#red-prec".to_owned())
            .unwrap();
    red_binding.appearance = red_id;
    red_binding.precedence = Some(cadmpeg_ir::appearance::AppearancePrecedence::Outer);
    let mut blue_binding = ir.model.appearance_bindings[0].clone();
    blue_binding.id =
        cadmpeg_ir::ids::AppearanceBindingId::try_from("test:model:binding#blue".to_owned())
            .unwrap();
    blue_binding.appearance = blue_id;
    blue_binding.target = target;
    ir.model.appearance_bindings = vec![red_binding, blue_binding];
    let (synthesis, _) =
        crate::writer::tests::synthesis_and_dispositions(&ir, crate::IgesVersion::V5_3)
            .ok()
            .unwrap();
    let drops = appearances::AppearanceDrops::of(&ir, &synthesis);
    let reason = drops
        .bindings
        .get("test:model:binding#red-prec")
        .expect("precedence+colour binding dropped");
    assert!(
        reason.contains("precedence") && reason.contains("colour other than"),
        "reason={reason:?}"
    );
}
