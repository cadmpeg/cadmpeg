// SPDX-License-Identifier: Apache-2.0
//! The thread method of a whole `moSweepThread_c` record.

use std::collections::HashMap;
use std::sync::Arc;

use cadmpeg_test_support::bytes::push_fields;

use crate::carchive::reader::{WalkedThreadEnd, WalkedThreadMethod};
use crate::carchive::rules::feature::thread::sweepthread;
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::{
    named_feature_object, put_empty_cstring, read_with_classes, AFTER_NAMED_OBJECT,
};

const VERSION: u32 = 19_000;

/// A thread with no start edge, end face or end edge, whose 74 bytes are `block` and whose closing
/// objects are one empty `suObList`.
fn thread_record(block: &str) -> Vec<u8> {
    let mut bytes = named_feature_object(false, true);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    // The block tail of a file of this version has four more bytes.
    bytes.extend([0; 4]);
    // The body head: every word is zero but the last u16, and no units follow.
    push_fields(&mut bytes, "00*32 u16:2");
    // No mark record, then the profile strings and their words.
    push_fields(&mut bytes, "00*2");
    put_empty_cstring(&mut bytes);
    push_fields(&mut bytes, "i32:-2");
    put_empty_cstring(&mut bytes);
    push_fields(&mut bytes, "i32:-2");
    put_empty_cstring(&mut bytes);
    put_empty_cstring(&mut bytes);
    // The pitch, the size, the library path and no start edge.
    push_fields(&mut bytes, "00*36 u32:1 f64:0.00125");
    put_empty_cstring(&mut bytes);
    put_empty_cstring(&mut bytes);
    push_fields(&mut bytes, "00*2 00*62 u32:1 u32:0 u32:5 00*12");
    bytes.extend(M12345);
    push_fields(&mut bytes, "u32:0");
    bytes.extend(VERSION.to_le_bytes());
    push_fields(&mut bytes, "00*12 ff*4 f64:0 f64:0 00 ff*8 00*6");
    // The point, the axis, the length and no end reference.
    push_fields(
        &mut bytes,
        "f64:0 f64:0 f64:0.01 f64:0 f64:0 f64:1 f64:0.02 u32:1 u32:0 00*2",
    );
    push_fields(&mut bytes, block);
    push_fields(&mut bytes, "u16:0x8002 u16:0");
    bytes
}

#[test]
fn a_thread_record_reads_to_one_end_with_and_without_a_known_method() {
    let classes: HashMap<u32, Arc<str>> = [(1, "moNodeName_c"), (2, "suObList")]
        .into_iter()
        .map(|(index, class)| (index, class.into()))
        .collect();
    for (block, method) in [
        ("00*28 u32:0 00*42", Some(WalkedThreadMethod::Cut)),
        ("00*28 u32:1 00*42", Some(WalkedThreadMethod::Add)),
        ("00*28 u32:2 00*42", None),
        ("00*28 u32:1 00*41 01", None),
        (
            "00*8 u32:1 u32:0 u32:1 00*54",
            Some(WalkedThreadMethod::Cut),
        ),
        ("00*40 u32:1 u32:1 00*26", Some(WalkedThreadMethod::Cut)),
    ] {
        let bytes = thread_record(block);
        read_with_classes(&bytes, classes.clone(), 20, Some(VERSION), |reader| {
            reader.open.push((Arc::from("moSweepThread_c"), 0));
            sweepthread(reader).expect("a thread record");
            assert_eq!(reader.p, bytes.len(), "{block}");
            let [thread] = reader.threads.as_slice() else {
                panic!("one thread")
            };
            assert_eq!(thread.name, "A");
            assert_eq!(thread.pitch, Some(0.00125));
            assert_eq!(thread.end, WalkedThreadEnd::Stated);
            assert_eq!(thread.method, method, "{block}");
        });
    }
}
