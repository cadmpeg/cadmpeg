// SPDX-License-Identifier: Apache-2.0
use super::{path_key, read, ModelName};

fn names(bytes: &[u8]) -> Vec<ModelName> {
    let mut names = Vec::new();
    read(bytes, |name| {
        names.push(name);
        Ok::<(), ()>(())
    })
    .expect("the scan refuses nothing");
    names
}

fn stated(name: &str) -> ModelName {
    ModelName::Stated(name.to_owned())
}

fn assumed(name: &str) -> ModelName {
    ModelName::Assumed(name.to_owned())
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// `text` after its u16 count of UTF-16 code units.
fn short_counted(text: &str) -> Vec<u8> {
    let count = u16::try_from(text.encode_utf16().count()).expect("test text fits u16");
    [count.to_le_bytes().to_vec(), wide(text)].concat()
}

/// `text` after its u32 count of UTF-16 code units.
fn long_counted(text: &str) -> Vec<u8> {
    let count = u32::try_from(text.encode_utf16().count()).expect("test text fits u32");
    [count.to_le_bytes().to_vec(), wide(text)].concat()
}

const NAMES: [&str; 9] = [
    r"C:\Vault\Chassis\bracket.ipt",
    "Gehäuse.ipt",
    r"C:\Vault\Entwürfe\Zubehör\Gehäuse für Ölkühler, groß.iam",
    r"C:\Проекты\Корпус насоса.ipt",
    r"\\сервер\чертежи\Сборка.IAM",
    r"D:\部品\筐体.ipt",
    "部品.ipn",
    "gear-𝛼-🔩.idw",
    r"C:\R&D\Bolt+Nut #4, [M8] = 50%.ipt",
];

#[test]
fn a_counted_name_is_stated_whole_beside_binary_data() {
    // 1.0 as a double, a word that is two CJK letters, and values below 32.
    let sides: [&[u8]; 4] = [
        &[],
        &[0, 0, 0, 0, 0, 0, 0xf0, 0x3f],
        &[0x12, 0x34, 0x56, 0x78],
        &[1, 3, 1, 0, 0, 0],
    ];
    for name in NAMES {
        for before in sides {
            for after in sides {
                for text in [short_counted(name), long_counted(name)] {
                    for shift in 0..2 {
                        let stream = [&vec![0; shift], before, &text, after].concat();
                        assert_eq!(
                            names(&stream),
                            [stated(name)],
                            "{name} between {before:x?} and {after:x?} at {shift}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_count_that_includes_the_final_nul_states_the_name() {
    let stream = [
        9_u16.to_le_bytes().to_vec(),
        wide("Öse1.ipt"),
        vec![0, 0, 0xf0, 0x3f],
    ]
    .concat();
    assert_eq!(names(&stream), [stated("Öse1.ipt")]);
}

#[test]
fn counted_texts_that_touch_are_separate_names() {
    let long = r"C:\Vault\Entwürfe\Zubehör\Gehäuse.ipt";
    assert!(long.encode_utf16().count() >= 32);
    let stream = [
        short_counted(long),
        short_counted("Korpus-Ł.iam"),
        short_counted(long.replace("Geh", "geh").as_str()),
    ]
    .concat();
    assert_eq!(
        names(&stream),
        [
            stated(long),
            stated("Korpus-Ł.iam"),
            stated(r"C:\Vault\Entwürfe\Zubehör\gehäuse.ipt"),
        ]
    );
}

#[test]
fn a_value_that_counts_to_an_extension_past_a_drive_is_no_count() {
    // The 8-bit text "aa..." is a run of U+6161 in UTF-16LE. One of these units
    // is 0x6161 units before the end of the name.
    let stream = [
        vec![b'a'; 2 * 0x6200],
        wide(r"C:\V\Gehäuse.ipt"),
        vec![0; 2],
    ]
    .concat();
    assert_eq!(names(&stream), [assumed(r"C:\V\Gehäuse.ipt")]);
}

#[test]
fn a_counted_text_that_only_holds_an_extension_gives_no_name() {
    for text in ["Gehäuse.ipt:1", "Gehäuse.ipts", ".ipt", "Gehäuse"] {
        assert_eq!(names(&short_counted(text)), [], "{text}");
        assert_eq!(names(&long_counted(text)), [], "{text}");
    }
}

/// An ASCII name of `length` units that starts with `first`.
fn long_name(first: char, length: usize) -> String {
    let stem: String = "late 4-12 left rev B mirrored (2) "
        .chars()
        .cycle()
        .take(length - 5)
        .collect();
    format!("{first}{stem}.ipt")
}

/// 1.0 as a double.
const DOUBLE: [u8; 8] = [0, 0, 0, 0, 0, 0, 0xf0, 0x3f];

#[test]
fn a_long_name_after_a_value_keeps_its_count_out() {
    // 35 is '#', which few paths hold. 36 also counts "#" and the name.
    for value in [0_u32, 7, 36, 42, 300] {
        let name = long_name('p', 35);
        let stream = [
            &DOUBLE[..],
            &value.to_le_bytes(),
            &short_counted(&name),
            &DOUBLE,
        ]
        .concat();
        assert_eq!(names(&stream), [assumed(&name)], "after {value}");
    }
    // 61 is '=', and no text of a path stands before a drive.
    let name = format!(r"C:\Vault\{}", long_name('p', 52));
    for value in [0_u32, 7, 62, 66] {
        let stream = [
            &DOUBLE[..],
            &value.to_le_bytes(),
            &short_counted(&name),
            &45.1_f64.to_le_bytes(),
        ]
        .concat();
        assert_eq!(names(&stream), [stated(&name)], "after {value}");
    }
}

#[test]
fn a_long_name_directly_after_a_counted_label_is_whole() {
    for label in ["part.ipt:1", "Part1", "Flansch ö"] {
        for length in 33..130 {
            for first in ['p', 'Ö'] {
                let name = long_name(first, length);
                let stream = [short_counted(label), short_counted(&name), DOUBLE.to_vec()].concat();
                let found = names(&stream);
                assert!(
                    found == [assumed(&name)] || found == [stated(&name)],
                    "{name} after {label}: {found:?}"
                );
            }
        }
    }
}

#[test]
fn spaces_after_a_counted_name_are_no_part_of_it() {
    for (text, name) in [
        ("part.ipt ", "part.ipt"),
        (r"C:\V\Gehäuse.ipt  ", r"C:\V\Gehäuse.ipt"),
    ] {
        for counted in [short_counted(text), long_counted(text)] {
            let stream = [&DOUBLE[..], &counted, &DOUBLE].concat();
            assert_eq!(names(&stream), [stated(name)]);
        }
    }
}

#[test]
fn a_first_letter_that_equals_the_length_of_the_rest_stays() {
    for first in ('0'..='9').chain('A'..='Z').chain('a'..='z') {
        for terminator in [0, 1] {
            // The value counts the rest, or the rest and the final NUL.
            let length = usize::try_from(u32::from(first)).expect("a letter fits usize") + 1;
            let name = long_name(first, length - terminator);
            for before in [&[0; 4][..], &[], &DOUBLE] {
                let stream = [before, &wide(&name), &[0; 2]].concat();
                assert_eq!(names(&stream), [assumed(&name)]);
            }
        }
    }
}

#[test]
fn a_counted_text_shows_that_a_letter_before_a_name_is_its_count() {
    // 49 is '1', and 97 is 'a'.
    for length in [49, 97] {
        let name = long_name('p', length);
        let alone = [vec![0; 4], short_counted(&name), vec![0; 2]].concat();
        let with_count = char::from(u8::try_from(length).expect("an ASCII letter"));
        assert_eq!(names(&alone), [assumed(&format!("{with_count}{name}"))]);
        let beside = [short_counted("b.ipt"), alone.clone()].concat();
        assert_eq!(names(&beside), [stated("b.ipt"), assumed(&name)]);
        let beside = [short_counted("Part1"), alone].concat();
        assert_eq!(names(&beside), [assumed(&name)]);
    }
}

#[test]
fn a_value_that_counts_to_an_inner_extension_does_not_cut_the_name() {
    let stream = [5_u32.to_le_bytes().to_vec(), wide("a.ipt.iam"), vec![0; 2]].concat();
    assert_eq!(names(&stream), [assumed("a.ipt.iam")]);
}

#[test]
fn a_letter_after_a_counted_name_does_not_hide_it() {
    // 65 is 'A'.
    let stream = [short_counted("part.ipt"), 65_u32.to_le_bytes().to_vec()].concat();
    assert_eq!(names(&stream), [stated("part.ipt")]);
}

#[test]
fn a_counted_text_that_holds_a_name_gives_it_as_assumed() {
    let stream = short_counted("Gehäuse.ipt – Kopie.txt");
    assert_eq!(names(&stream), [assumed("Gehäuse.ipt")]);
}

#[test]
fn binary_data_before_a_name_without_a_count_is_no_part_of_it() {
    for before in [
        DOUBLE.to_vec(),
        0.1_f64.to_le_bytes().to_vec(),
        (-45.0_f64).to_le_bytes().to_vec(),
        0x1234_0000_u32.to_le_bytes().to_vec(),
    ] {
        let stream = [before, wide("part.ipt"), vec![0; 2]].concat();
        assert_eq!(names(&stream), [assumed("part.ipt")]);
    }
}

/// Numbers that are the same in each run.
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let limit = u64::try_from(limit).expect("a small limit");
        usize::try_from(self.0 % limit).expect("a value below the limit")
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }
}

#[test]
fn a_name_is_stated_only_if_it_is_the_stored_name_and_none_is_lost() {
    let plain: Vec<char> = "abcmnxyzABCMNXYZ0123456789_-. ()".chars().collect();
    let other: Vec<char> = "äöüßéŁжШ部品,&#+%[]=@№😀".chars().collect();
    let labels = ["Part1", "part.ipt:1", "Flansch ö", "Gehäuse.iam:3"];
    let sides: [&[u8]; 3] = [&[0; 4], &DOUBLE, &[0x12, 0x34]];
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    for _ in 0..20_000 {
        let ascii = numbers.below(2) == 0;
        let mut name = String::from(*numbers.pick(&["", r"C:\", r"\\srv\", r"sub\"]));
        name.push('p');
        for _ in 0..numbers.below(120) {
            let letters = if ascii || numbers.below(4) > 0 {
                &plain
            } else {
                &other
            };
            name.push(*numbers.pick(letters));
        }
        name.push_str(numbers.pick(&["x.ipt", "x.IAM", "x.ipn", "x.idw"]));
        let value = u32::try_from(numbers.below(300)).expect("a small value");
        let double = f64::from(value) / 64.0 - 2.0;
        let before = match numbers.below(5) {
            0 => vec![0; 4],
            1 => double.to_le_bytes().to_vec(),
            2 => value.to_le_bytes().to_vec(),
            3 => short_counted(numbers.pick(&labels)),
            // Units that count no name here.
            _ => (0..4)
                .map(|_| u16::try_from(0x200 + numbers.below(0xfd00)).expect("a unit"))
                .flat_map(u16::to_le_bytes)
                .collect(),
        };
        let counted = numbers.below(3);
        let text = match counted {
            0 => short_counted(&name),
            1 => long_counted(&name),
            _ => [wide(&name), vec![0; 2]].concat(),
        };
        let after = numbers.pick(&sides);
        let found = names(&[&before, &text, *after].concat());
        assert!(!found.is_empty(), "{name:?} is lost after {before:x?}");
        for other in &found {
            assert!(
                matches!(other, ModelName::Assumed(_)) || *other == stated(&name),
                "{name:?} after {before:x?} gives {found:?}"
            );
        }
        if counted == 1 {
            assert!(
                found == [stated(&name)] || found == [assumed(&name)],
                "{name:?} after {before:x?} gives {found:?}"
            );
        }
    }
}

#[test]
fn a_path_key_joins_only_letters_that_are_one_pair() {
    for (one, two) in [
        ("GEHÄUSE.IPT", "gehäuse.ipt"),
        ("КОРПУС.ipt", "корпус.ipt"),
        ("ΩΣ.ipt", "ωσ.ipt"),
    ] {
        assert_eq!(path_key(one), path_key(two));
    }
    for (one, two) in [
        ("Maße.ipt", "MAẞE.ipt"),
        ("Maße.ipt", "MASSE.ipt"),
        ("5K.ipt", "5\u{212a}.ipt"),
        ("I.ipt", "ı.ipt"),
        ("İ.ipt", "i.ipt"),
    ] {
        assert_ne!(path_key(one), path_key(two));
    }
}

#[test]
fn a_name_without_a_count_is_assumed_whole_between_nul_units() {
    for name in NAMES {
        let stream = [vec![0; 4], wide(name), vec![0; 2]].concat();
        assert_eq!(names(&stream), [assumed(name)]);
        assert_eq!(names(&wide(name)), [assumed(name)]);
    }
}

#[test]
fn a_drive_starts_a_name_without_a_count_after_binary_data() {
    let stream = [
        &[0x12, 0x34, 0x56, 0x78][..],
        &wide(r"C:\Entwürfe\Gehäuse.ipt"),
        &[0xf0, 0x3f],
    ]
    .concat();
    assert_eq!(names(&stream), [assumed(r"C:\Entwürfe\Gehäuse.ipt")]);
}

#[test]
fn an_ascii_name_without_a_count_ends_at_other_units() {
    // U+0001 and U+3FF0 on each side: no text starts there.
    let odd = [1, 0, 0xf0, 0x3f];
    let stream = [
        &odd[..],
        &wide(" part (2).ipt "),
        &odd,
        &wide("b.IAM"),
        &odd,
    ]
    .concat();
    assert_eq!(names(&stream), [assumed("part (2).ipt"), assumed("b.IAM")]);
}

#[test]
fn eight_bit_text_is_utf_8_or_windows_1252() {
    let counted = |bytes: &[u8]| {
        let count = u32::try_from(bytes.len()).expect("test text fits u32");
        [&count.to_le_bytes()[..], bytes].concat()
    };
    let utf8 = r"C:\Entwürfe\Корпус.ipt";
    assert_eq!(names(&counted(utf8.as_bytes())), [stated(utf8)]);
    assert_eq!(names(utf8.as_bytes()), [assumed(utf8)]);
    // 0xE4 is no UTF-8 text here, and is the letter ä in Windows-1252.
    let western = b"C:\\V\\Geh\xe4use.ipt";
    assert_eq!(names(&counted(western)), [assumed(r"C:\V\Gehäuse.ipt")]);
    assert_eq!(names(western), [assumed(r"C:\V\Gehäuse.ipt")]);
}

#[test]
fn text_longer_than_a_path_gives_no_name() {
    // The longest Windows path has 32,767 UTF-16 code units.
    let longest = format!("{}.ipt", "a".repeat(32_763));
    assert_eq!(names(&wide(&longest)), [assumed(&longest)]);
    assert_eq!(names(&long_counted(&longest)), [stated(&longest)]);
    let stream = [wide(&format!("a{longest}")), vec![0; 2], wide("b.ipt")].concat();
    assert_eq!(names(&stream), [ModelName::TooLong, assumed("b.ipt")]);
}

#[test]
fn broken_surrogates_and_reserved_characters_are_no_part_of_a_name() {
    let stream = [
        &[0x35, 0xd8][..],
        &wide("a.ipt"),
        &[0xfc, 0xdd],
        &wide("\"<b.ipt>|c.ipt"),
    ]
    .concat();
    assert_eq!(
        names(&stream),
        [assumed("a.ipt"), assumed("b.ipt"), assumed("c.ipt")]
    );
}
