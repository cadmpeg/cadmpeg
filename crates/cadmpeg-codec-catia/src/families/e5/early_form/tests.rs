// SPDX-License-Identifier: Apache-2.0

use super::{has_header, read, HEAD};
use crate::container::{DIR_MAGIC, OUTER_MAGIC};
use crate::test_support::test_container::{descriptor, fragmented_catpart};
use crate::variant::Variant;

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Wide,
    Token,
}

struct Writer {
    form: Form,
    big: bool,
    out: Vec<u8>,
}

impl Writer {
    fn new(form: Form, big: bool) -> Self {
        Self {
            form,
            big,
            out: Vec::new(),
        }
    }

    fn number(&mut self, little: &[u8]) -> &mut Self {
        if self.big {
            self.out.extend(little.iter().rev());
        } else {
            self.out.extend_from_slice(little);
        }
        self
    }

    fn word(&mut self, value: u32) -> &mut Self {
        self.number(&value.to_le_bytes())
    }

    fn half(&mut self, value: u16) -> &mut Self {
        self.number(&value.to_le_bytes())
    }

    fn scalars(&mut self, values: &[f64]) -> &mut Self {
        for value in values {
            self.number(&value.to_le_bytes());
        }
        self
    }

    /// The tokens of §9 for the values `3`, `300`, and `65536`.
    fn token(&mut self, value: u32) -> &mut Self {
        if self.form == Form::Wide {
            return self.word(value);
        }
        match value {
            0..0x80 => self
                .out
                .push(0x80 + u8::try_from(value).expect("short token")),
            300 => self.out.extend([0x18, 0x2c, 0x01]),
            65536 => self.out.extend([0x20, 0x01]),
            _ => panic!("no token in this fixture"),
        }
        self
    }

    fn record(&mut self, class: u16, identity: u32, fill: impl Fn(&mut Self)) {
        let mut payload = Self::new(self.form, self.big);
        fill(&mut payload);
        let size = u32::try_from(payload.out.len()).expect("fixture size");
        match self.form {
            Form::Wide => {
                self.word(identity).half(class).half(0x00b3).word(0);
                self.word(size).word(0);
                self.out.push(if class == 0xc8 { 0x80 } else { 0 });
            }
            Form::Token => {
                self.out.extend([0xe5, 0x0d]);
                self.out.push(if class == 0xc8 { 0x13 } else { 0x03 });
                self.half(class).word(size).word(identity);
            }
        }
        self.out.extend(payload.out);
    }

    fn model(mut self) -> Vec<u8> {
        let frame: Vec<f64> = (0..15).map(|index| f64::from(index) / 8.0).collect();
        self.record(0xc8, 1, |payload| {
            payload.token(0).scalars(&frame);
        });
        for identity in 2..10 {
            self.record(0x0e, identity, |payload| {
                payload.token(2).token(300).token(65536).word(2);
                payload.scalars(&[1.5]).word(7).scalars(&[-2.25]).word(9);
            });
        }
        self.record(0x200, 300, |payload| {
            payload.token(2).token(1).token(300).half(1);
            payload.out.push(1);
        });
        self.out
    }
}

/// The counted identities, the last identity, and the first scalars of the
/// stream trailer of §9.1.
fn trailer(form: Form, big: bool) -> Vec<u8> {
    let mut out = Writer::new(form, big);
    out.token(2).token(3).token(300).token(300);
    out.number(&12.5f32.to_le_bytes()).scalars(&[0.001, 1e5]);
    out.out
}

fn stream(form: Form, big: bool, records: &[u8]) -> Vec<u8> {
    let mut content = records.to_vec();
    content.extend(trailer(form, big));
    stream_of(form, big, &content)
}

fn stream_of(form: Form, big: bool, content: &[u8]) -> Vec<u8> {
    let text = b"CGM-CXR9/synthetic";
    let mut head = Writer::new(form, big);
    head.out.push(u8::from(!big));
    let length = 4 + text.len() + 3 + content.len();
    head.word(u32::try_from(length).expect("fixture length"));
    head.word(u32::try_from(text.len()).expect("fixture length"));
    head.out.extend_from_slice(text);
    head.out.extend([0; 3]);
    head.out.extend_from_slice(content);
    head.out
}

