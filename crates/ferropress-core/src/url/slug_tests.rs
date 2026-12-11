use super::{reusable_term, same_term_name, slugify, term_search_key};

fn check(cases: &[(&str, &str)]) {
    for (text, want) in cases {
        assert_eq!(
            slugify(text).as_deref(),
            Some(*want),
            "slugify({text:?}) should be {want:?}"
        );
    }
}

#[test]
fn ascii_lowercases_and_collapses_separators() {
    // The fixture set `ferropress-http`'s pre-move copy was exercised against (menu
    // names, media filenames, term names): ASCII text slugs exactly as it always did.
    check(&[
        ("Sci-Fi", "sci-fi"),
        ("Sci Fi", "sci-fi"),
        ("  Leading and trailing  ", "leading-and-trailing"),
        ("Multiple---Dashes", "multiple-dashes"),
        ("Under_Score & Punct!", "under-score-punct"),
        ("already-a-slug", "already-a-slug"),
        ("Ada Lovelace's Notes", "ada-lovelace-s-notes"),
    ]);
}

#[test]
fn digits_are_kept() {
    check(&[
        ("2024", "2024"),
        ("Top 10 Tips", "top-10-tips"),
        ("v1.2.3", "v1-2-3"),
        // Fullwidth and other compatibility digits fold to ASCII ones; other
        // scripts' own digits are kept.
        ("１２３", "123"),
        ("H₂O", "h2o"),
        ("٣ أيام", "٣-أيام"),
    ]);
}

#[test]
fn accents_fold_to_base_letters() {
    check(&[
        ("Café", "cafe"),
        ("Café test", "cafe-test"),
        ("Ünïcödé", "unicode"),
        ("Crème Brûlée", "creme-brulee"),
        ("Ångström", "angstrom"),
        ("Señor Niño", "senor-nino"),
        ("Žluťoučký kůň", "zlutoucky-kun"),
        ("Łódź", "lodz"),
        ("Dziękuję", "dziekuje"),
        ("Şişli Ţară", "sisli-tara"),
        ("Tiếng Việt", "tieng-viet"),
        ("Ơn Ưu", "on-uu"),
        ("ª º", "a-o"),
        // Decomposed input (`e` + U+0301) is the same letter as composed `é`.
        ("Cafe\u{301}", "cafe"),
        ("Cre\u{300}me", "creme"),
        // A mark on a letter with no precomposed form still drops cleanly.
        ("q\u{303}x", "qx"),
    ]);
}

#[test]
fn ligatures_and_undecomposable_latin_letters() {
    check(&[
        ("Straße", "strasse"),
        ("GROẞ", "gross"),
        ("Æsir", "aesir"),
        ("encyclopædia", "encyclopaedia"),
        ("Œuvre cœur", "oeuvre-coeur"),
        ("Øresund smørrebrød", "oresund-smorrebrod"),
        ("Łukasz", "lukasz"),
        ("Đorđe", "dorde"),
        ("Þór", "thor"),
        ("Ðað", "dad"),
        ("Ħal", "hal"),
        ("ıi", "ii"),
        ("Ŀl·l", "ll-l"),
        ("Ŋŧ", "nt"),
        ("Əli", "eli"),
        ("ǽ", "ae"),
        ("ﬁre ﬂy", "fire-fly"),
        ("Ĳssel", "ijssel"),
    ]);
}

#[test]
fn other_scripts_are_kept_lowercased() {
    check(&[
        ("日本語", "日本語"),
        ("日本語 テスト", "日本語-テスト"),
        // Japanese voiced kana, decomposed or not, keep their voicing mark.
        ("ガ", "ガ"),
        ("カ\u{3099}", "ガ"),
        ("中文：标签", "中文-标签"),
        ("한국어", "한국어"),
        ("Привет Мир", "привет-мир"),
        ("Йошкар-Ола", "йошкар-ола"),
        ("Ελληνικά", "ελληνικά"),
        ("ΆΣΤΡΟ", "άστρο"),
        // A final sigma is `ς`, however the word was cased.
        ("ΟΔΟΣ", "οδος"),
        ("Οδος", "οδος"),
        ("ΟΔΟΣ ΚΑΙ", "οδος-και"),
        ("עברית", "עברית"),
        ("مرحبا بالعالم", "مرحبا-بالعالم"),
        ("हिन्दी", "हिन्दी"),
        ("தமிழ்", "தமிழ்"),
        ("ไทย", "ไทย"),
    ]);
}

#[test]
fn mixed_scripts() {
    check(&[
        ("Café 日本", "cafe-日本"),
        ("Москва — Zürich", "москва-zurich"),
        ("Tokyo東京2024", "tokyo東京2024"),
        ("naïve Ελλάδα", "naive-ελλάδα"),
    ]);
}

#[test]
fn invisible_format_characters_do_not_split_words() {
    check(&[
        // ZWNJ inside a Persian word, a soft hyphen, a zero-width space, a BOM.
        ("می\u{200C}خواهم", "میخواهم"),
        ("co\u{AD}operate", "cooperate"),
        ("zero\u{200B}width", "zerowidth"),
        ("\u{FEFF}Hello", "hello"),
        ("\u{200F}שלום", "שלום"),
    ]);
}

