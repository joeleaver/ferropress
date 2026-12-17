//! A paragraph's or heading's `font_size`: absent unless set, kept as its name, and refused
//! when it isn't one.

use super::*;

fn tree(kind: &str, size: &str) -> BlockTree {
    BlockTree::from_json_value(serde_json::json!({
        "schema_version": 1,
        "blocks": [{"uid": "a", "kind": {
            "type": kind, "level": 2, "runs": [{"text": "x"}], "font_size": size,
        }}],
    }))
    .expect("reads")
}

#[test]
fn a_size_is_kept_by_name_and_unset_is_left_out() {
    for kind in ["paragraph", "heading"] {
        let sized = tree(kind, "x-large");
        sized.validate().expect("valid");
        let json = sized.to_json_value().unwrap();
        assert_eq!(json["blocks"][0]["kind"]["font_size"], "x-large");
    }
    // A tree stored before sizes existed reads, and writes back without the field.
    let old = serde_json::json!({
        "schema_version": 1,
        "blocks": [{"uid": "a", "kind": {"type": "paragraph", "runs": [{"text": "x"}]}}],
    });
    let read = BlockTree::from_json_value(old).unwrap();
    assert!(matches!(
        read.blocks[0].kind,
        BlockKind::Paragraph {
            font_size: None,
            ..
        }
    ));
    let json = read.to_json_value().unwrap();
    assert!(
        json["blocks"][0]["kind"].get("font_size").is_none(),
        "{json}"
    );
}

#[test]
fn only_a_sizes_name_is_allowed() {
    for kind in ["paragraph", "heading"] {
        for bad in [
            "",
            "22px; color: red",
            "X-Large",
            "a b",
            "-x",
            "\"><script>",
        ] {
            let err = tree(kind, bad).validate().unwrap_err().to_string();
            assert!(err.contains("font_size"), "{kind} {bad:?}: {err}");
        }
    }
    for good in ["small", "2xl", "x-large"] {
        assert!(is_font_size_name(good), "{good}");
    }
}
