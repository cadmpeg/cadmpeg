#![allow(warnings, clippy::all)]
mod msgpack;
mod sqlite;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}
macro_rules! read {
    ($m:path, $bytes:expr) => {{
        use $m as m;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes($bytes, &arena, &policy).unwrap();
        match m::SqliteDb::open(root, &ctx) {
            Err(_) => "open refused".to_owned(),
            Ok(db) => {
                let mut out = format!("{:?}", db.summarize().map_err(|_| ()));
                let names: Vec<String> = db.table_names().map(str::to_owned).collect();
                for name in &names {
                    let s = db.table(name).unwrap();
                    out += &format!("\n{name} {} {}", s.root_page, s.without_rowid);
                    for c in &s.columns {
                        out += &format!(" {}:{}", c.name, c.is_rowid_alias);
                    }
                    out += &format!(" rows {:?}", db.table_has_rows(name).map_err(|_| ()));
                    let r = db.scan_table(name, |row| {
                        out += &format!("\n {:?}", row.rowid());
                        for i in 0..row.len() + 1 {
                            out += &format!(" {:?}", row.at(i));
                        }
                        for c in &s.columns {
                            out += &format!(
                                " {:?}/{:?}/{:?}",
                                row.get_i64(&c.name),
                                row.get_text(&c.name),
                                row.get_bool(&c.name)
                            );
                        }
                        Ok(())
                    });
                    out += &format!(" {:?}", r.map_err(|_| ()));
                }
                out += &format!(" capped {}", db.scan_capped());
                out
            }
        }
    }};
}
fn bases() -> Vec<Vec<u8>> {
    use crate::test_support::sqlite_db;
    vec![
        sqlite_db(&[("Settings", "CREATE TABLE Settings(SettingName BLOB, SettingValue BLOB)"),
            ("Shapes", "CREATE TABLE Shapes(ShapeID BLOB DEFAULT x'00ff', \"a,b\" TEXT DEFAULT 'it''s', n INT DEFAULT -12, r REAL DEFAULT (+1.5e3), [z q] INTEGER PRIMARY KEY /* c, */, -- tail )\n CHECK (n > 0))")],
            &[("SchemaVersion", "34000"), ("Create_1", "5.101.0 (3021)")], false),
        sqlite_db(&[("Settings", "CREATE TABLE Settings(RowID INTEGER PRIMARY KEY, SettingName TEXT, SettingValue BLOB)"),
            ("T", "CREATE TABLE T(a TEXT, b INT, PRIMARY KEY(a, b DESC)) WITHOUT ROWID")],
            &[("WorkspaceSchemaVersion", "270"), ("HistoryVersion", "100")], true),
    ]
}
#[test]
fn old_and_new_sqlite_agree() {
    let mut rng = Rng(0x9e3779b97f4a7c15);
    let (mut opened, mut total, mut diffs) = (0, 0, Vec::new());
    for base in bases() {
        let used: Vec<usize> = (0..base.len()).filter(|&i| base[i] != 0).collect();
        for round in 0..6000 {
            let mut b = base.clone();
            if round > 0 {
                for _ in 0..1 + rng.below(4) {
                    let mut at = used[rng.below(used.len())];
                    if rng.below(8) == 0 {
                        at = (at + rng.below(9)).min(b.len() - 1);
                    }
                    b[at] = match rng.below(4) {
                        0 => rng.next() as u8,
                        1 => b[at].wrapping_add(1),
                        2 => b[at] ^ (1 << rng.below(8)),
                        _ => b"(),'\"[]-/* 0x\n"[rng.below(14)],
                    };
                }
            }
            let old = read!(self::sqlite, &b);
            let new = read!(crate::sqlite, &b);
            total += 1;
            if old != "open refused" {
                opened += 1;
            }
            if old != new && diffs.len() < 6 {
                diffs.push(format!("round {round}\nOLD {old}\nNEW {new}"));
            }
        }
    }
    println!("sqlite total {total} opened {opened}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n=====\n"));
}
#[test]
fn old_and_new_msgpack_agree() {
    let mut rng = Rng(0x1234567);
    let (mut ok, mut diffs) = (0, Vec::new());
    for _ in 0..400_000 {
        let n = 1 + rng.below(24);
        let bytes: Vec<u8> = (0..n)
            .map(|_| match rng.below(5) {
                0 => 0xc0 + rng.below(32) as u8,
                1 => 0x80 + rng.below(4) as u8,
                2 => 0x90 + rng.below(4) as u8,
                3 => 0xa0 + rng.below(5) as u8,
                _ => rng.next() as u8 % 0x30,
            })
            .collect();
        let old = format!("{:?}", msgpack::decode(&bytes).map_err(|_| ()));
        let new = format!("{:?}", crate::msgpack::decode(&bytes).map_err(|_| ()));
        if old.starts_with("Ok") {
            ok += 1;
        }
        if old != new && diffs.len() < 10 {
            diffs.push(format!("{bytes:02x?}\nOLD {old}\nNEW {new}"));
        }
    }
    println!("msgpack ok {ok}");
    assert!(diffs.is_empty(), "{}", diffs.join("\n=====\n"));
}