#[test]
fn every_early_form_gives_the_records_of_the_token_form() {
    let canonical = Writer::new(Form::Token, false).model();
    for (form, big) in [(Form::Wide, false), (Form::Wide, true), (Form::Token, true)] {
        let source = stream(form, big, &Writer::new(form, big).model());
        assert!(has_header(&source[..HEAD], source.len()));
        let read = read(&source).expect("early records");
        assert_eq!(read.bytes, canonical);
        assert_eq!((read.unread, read.unread_tail), (0, 0));
        assert_eq!(read.source_offset(0), Some(30));
        assert_eq!(read.source_offset(canonical.len()), None);
        let second = 13 + 1 + 15 * 8;
        assert_eq!(read.source_offset(second - 1), Some(30));
        assert!(read.source_offset(second).is_some_and(|at| at > 30));
    }
}

#[test]
fn a_record_without_a_known_layout_is_counted() {
    let mut writer = Writer::new(Form::Wide, true);
    writer.record(0x7777, 20, |payload| {
        payload.word(5);
    });
    let unknown = writer.out;
    let mut records = Writer::new(Form::Wide, true).model();
    records.extend(unknown);
    let read = read(&stream(Form::Wide, true, &records)).expect("early records");
    assert_eq!((read.unread, read.unread_tail), (1, 0));
    assert_eq!(read.bytes, Writer::new(Form::Token, false).model());
}

#[test]
fn the_stated_length_ends_the_records() {
    let model = writer_model(Form::Wide);
    let source = stream(Form::Wide, false, &model);
    let end = source.len();
    let mut longer = source.clone();
    longer.extend_from_slice(&model);
    let read_longer = read(&longer).expect("early records");
    assert_eq!(read_longer.bytes, Writer::new(Form::Token, false).model());
    assert_eq!(read_longer.unread_tail, 0);
    assert!(!has_header(&source[..HEAD], end - 1));
    assert!(read(&source[..end - 1]).is_none());
}

#[test]
fn records_after_an_unreadable_frame_are_unread() {
    let mut content = writer_model(Form::Wide);
    let walked = content.len();
    let mut other = Writer::new(Form::Wide, false);
    other.word(301).half(0x0e).half(0x00b3).word(0).word(4);
    other.word(0).out.push(0x42);
    other.word(5);
    content.extend(other.out);
    content.extend(writer_model(Form::Wide));
    content.extend(trailer(Form::Wide, false));
    let read = read(&stream_of(Form::Wide, false, &content)).expect("early records");
    assert_eq!(read.bytes, Writer::new(Form::Token, false).model());
    assert_eq!(read.unread_tail, content.len() - walked);
}

#[test]
fn a_two_scalar_linear_function_takes_a_zero() {
    let line = |scalars: &'static [f64]| {
        move |payload: &mut Writer| {
            payload.token(1).token(3).scalars(&[0.0, 1.0, 2.0, 3.0]);
            for _ in 0..2 {
                payload.half(1).word(0).scalars(scalars);
            }
        }
    };
    let with = |form, scalars| {
        let mut writer = Writer::new(form, false);
        writer.out = writer_model(form);
        writer.record(0x9b, 40, line(scalars));
        writer.out
    };
    let short = stream(Form::Wide, false, &with(Form::Wide, &[4.0, 5.0]));
    let read = read(&short).expect("early records");
    assert_eq!(read.bytes, with(Form::Token, &[4.0, 5.0, 0.0]));
}

#[test]
fn a_big_endian_jet_stores_its_second_site_count_in_a_half() {
    let jet = |payload: &mut Writer| {
        payload.token(1).token(3).word(5).word(0).word(0).word(2);
        payload.word(0).scalars(&[0.0, 1.0]).word(6).word(6);
        payload.half(2).half(0).scalars(&[0.5; 8]);
        payload.half(1).scalars(&[0.25; 6]);
    };
    let with = |form, big| {
        let mut writer = Writer::new(form, big);
        writer.out = Writer::new(form, big).model();
        writer.record(0xa0, 40, jet);
        writer.out
    };
    let read = read(&stream(Form::Wide, true, &with(Form::Wide, true))).expect("early records");
    assert_eq!(read.bytes, with(Form::Token, false));
    assert_eq!(read.bytes[read.bytes.len() - 118..][..4], [2, 0, 0, 0]);
}

