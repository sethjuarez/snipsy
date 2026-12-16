//! Shows what a text snippet will deliver, resolved the way the app resolves
//! it, without touching the clipboard or typing anything.

use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, Local};
use serde::Serialize;

use crate::models::{ProjectVariable, TextSnippet};
use crate::snippet_text::{parse_snippet, Segment};
use crate::spec::ProjectSpec;
use crate::store;
use crate::tokens::{self, Piece, Values};

/// Stands in for `{{clipboard}}`; the real clipboard is never read.
pub const CLIPBOARD_PLACEHOLDER: &str = "\u{27e6}clipboard\u{27e7}";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub id: String,
    /// The delivered text, with `[image:<key>]` where an image is pasted.
    pub text: String,
    /// Images pasted, in order.
    pub images: Vec<String>,
    /// Left-arrow presses after delivery that put the caret at `{{cursor}}`.
    pub cursor_back: usize,
    /// Things that will differ at delivery time.
    pub notes: Vec<String>,
}

pub fn preview_snippet(snippet: &TextSnippet, variables: &[ProjectVariable], now: DateTime<Local>) -> Result<Preview, String> {
    let segments = parse_snippet(&snippet.text, snippet.raw.unwrap_or(false))
        .map_err(|e| format!("Snippet \"{}\": {e}", snippet.id))?;
    let mut notes = Vec::new();
    if segments.contains(&Segment::Clipboard) {
        notes.push(format!("{CLIPBOARD_PLACEHOLDER} is replaced by the clipboard text at delivery."));
    }
    if segments.iter().any(|s| matches!(s, Segment::Date(_) | Segment::Time)) {
        notes.push("Dates and times use the moment of delivery.".into());
    }
    if segments.iter().any(|s| matches!(s, Segment::Random(_))) {
        notes.push("Random values change each demo session.".into());
    }
    // Within one delivery, the same length gives the same value, as in the app.
    let mut randoms: HashMap<u32, String> = HashMap::new();
    let mut rng = fastrand::Rng::new();
    let mut random = |length: u32| {
        randoms
            .entry(length)
            .or_insert_with(|| tokens::random_string(length, &mut rng))
            .clone()
    };
    let values = Values { variables, now, clipboard: Some(CLIPBOARD_PLACEHOLDER) };
    let resolved = tokens::resolve(&segments, &values, &mut random).map_err(|e| format!("Snippet \"{}\": {e}", snippet.id))?;
    let mut text = String::new();
    let mut images = Vec::new();
    for piece in &resolved.pieces {
        match piece {
            Piece::Text(t) => text.push_str(t),
            Piece::Image(key) => {
                text.push_str(&format!("[image:{key}]"));
                images.push(key.clone());
            }
        }
    }
    Ok(Preview { id: snippet.id.clone(), text, images, cursor_back: resolved.cursor_back, notes })
}

fn find<'a>(snippets: &'a [TextSnippet], id: &str) -> Result<&'a TextSnippet, String> {
    snippets
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| format!("Text snippet \"{id}\" doesn't exist."))
}

/// Previews a snippet in the project folder `dir`.
pub fn preview_in_project(dir: &Path, id: &str) -> Result<Preview, String> {
    let data = store::load_project_data(dir)?;
    preview_snippet(find(&data.text_snippets, id)?, &data.project.variables, Local::now())
}

/// Previews a snippet straight from a spec, before it is applied.
pub fn preview_in_spec(spec: &ProjectSpec, id: &str) -> Result<Preview, String> {
    let snippets = spec.text_snippets.as_deref().unwrap_or_default();
    let variables = spec.variables.as_deref().unwrap_or_default();
    preview_snippet(find(snippets, id)?, variables, Local::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::DeliveryMethod;
    use chrono::TimeZone;

    fn snippet(text: &str) -> TextSnippet {
        TextSnippet {
            id: "s".into(),
            title: "S".into(),
            description: String::new(),
            text: text.into(),
            hotkey: String::new(),
            delivery: DeliveryMethod::FastType,
            type_delay: None,
            typo_chance: None,
            type_variation: None,
            shift_enter: None,
            raw: None,
            stream_deck_icon: None,
        }
    }

    fn vars() -> Vec<ProjectVariable> {
        vec![ProjectVariable { name: "site".into(), value: "https://x.test".into(), description: None }]
    }

    #[test]
    fn resolves_tokens_like_delivery_without_the_clipboard() {
        let now = Local.with_ymd_and_hms(2026, 3, 4, 5, 6, 7).unwrap();
        let preview = preview_snippet(
            &snippet("Go {{var:site}} {{image:a.png}}{{random:6}}-{{random:6}} {{clipboard}}{{cursor}}!"),
            &vars(),
            now,
        )
        .unwrap();
        let random = &preview.text[preview.text.find("[image:a.png]").unwrap() + 13..][..6];
        assert_eq!(preview.text, format!("Go https://x.test [image:a.png]{random}-{random} {CLIPBOARD_PLACEHOLDER}!"));
        assert_eq!(preview.images, vec!["a.png"]);
        assert_eq!(preview.cursor_back, 1);
        assert_eq!(preview.notes.len(), 2);
    }

    #[test]
    fn raw_snippets_and_missing_variables() {
        let mut raw = snippet("{{var:site}}");
        raw.raw = Some(true);
        assert_eq!(preview_snippet(&raw, &[], Local::now()).unwrap().text, "{{var:site}}");
        let error = preview_snippet(&snippet("{{var:nope}}"), &vars(), Local::now()).unwrap_err();
        assert!(error.contains("nope"), "{error}");
    }
}
