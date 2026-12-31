//! Names that can't pass for someone else's: hidden characters are refused, and
//! usernames and nicknames are compared by their lookalike "skeleton" (UTS #39, with
//! the Unicode confusables data from the `unicode-security` crate).
//!
//! A name has up to two skeletons. One reads capitals the way they look, so a capital
//! "I" counts as "l". The other ignores letter case. Two names look alike when any
//! skeleton of one equals any skeleton of the other.
//!
//! On top of UTS #39, separators (spaces, `_`, `-`, `.` and dots or dashes like them)
//! are dropped, so "bob_1", "Bob.1" and "bob1" are one name, and "vv" reads as "w".
//! Accents are kept: "Zoë" and "Zoe" stay different.
//!
//! Skeletons are stored beside the names (migration 0092). `name_skeletons_src` records
//! which names they were worked out from, so a row written by anything else (an older
//! server, manual SQL) is noticed and worked out again instead of being trusted.

use futures_util::TryStreamExt;
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use unicode_normalization::UnicodeNormalization;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};
use unicode_security::confusable_detection::skeleton;
use uuid::Uuid;

/// Rows worked out per round of [`backfill`].
const BATCH: i64 = 500;

/// Whether a name holds characters that can't be seen or that reorder text.
pub fn has_hidden_chars(s: &str) -> bool {
    s.chars().any(is_hidden)
}

