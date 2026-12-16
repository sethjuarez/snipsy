//! JSON Schemas generated from the Rust types the app loads, so they can't
//! drift from what Snipsy actually accepts.

use schemars::schema_for;
use serde_json::Value;

use crate::models::{Project, Script, TextSnippet, VideoSnippet};
use crate::spec::ProjectSpec;

pub const SCHEMA_NAMES: [&str; 5] = ["project", "text-snippets", "video-snippets", "automation", "spec"];

/// Schema for one project file, by name (see [`SCHEMA_NAMES`]).
pub fn schema(name: &str) -> Option<Value> {
    let schema = match name {
        "project" => schema_for!(Project),
        "text-snippets" => schema_for!(Vec<TextSnippet>),
        "video-snippets" => schema_for!(Vec<VideoSnippet>),
        "automation" => schema_for!(Script),
        "spec" => schema_for!(ProjectSpec),
        _ => return None,
    };
    serde_json::to_value(schema).ok()
}

/// Every schema, keyed by name.
pub fn all_schemas() -> Value {
    Value::Object(
        SCHEMA_NAMES
            .iter()
            .map(|name| (name.to_string(), schema(name).expect("known schema")))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_use_the_file_field_names() {
        let text = serde_json::to_string(&all_schemas()).unwrap();
        for field in [
            "tokenGrammar",
            "contributionGroups",
            "workingDir",
            "skipIfRunning",
            "timeoutMs",
            "typoChance",
            "openSite",
            "launchApp",
            "waitFor",
            "fast-type",
        ] {
            assert!(text.contains(&format!("\"{field}\"")), "{field} missing from schema");
        }
        assert!(!text.contains("working_dir"));
        assert!(!text.contains("prepareAutomationIds"), "Prepare is not part of the CLI surface");
        assert!(schema("nope").is_none());
    }
}