#[test]
fn a_short_revolution_tail_takes_a_zero() {
    let with = |form, big, last: &'static [f64]| {
        let mut writer = Writer::new(form, big);
        writer.out = Writer::new(form, big).model();
        writer.record(0xd3, 40, |payload| {
            payload.token(1).token(3).scalars(&[0.5; 16]);
            payload.word(1).word(2).scalars(&[4.0, 1.0, 1.0, 0.0]);
            payload.word(0).scalars(last);
        });
        writer.out
    };
    for big in [false, true] {
        let short = stream(Form::Wide, big, &with(Form::Wide, big, &[]));
        let read = read(&short).expect("early records");
        assert_eq!(read.bytes, with(Form::Token, false, &[0.0]));
    }
}

#[test]
fn a_short_pcurve_limit_program_takes_a_disabled_extrapolation() {
    let with = |form, last: &'static [u8]| {
        let mut writer = Writer::new(form, false);
        writer.out = Writer::new(form, false).model();
        writer.record(0xaa, 40, |payload| {
            payload.token(1).token(3).half(0);
            payload.word(1).word(0).word(0).word(2).word(0);
            payload.scalars(&[0.0, 5.0]).word(2).word(2);
            payload.scalars(&[1.0, 2.0, 4.0, 6.0]);
            payload.half(1).half(1).scalars(&[0.0, 5.0, 1.0, 0.0]);
            payload.out.extend_from_slice(last);
        });
        writer.out
    };
    for last in [&[][..], &[0]] {
        let source = stream(Form::Wide, false, &with(Form::Wide, last));
        let read = read(&source).expect("early records");
        assert_eq!(read.bytes, with(Form::Token, &[0]));
    }
}

fn writer_model(form: Form) -> Vec<u8> {
    Writer::new(form, false).model()
}

#[test]
fn a_short_walk_or_another_header_selects_nothing() {
    let mut writer = Writer::new(Form::Wide, false);
    for identity in 1..10 {
        writer.record(0x0d, identity, |payload| {
            payload.token(1).token(3).token(3);
        });
    }
    let source = stream(Form::Wide, false, &writer.out);
    assert!(has_header(&source, source.len()));
    assert!(read(&source).is_none());
    let mut other = stream(Form::Wide, false, &writer_model(Form::Wide));
    other[9] = b'X';
    assert!(!has_header(&other, other.len()));
}

#[test]
fn a_part_with_an_early_stream_takes_the_e5_route() {
    let source = stream(Form::Wide, true, &Writer::new(Form::Wide, true).model());
    let (file, starts) = fragmented_catpart(&[&source[..40], &source[40..]]);
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, file.clone())
    })
    .expect("scan the container");
    assert_eq!(scan.variant, Variant::E5Stream);
    let records = scan.e5_records.expect("early records");
    assert_eq!(
        records.bytes(&file),
        Writer::new(Form::Token, false).model()
    );
    assert_eq!(records.file_offset(0), Some(starts[0] + 30));
    let second = 30 + 21 + 4 + 15 * 8;
    assert_eq!(records.file_offset(134), Some(starts[1] + second - 40));
}

/// Descriptors with equal extents name one stream. Descriptors with other
/// extents over the same bytes each cost one copy.
#[test]
fn aliases_of_an_early_stream_are_read_once_and_charged() {
    let mut source = stream(Form::Wide, false, &writer_model(Form::Wide));
    source.extend([0; 40]);
    let word = |value: usize| u32::try_from(value).expect("fixture value fits u32");
    let scan = |lengths: &[usize]| {
        let mut directory = DIR_MAGIC.to_vec();
        for length in lengths {
            directory.extend(descriptor("Body", 16, word(*length)));
        }
        directory.extend_from_slice(b"CB__END");
        let mut file = OUTER_MAGIC.to_vec();
        file.extend(word(16 + source.len()).to_be_bytes());
        file.extend(word(directory.len()).to_be_bytes());
        file.extend_from_slice(&source);
        file.extend(directory);
        let limit = u64::try_from(4 * source.len()).expect("fixture length fits u64");
        crate::test_support::with_retained_limit(limit, |ctx| {
            crate::container::scan_bytes(ctx, file).map(|scan| scan.variant)
        })
    };
    let whole = source.len();
    let same = scan(&vec![whole; 40]).expect("one stream");
    assert_eq!(same, Variant::E5Stream);
    let other = (0..40).map(|cut| whole - cut).collect::<Vec<_>>();
    assert!(scan(&other).is_err());
}