fn is_hidden(c: char) -> bool {
    // Format covers zero-width and bidi characters; Unassigned covers noncharacters.
    matches!(
        c.general_category(),
        GeneralCategory::Format | GeneralCategory::PrivateUse | GeneralCategory::Unassigned
    ) || matches!(
        c,
        // invisible or blank, but not in the categories above
        '\u{034F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FFA0}'
            | '\u{1D159}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// The lookalike skeletons of a name (one or two, sorted). Never empty strings for a
/// name that has something in it.
pub fn skeletons(name: &str) -> Vec<String> {
    let mut out: Vec<String> = starts(name)
        .into_iter()
        .map(|s| {
            let key = settle(s.clone(), |f| merge(&fold(f)));
            // UTS #39 drops invisible characters; a name of nothing else keeps them
            if key.is_empty() {
                s
            } else {
                key
            }
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The name with lookalike letters replaced, keeping word breaks: reading capitals by
/// their shape, and ignoring case.
pub fn readable_forms(name: &str) -> [String; 2] {
    starts(name).map(|s| settle(s, fold))
}

/// The two texts a name is read from: as written, and lower-cased first.
fn starts(name: &str) -> [String; 2] {
    let written: String = name.nfkc().collect();
    let lower = written.to_lowercase();
    [written, lower]
}

/// NFKC, the UTS #39 skeleton (which tells capitals apart), then lower-case.
fn fold(s: &str) -> String {
    let composed: String = s.nfkc().collect();
    let prototype: String = skeleton(&composed).collect();
    prototype.to_lowercase().nfkc().collect()
}

/// Apply `step` until the text stops changing, so a skeleton of a skeleton is itself.
/// Lower-casing a prototype can give a letter that has a prototype of its own.
fn settle(mut s: String, step: impl Fn(&str) -> String) -> String {
    for _ in 0..8 {
        let next = step(&s);
        if next == s {
            break;
        }
        s = next;
    }
    s
}

/// Drop separators and hidden characters, and read "vv" as "w" (UTS #39 already reads
/// "m" as "rn").
fn merge(form: &str) -> String {
    let parts: String = form
        .nfd()
        .filter(|c| !is_separator(*c) && !is_hidden(*c))
        .collect();
    // a name made only of separators keeps them, so it doesn't match every other one
    let kept = if parts.is_empty() {
        form.to_string()
    } else {
        parts
    };
    kept.replace("vv", "w").chars().map(small_capital).collect()
}

/// UTS #39 reads some small letters as Latin small capitals rather than the small
/// letter they look like (Cyrillic small ve becomes small capital B, not "b"). Read
/// those small capitals as the Latin letter, so a Cyrillic "ve-o-b" and "bob" count
/// as one name.
fn small_capital(c: char) -> char {
    match c {
        '\u{1D00}' => 'a',
        '\u{0299}' => 'b',
        '\u{1D04}' => 'c',
        '\u{1D05}' => 'd',
        '\u{1D07}' => 'e',
        '\u{A730}' => 'f',
        '\u{0262}' => 'g',
        '\u{029C}' => 'h',
        '\u{026A}' => 'i',
        '\u{1D0B}' | '\u{0138}' => 'k',
        '\u{029F}' => 'l',
        '\u{1D0D}' => 'm',
        '\u{0274}' => 'n',
        '\u{1D0F}' => 'o',
        '\u{1D18}' => 'p',
        '\u{0280}' => 'r',
        '\u{A731}' => 's',
        '\u{1D1B}' => 't',
        '\u{1D1C}' => 'u',
        '\u{1D20}' => 'v',
        '\u{1D21}' => 'w',
        '\u{028F}' => 'y',
        '\u{1D22}' => 'z',
        _ => c,
    }
}

fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '_' | '-' | '.' | '\u{00B7}' | '\u{02D7}' | '\u{2010}'
                ..='\u{2015}' | '\u{2022}' | '\u{2027}' | '\u{2212}' | '\u{2219}' | '\u{22C5}'
        )
}

/// What `name_skeletons_src` holds for a user. Must match the SQL in this file and in
/// migration 0093. Changing how skeletons are worked out means a new leading number
/// and new indexes.
pub fn user_source(handle: &str, display_name: &str) -> String {
    format!("3\n{handle}\n{display_name}")
}

/// The same for an old username in `handle_redirects` (stored lower-case).
pub fn redirect_source(old_handle: &str) -> String {
    format!("3\n{old_handle}")
}

/// The skeletons stored for a user: those of the username and of the nickname.
pub fn user_skeletons(handle: &str, display_name: &str) -> Vec<String> {
    let mut out = skeletons(handle);
    out.extend(skeletons(display_name));
    out.sort();
    out.dedup();
    out
}

/// Store a user's skeletons. Call it in the transaction that wrote `handle` or
/// `display_name`, after the write (the row is then locked against other changes).
pub async fn refresh(conn: &mut PgConnection, user: Uuid) -> Result<(), sqlx::Error> {
    let (handle, display_name): (String, String) =
        sqlx::query_as("SELECT handle, display_name FROM users WHERE id = $1")
            .bind(user)
            .fetch_one(&mut *conn)
            .await?;
    sqlx::query("UPDATE users SET name_skeletons = $2, name_skeletons_src = $3 WHERE id = $1")
        .bind(user)
        .bind(user_skeletons(&handle, &display_name))
        .bind(user_source(&handle, &display_name))
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Hold, until the transaction ends, every other sign-up or name change that could look
/// like one of `keys`. `keys` must be sorted, so two callers never wait on each other.
///
/// Lock order, to stay free of deadlocks: the account's own `users` row (`FOR UPDATE`)
/// first, then these. A sign-up has no row yet, and inserts it afterwards.
pub async fn lock(conn: &mut PgConnection, keys: &[String]) -> Result<(), sqlx::Error> {
    for k in keys {
        sqlx::query(
            "SELECT pg_advisory_xact_lock(hashtextextended('fraglink.nickname:' || $1, 0))",
        )
        .bind(k)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Whether anyone but `user` has a username, nickname or old username with one of these
/// skeletons. Rows without up-to-date stored skeletons are compared here. It is a single
/// statement, so a row can't slip between the two halves while [`backfill`] runs.
pub async fn taken(
    conn: &mut PgConnection,
    user: Uuid,
    keys: &[String],
) -> Result<bool, sqlx::Error> {
    let mut rows = sqlx::query_as::<_, (bool, String, String)>(
        "SELECT true, ''::text, ''::text
         WHERE EXISTS(SELECT 1 FROM users WHERE id <> $1 AND deleted_at IS NULL AND name_skeletons && $2
                        AND name_skeletons_src = '3' || chr(10) || handle || chr(10) || display_name)
            OR EXISTS(SELECT 1 FROM handle_redirects WHERE user_id <> $1 AND name_skeletons && $2
                        AND name_skeletons_src = '3' || chr(10) || old_handle)
         UNION ALL
         SELECT false, handle, display_name FROM users
         WHERE name_skeletons_src IS DISTINCT FROM '3' || chr(10) || handle || chr(10) || display_name
           AND id <> $1 AND deleted_at IS NULL
         UNION ALL
         SELECT false, old_handle, old_handle FROM handle_redirects
         WHERE name_skeletons_src IS DISTINCT FROM '3' || chr(10) || old_handle
           AND user_id <> $1",
    )
    .bind(user)
    .bind(keys.to_vec())
    .fetch(&mut *conn);
    while let Some((hit, a, b)) = rows.try_next().await? {
        if hit || user_skeletons(&a, &b).iter().any(|k| keys.contains(k)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Work out skeletons for every row that lacks current ones, a batch at a time. Safe to
/// run again, or while the site is in use. Returns how many rows were written.
pub async fn backfill(db: &PgPool) -> Result<u64, sqlx::Error> {
    let mut total = 0;
    loop {
        let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT id, handle, display_name FROM users
             WHERE name_skeletons_src IS DISTINCT FROM '3' || chr(10) || handle || chr(10) || display_name
             LIMIT $1",
        )
        .bind(BATCH)
        .fetch_all(db)
        .await?;
        if rows.is_empty() {
            break;
        }
        let batch: Vec<Value> = rows
            .iter()
            .map(|(id, h, d)| json!({ "id": id, "k": user_skeletons(h, d), "src": user_source(h, d) }))
            .collect();
        // the source check skips a row whose name changed since it was read
        let n = sqlx::query(
            "UPDATE users u SET name_skeletons = ARRAY(SELECT jsonb_array_elements_text(v.k)),
                                name_skeletons_src = v.src
             FROM jsonb_to_recordset($1) AS v(id uuid, k jsonb, src text)
             WHERE u.id = v.id AND v.src = '3' || chr(10) || u.handle || chr(10) || u.display_name",
        )
        .bind(Value::Array(batch))
        .execute(db)
        .await?
        .rows_affected();
        total += n;
        if n == 0 {
            break;
        }
    }
    loop {
        let rows: Vec<String> = sqlx::query_scalar(
            "SELECT old_handle FROM handle_redirects
             WHERE name_skeletons_src IS DISTINCT FROM '3' || chr(10) || old_handle
             LIMIT $1",
        )
        .bind(BATCH)
        .fetch_all(db)
        .await?;
        if rows.is_empty() {
            break;
        }
        let batch: Vec<Value> = rows
            .iter()
            .map(|h| json!({ "old": h, "k": skeletons(h), "src": redirect_source(h) }))
            .collect();
        let n = sqlx::query(
            "UPDATE handle_redirects r SET name_skeletons = ARRAY(SELECT jsonb_array_elements_text(v.k)),
                                           name_skeletons_src = v.src
             FROM jsonb_to_recordset($1) AS v(old text, k jsonb, src text)
             WHERE r.old_handle = v.old AND r.name_skeletons_src IS DISTINCT FROM v.src",
        )
        .bind(Value::Array(batch))
        .execute(db)
        .await?
        .rows_affected();
        total += n;
        if n == 0 {
            break;
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alike(a: &str, b: &str) -> bool {
        skeletons(a).iter().any(|k| skeletons(b).contains(k))
    }

    #[test]
    fn hidden_characters() {
        for c in [
            '\u{00AD}',
            '\u{034F}',
            '\u{061C}',
            '\u{115F}',
            '\u{1160}',
            '\u{180E}',
            '\u{200B}',
            '\u{200D}',
            '\u{200F}',
            '\u{202E}',
            '\u{2060}',
            '\u{2066}',
            '\u{2800}',
            '\u{3164}',
            '\u{E000}',
            '\u{FE00}',
            '\u{FE0F}',
            '\u{FEFF}',
            '\u{FFA0}',
            '\u{FFFF}',
            '\u{E0041}',
            '\u{E0100}',
            '\u{E01EF}',
        ] {
            assert!(has_hidden_chars(&format!("a{c}b")), "U+{:04X}", c as u32);
        }
        for ok in [
            "Jo Doe",
            "Zoë",
            "Zoe\u{0308}",
            "Вера",
            "李雷",
            "🎮 Sam",
            "x_-.|",
        ] {
            assert!(!has_hidden_chars(ok), "{ok}");
        }
    }

    #[test]
    fn lookalikes() {
        for (a, b) in [
            ("alice", "ALICE"),
            ("alice", "\u{0430}li\u{0441}\u{0435}"),
            ("bob", "\u{0432}ob"),
            ("mike", "mi\u{043A}e"),
            ("BOB", "\u{0412}OB"),
            ("carol", "c\u{03B1}r\u{03BF}l"),
            ("alice", "aIice"),
            ("alice", "a1ice"),
            ("Iris", "lris"),
            ("bob", "b0b"),
            ("bob_1", "bob1"),
            ("Jo Doe", "jo.d-oe"),
            ("modem", "modern"),
            ("admin", "adrnin"),
            ("wade", "vvade"),
            // fullwidth and mathematical letters, via NFKC
            ("alice", "ａｌｉｃｅ"),
            ("alice", "\u{1D41A}\u{1D425}\u{1D422}\u{1D41C}\u{1D41E}"),
            // Cyrillic capital І reads as l, Greek capital Α as A
            ("alice", "a\u{0406}ice"),
            ("Alan", "\u{0391}lan"),
            // Armenian օ and հ, Cherokee Ꭺ
            ("bob", "b\u{0585}b"),
            ("shy", "s\u{0570}y"),
            ("Alex", "\u{13AA}lex"),
            // hidden characters in an older name don't hide the copy
            ("alice", "al\u{200B}ice"),
        ] {
            assert!(alike(a, b), "{a} / {b}");
        }
        for (a, b) in [
            ("alice", "alicia"),
            ("Zoë", "Zoe"),
            ("neil", "nell"),
            ("bob1", "bob2"),
        ] {
            assert!(!alike(a, b), "{a} / {b}");
        }
    }

    #[test]
    fn every_character_gives_stable_skeletons() {
        let assigned = |c: &char| {
            !matches!(
                c.general_category(),
                GeneralCategory::Unassigned | GeneralCategory::PrivateUse
            )
        };
        for c in (0..=0x10FFFF).filter_map(char::from_u32).filter(assigned) {
            // alone, and beside letters that can combine or pair with what it maps to
            for s in [c.to_string(), format!("v{c}v")] {
                let keys = skeletons(&s);
                assert!(
                    !keys.is_empty() && keys.iter().all(|k| !k.is_empty()),
                    "U+{:04X}",
                    c as u32
                );
                for k in keys {
                    assert_eq!(skeletons(&k), [k.as_str()], "U+{:04X} {s:?}", c as u32);
                }
            }
        }
    }

    #[test]
    fn skeletons_are_stable_and_not_empty() {
        for s in [
            "ALICE",
            "İris",
            "Ünï_cöde",
            "rrnn vvv",
            "v v v",
            "---",
            "_ _",
            "´´´",
            "\u{200B}",
            "\u{3164}\u{3164}",
            "ΟΔΟΣ",
            "Ꭺlex",
            "ﬁle ½",
            "\u{FDFA}",
            "Вера-Bob",
        ] {
            let keys = skeletons(s);
            assert!(
                !keys.is_empty() && keys.iter().all(|k| !k.is_empty()),
                "{s}"
            );
            for k in keys {
                assert_eq!(skeletons(&k), vec![k.clone()], "{s}");
            }
        }
        assert!(!alike("---", "___"));
        // long input (names are capped at 32 characters before they get here)
        for k in skeletons(&"\u{FDFA}".repeat(500)) {
            assert_eq!(skeletons(&k), [k.as_str()]);
        }
    }
}
