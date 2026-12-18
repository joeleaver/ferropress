//! A run's `color`: absent unless set, kept as written when it is a theme colour's name or
//! an exact colour, and refused when it is anything else, in every block that has runs.

use super::*;

fn tree(kind: serde_json::Value) -> BlockTree {
    BlockTree::from_json_value(serde_json::json!({
        "schema_version": 1,
        "blocks": [{"uid": "a", "kind": kind}],
    }))
    .expect("reads")
}

fn kinds(color: &str) -> Vec<BlockTree> {
    let runs = serde_json::json!([{"text": "x", "color": color}]);
    vec![
        tree(serde_json::json!({"type": "paragraph", "runs": runs})),
        tree(serde_json::json!({"type": "heading", "level": 2, "runs": runs})),
        tree(serde_json::json!({"type": "quote", "runs": runs})),
        tree(serde_json::json!({
            "type": "image", "media": "0f8c1c9a-1111-4222-8333-444455556666",
            "alt": "", "caption": runs,
        })),
    ]
}

#[test]
fn a_colour_is_kept_as_written_and_unset_is_left_out() {
    for color in ["accent", "#33cccc", "#33cccc80"] {
        for t in kinds(color) {
            t.validate().unwrap_or_else(|e| panic!("{color}: {e}"));
            let json = t.to_json_value().unwrap().to_string();
            assert!(json.contains(&format!("\"color\":\"{color}\"")), "{json}");
        }
    }
    let plain = tree(serde_json::json!({"type": "paragraph", "runs": [{"text": "x"}]}));
    let json = plain.to_json_value().unwrap().to_string();
    assert!(!json.contains("color"), "{json}");
}

#[test]
fn any_other_colour_is_refused() {
    for bad in [
        "",
        "Accent",
        "accent2",
        "a-b",
        "#33CCCC",
        "#3cc",
        "#33cccc8",
        "red;background:url(x)",
        "#000000;position:fixed",
        "#000000\" onmouseover=\"x",
        "var(--x)",
        "rgb(1,2,3)",
        &"a".repeat(COLOR_NAME_MAX + 1),
    ] {
        for t in kinds(bad) {
            let err = t.validate().unwrap_err().to_string();
            assert!(err.contains("is not a text colour"), "{bad:?}: {err}");
        }
    }
    assert!(is_color_name(&"a".repeat(COLOR_NAME_MAX)));
}