#[test]
fn symbols_emoji_and_punctuation_separate() {
    check(&[
        ("Rock & Roll", "rock-roll"),
        ("I ❤️ Rust", "i-rust"),
        ("👍 Thumbs", "thumbs"),
        ("a™b", "a-b"),
        ("€100", "100"),
        ("“Quoted” — text…", "quoted-text"),
        ("a\u{A0}b", "a-b"),
    ]);
}

#[test]
fn none_when_nothing_survives() {
    for text in [
        "",
        "   ",
        "---",
        "!!!",
        "★★★",
        "🎉🎉",
        "👨\u{200D}👩\u{200D}👧",
        "❤️",
        "“…”",
        "\u{301}\u{300}",
        "\u{200B}\u{AD}",
    ] {
        assert_eq!(slugify(text), None, "{text:?} should slugify to None");
    }
}

#[test]
fn idempotent_on_samples() {
    for text in [
        "Café",
        "Straße — GROẞ",
        "日本語 テスト",
        "カ\u{3099}キ\u{3099}",
        "ΆΣΤΡΟ Ελληνικά",
        "हिन्दी तमिल",
        "می\u{200C}خواهم",
        "İstanbul",
        "ǅemal Ǆ",
        "Ⅻ Ⓐ 𝐀𝐁",
        "½ ¼",
        "K Ω Å",
        "Ŀl·l ŉ",
    ] {
        let once = slugify(text).expect("each sample slugifies to something");
        assert_eq!(
            slugify(&once).as_deref(),
            Some(once.as_str()),
            "slugify is not stable on {text:?} → {once:?}"
        );
    }
}

/// Every assigned-plane Unicode scalar value (planes 0–3 and 14; 4–13 are unassigned
/// and 15–16 private use), alone and before a few combining marks: the output is
/// stable under a second `slugify`, and holds no separator, whitespace or control
/// character but the single `-` between parts.
#[test]
fn idempotent_on_every_character() {
    let planes = (0..=0x3FFFF_u32).chain(0xE0000..=0xEFFFF);
    for c in planes.filter_map(char::from_u32) {
        for text in [
            c.to_string(),
            format!("{c}\u{301}"),
            format!("{c}\u{3099}"),
            format!("x{c}x"),
        ] {
            let Some(once) = slugify(&text) else {
                continue;
            };
            assert!(
                !once.starts_with('-') && !once.ends_with('-') && !once.contains("--"),
                "{text:?} → {once:?} has a stray dash"
            );
            assert!(
                !once
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || c == '/'),
                "{text:?} → {once:?} is not a single clean segment"
            );
            assert_eq!(
                slugify(&once).as_deref(),
                Some(once.as_str()),
                "slugify is not stable on {text:?} (U+{:04X}) → {once:?}",
                c as u32
            );
        }
    }
}

#[test]
fn reusable_term_prefers_the_stored_slug_then_the_lowest_id_of_the_same_name() {
    // A term slugged before accent folding (`Café` → `caf`) is reused by a new
    // `Café` (slug `cafe`) through its name, whatever the case.
    assert_eq!(
        reusable_term("Café", "cafe", [(7_u64, "caf", "Café")]),
        Some(7)
    );
    assert_eq!(
        reusable_term("CAFÉ", "cafe", [(7_u64, "caf", "café")]),
        Some(7)
    );
    // Decomposed `é` is the same name.
    assert_eq!(
        reusable_term("Cafe\u{301}", "cafe", [(7_u64, "caf", "Café")]),
        Some(7)
    );
    // An exact stored slug wins over a name match, wherever it is in the list.
    assert_eq!(
        reusable_term(
            "Sci Fi",
            "sci-fi",
            [(1_u64, "science-fiction", "Sci Fi"), (9, "sci-fi", "SF")]
        ),
        Some(9)
    );
    // Several name matches: the lowest id, whatever the order.
    assert_eq!(
        reusable_term(
            "Café",
            "cafe",
            [(5_u64, "caf", "Café"), (3, "caf-2", "CAFÉ")]
        ),
        Some(3)
    );
    // Names that only slugify alike are different tags.
    assert_eq!(reusable_term("C#", "c", [(1_u64, "cpp", "C++")]), None);
    assert_eq!(
        reusable_term("Cafe", "cafe", [(1_u64, "caf", "Café")]),
        None
    );
    assert_eq!(reusable_term("Café", "cafe", [(1_u64, "caf", "Caf")]), None);
    assert_eq!(reusable_term::<u64>("Café", "cafe", []), None);
}

#[test]
fn same_term_name_is_case_insensitive_and_exact_otherwise() {
    assert!(same_term_name("Café", " café "));
    assert!(same_term_name("ΟΔΟΣ", "οδος"));
    assert!(!same_term_name("Café", "Cafe"));
    assert!(!same_term_name("C++", "C#"));
}

#[test]
fn term_search_key_folds_case_and_latin_accents_only() {
    assert_eq!(term_search_key(" Café "), "cafe");
    // A decomposed `é` folds as the composed one does.
    assert_eq!(term_search_key("Cafe\u{301}"), "cafe");
    assert_eq!(term_search_key("Straße"), "strasse");
    // Punctuation and spaces stay: `C#` is not a part of `C++`.
    assert_eq!(term_search_key("C#"), "c#");
    assert!(!term_search_key("C++").contains(&term_search_key("C#")));
    assert_eq!(term_search_key("Sea Glass"), "sea glass");
    // Other scripts keep their letters and marks.
    assert_eq!(term_search_key("हिन्दी"), "हिन्दी");
    assert_eq!(term_search_key("Οδός"), "οδός");
}
