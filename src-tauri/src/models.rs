use serde::{Deserialize, Serialize};

/// Token grammar version this build understands. A project saved by a newer
/// Snipsy may use tokens this build would type literally.
pub const TOKEN_GRAMMAR: u32 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub name: String,
    pub description: String,
    /// Values for `{{var:name}}` tokens.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<ProjectVariable>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_grammar: Option<u32>,
    /// Automations Prepare runs, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prepare_automation_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectVariable {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextSnippet {
    pub id: String,
    pub title: String,
    pub description: String,
    pub text: String,
    pub hotkey: String,
    pub delivery: DeliveryMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_delay: Option<u32>,
    /// Percent chance each letter (A–Z) or digit is mistyped, then fixed (fast-type only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typo_chance: Option<u32>,
    /// Percent of random variation in fast-type key timing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub type_variation: Option<u32>,
    /// Type line breaks as Shift+Enter so chat apps don't send (fast-type only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shift_enter: Option<bool>,
    /// "Type literally": deliver `{{...}}` tokens as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_deck_icon: Option<StreamDeckIcon>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum StreamDeckIcon {
    Preset {
        value: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        foreground: Option<String>,
    },
    Emoji {
        value: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        foreground: Option<String>,
    },
    Generated {
        #[serde(skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        foreground: Option<String>,
    },
    Image {
        value: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        background: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryMethod {
    FastType,
    Paste,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VideoSnippet {
    pub id: String,
    pub title: String,
    pub description: String,
    pub video_file: String,
    pub start_time: f64,
    pub end_time: f64,
    pub hotkey: String,
    pub speed: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_monitor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_behavior: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_cursor: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub click_to_play: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_stops: Option<Vec<PauseStop>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transition_actions: Option<Vec<TransitionAction>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_deck_icon: Option<StreamDeckIcon>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PauseStop {
    pub time: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spotlight: Option<PauseSpotlight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<PauseZoom>,
}

/// ZoomIt-style zoom for a pause stop: centered on a point (percent of the
/// video frame) at a magnification `scale`, animated over `duration_ms`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PauseZoom {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PauseSpotlight {
    pub regions: Vec<PauseSpotlightRegion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_label: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<PauseSpotlightStyle>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PauseSpotlightRegion {
    Rectangle {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PauseSpotlightStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dim_opacity: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glow: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TransitionAction {
    pub trigger_at: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Script {
    pub id: String,
    pub title: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contribution_groups: Vec<AutomationContributionGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_deck_icon: Option<StreamDeckIcon>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationContributionGroup {
    pub id: String,
    pub title: String,
    pub contributions: Vec<AutomationContribution>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AutomationContribution {
    OpenSite {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        url: String,
    },
    /// Starts a program with an argument list; never goes through a shell.
    LaunchApp {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Absolute, or relative to the project folder.
        path: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<String>,
        /// Absolute, or relative to the project folder. Defaults to the project folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        working_dir: Option<String>,
        /// Skip the launch when this executable is already running. Arguments aren't compared.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        skip_if_running: bool,
    },
    /// Waits until a URL answers 2xx or a TCP port accepts connections.
    WaitFor {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        target: WaitForTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WaitForTarget {
    Url,
    Port,
}

impl AutomationContribution {
    pub fn title(&self) -> Option<&str> {
        match self {
            Self::OpenSite { title, .. }
            | Self::LaunchApp { title, .. }
            | Self::WaitFor { title, .. } => title.as_deref(),
        }
    }

    /// Every user-editable text field that may hold `{{...}}` tokens, labelled for errors.
    pub fn text_fields_mut(&mut self) -> Vec<(String, &mut String)> {
        let mut fields: Vec<(String, &mut String)> = Vec::new();
        match self {
            Self::OpenSite { title, url, .. } => {
                if let Some(title) = title {
                    fields.push(("title".into(), title));
                }
                fields.push(("URL".into(), url));
            }
            Self::LaunchApp {
                title,
                path,
                args,
                working_dir,
                ..
            } => {
                if let Some(title) = title {
                    fields.push(("title".into(), title));
                }
                fields.push(("path".into(), path));
                for (index, arg) in args.iter_mut().enumerate() {
                    fields.push((format!("argument {}", index + 1), arg));
                }
                if let Some(dir) = working_dir {
                    fields.push(("working folder".into(), dir));
                }
            }
            Self::WaitFor {
                title, url, host, ..
            } => {
                if let Some(title) = title {
                    fields.push(("title".into(), title));
                }
                if let Some(url) = url {
                    fields.push(("URL".into(), url));
                }
                if let Some(host) = host {
                    fields.push(("host".into(), host));
                }
            }
        }
        fields
    }
}

/// Complete project data returned when opening a project
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectData {
    pub project: Project,
    pub text_snippets: Vec<TextSnippet>,
    pub video_snippets: Vec<VideoSnippet>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_round_trip() {
        let project = Project {
            name: "My Demo".into(),
            description: "A test project".into(),
            variables: vec![ProjectVariable {
                name: "host".into(),
                value: "contoso.com".into(),
                description: None,
            }],
            token_grammar: Some(TOKEN_GRAMMAR),
            prepare_automation_ids: vec!["b".into(), "a".into()],
        };
        let json = serde_json::to_string(&project).unwrap();
        assert!(json.contains("\"tokenGrammar\":1"), "{json}");
        assert!(
            json.contains("\"prepareAutomationIds\":[\"b\",\"a\"]"),
            "{json}"
        );
        let deserialized: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(project, deserialized);
    }

    #[test]
    fn empty_prepare_list_is_not_written() {
        let project: Project = serde_json::from_str(r#"{"name":"Old","description":""}"#).unwrap();
        assert!(project.prepare_automation_ids.is_empty());
        assert!(!serde_json::to_string(&project)
            .unwrap()
            .contains("prepareAutomationIds"));
    }

    #[test]
    fn launch_app_and_wait_for_round_trip_with_minimal_json() {
        let json = r#"[
            {"id":"l","kind":"launchApp","path":"C:\\Tools\\app.exe","args":["--flag","two words"],"workingDir":"src","skipIfRunning":true},
            {"id":"m","kind":"launchApp","path":"app"},
            {"id":"w","kind":"waitFor","target":"url","url":"http://localhost:5173"},
            {"id":"p","kind":"waitFor","target":"port","host":"localhost","port":5432,"timeoutMs":5000}
        ]"#;
        let contributions: Vec<AutomationContribution> = serde_json::from_str(json).unwrap();
        assert!(matches!(
            &contributions[0],
            AutomationContribution::LaunchApp { args, skip_if_running: true, .. } if args.len() == 2
        ));
        let minimal = serde_json::to_string(&contributions[1]).unwrap();
        assert_eq!(minimal, r#"{"kind":"launchApp","id":"m","path":"app"}"#);
        assert!(matches!(
            &contributions[3],
            AutomationContribution::WaitFor {
                target: WaitForTarget::Port,
                port: Some(5432),
                timeout_ms: Some(5000),
                ..
            }
        ));
        let again: Vec<AutomationContribution> =
            serde_json::from_str(&serde_json::to_string(&contributions).unwrap()).unwrap();
        assert_eq!(again, contributions);
    }

    #[test]
    fn older_projects_load_without_variables() {
        let project: Project = serde_json::from_str(r#"{"name":"Old","description":""}"#).unwrap();
        assert!(project.variables.is_empty());
        assert_eq!(project.token_grammar, None);
        assert_eq!(
            serde_json::to_string(&project).unwrap(),
            r#"{"name":"Old","description":""}"#
        );
    }

    #[test]
    fn text_snippet_round_trip() {
        let json = r#"{
            "id": "unique-id",
            "title": "Import Statement",
            "description": "Adds the React import to the top of the file",
            "text": "import React from 'react';",
            "hotkey": "Ctrl+Shift+1",
            "delivery": "fast-type",
            "typeDelay": 30,
            "typoChance": 3,
            "typeVariation": 40,
            "shiftEnter": true
        }"#;
        let snippet: TextSnippet = serde_json::from_str(json).unwrap();
        assert_eq!(snippet.id, "unique-id");
        assert_eq!(snippet.delivery, DeliveryMethod::FastType);
        assert_eq!(snippet.type_delay, Some(30));
        assert_eq!(snippet.typo_chance, Some(3));
        assert_eq!(snippet.type_variation, Some(40));
        assert_eq!(snippet.shift_enter, Some(true));

        let re_json = serde_json::to_string(&snippet).unwrap();
        let re_snippet: TextSnippet = serde_json::from_str(&re_json).unwrap();
        assert_eq!(snippet, re_snippet);
    }

    #[test]
    fn text_snippet_paste_no_delay() {
        let json = r#"{
            "id": "paste-id",
            "title": "Paste Snippet",
            "description": "A paste snippet",
            "text": "hello world",
            "hotkey": "Ctrl+Shift+2",
            "delivery": "paste"
        }"#;
        let snippet: TextSnippet = serde_json::from_str(json).unwrap();
        assert_eq!(snippet.delivery, DeliveryMethod::Paste);
        assert_eq!(snippet.type_delay, None);
        assert_eq!(snippet.typo_chance, None);
        assert_eq!(snippet.type_variation, None);
        assert_eq!(snippet.shift_enter, None);

        let saved = serde_json::to_value(&snippet).unwrap();
        for key in ["typeDelay", "typoChance", "typeVariation", "shiftEnter"] {
            assert!(saved.get(key).is_none(), "{key} should be omitted");
        }
    }

    #[test]
    fn video_snippet_round_trip() {
        let json = r#"{
            "id": "unique-id",
            "title": "Build Process",
            "description": "Shows the build completing in 3x speed",
            "videoFile": "videos/build-process.mp4",
            "startTime": 12.5,
            "endTime": 45.0,
            "hotkey": "Ctrl+Shift+2",
            "speed": 3.0,
            "pauseStops": [
                { "time": 18.5, "label": "Wait for presenter" }
            ],
            "transitionActions": [
                {
                    "triggerAt": "end",
                    "action": "click",
                    "x": 350,
                    "y": 40
                }
            ]
        }"#;
        let snippet: VideoSnippet = serde_json::from_str(json).unwrap();
        assert_eq!(snippet.id, "unique-id");
        assert_eq!(snippet.start_time, 12.5);
        assert_eq!(snippet.speed, 3.0);
        assert!(snippet.pause_stops.is_some());
        let stops = snippet.pause_stops.as_ref().unwrap();
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].time, 18.5);
        assert_eq!(stops[0].label.as_deref(), Some("Wait for presenter"));
        assert!(stops[0].spotlight.is_none());
        assert!(stops[0].zoom.is_none());
        assert!(snippet.transition_actions.is_some());
        let actions = snippet.transition_actions.as_ref().unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, "click");

        let re_json = serde_json::to_string(&snippet).unwrap();
        let re_snippet: VideoSnippet = serde_json::from_str(&re_json).unwrap();
        assert_eq!(snippet, re_snippet);
    }

    #[test]
    fn video_snippet_spotlight_round_trip() {
        let json = r##"{
            "id": "spotlight-id",
            "title": "Focused Output",
            "description": "Highlights a section at a pause point",
            "videoFile": "videos/focused-output.mp4",
            "startTime": 5.0,
            "endTime": 30.0,
            "hotkey": "Ctrl+Shift+3",
            "speed": 1.0,
            "pauseStops": [
                {
                    "time": 12.5,
                    "label": "Explain output",
                    "spotlight": {
                        "showLabel": false,
                        "regions": [
                            {
                                "type": "rectangle",
                                "x": 12.5,
                                "y": 18.0,
                                "width": 35.0,
                                "height": 22.0
                            }
                        ],
                        "style": {
                            "borderColor": "#facc15",
                            "glow": true
                        }
                    }
                }
            ]
        }"##;
        let snippet: VideoSnippet = serde_json::from_str(json).unwrap();
        let spotlight = snippet
            .pause_stops
            .as_ref()
            .unwrap()
            .first()
            .unwrap()
            .spotlight
            .as_ref()
            .unwrap();
        assert_eq!(spotlight.regions.len(), 1);
        assert_eq!(
            spotlight.style.as_ref().unwrap().border_color.as_deref(),
            Some("#facc15")
        );
        assert_eq!(spotlight.show_label, Some(false));

        let re_json = serde_json::to_string(&snippet).unwrap();
        let re_snippet: VideoSnippet = serde_json::from_str(&re_json).unwrap();
        assert_eq!(snippet, re_snippet);
    }

    #[test]
    fn spotlight_effects_disabled_round_trip() {
        let json = r##"{
            "regions": [
                { "type": "rectangle", "x": 10.0, "y": 10.0, "width": 20.0, "height": 20.0 }
            ],
            "style": { "blur": 0.0, "dimOpacity": 0.0, "glow": false }
        }"##;
        let spotlight: PauseSpotlight = serde_json::from_str(json).unwrap();
        let style = spotlight.style.as_ref().unwrap();
        assert_eq!(style.blur, Some(0.0));
        assert_eq!(style.dim_opacity, Some(0.0));
        assert_eq!(style.glow, Some(false));

        let re_json = serde_json::to_string(&spotlight).unwrap();
        assert!(re_json.contains("\"blur\":0.0"));
        assert!(re_json.contains("\"dimOpacity\":0.0"));
        assert!(re_json.contains("\"glow\":false"));
        let re_spotlight: PauseSpotlight = serde_json::from_str(&re_json).unwrap();
        assert_eq!(spotlight, re_spotlight);
    }

    #[test]
    fn pause_stop_zoom_round_trip() {
        let json = r#"{
            "time": 4.5,
            "zoom": { "x": 62.5, "y": 30.0, "scale": 2.5, "durationMs": 650.0 }
        }"#;
        let stop: PauseStop = serde_json::from_str(json).unwrap();
        assert!(stop.spotlight.is_none());
        let zoom = stop.zoom.as_ref().unwrap();
        assert_eq!(zoom.x, 62.5);
        assert_eq!(zoom.y, 30.0);
        assert_eq!(zoom.scale, 2.5);
        assert_eq!(zoom.duration_ms, Some(650.0));

        let re_json = serde_json::to_string(&stop).unwrap();
        assert!(re_json.contains("\"durationMs\":650.0"));
        let re_stop: PauseStop = serde_json::from_str(&re_json).unwrap();
        assert_eq!(stop, re_stop);
    }

    #[test]
    fn pause_stop_without_zoom_serializes_unchanged() {
        let json = r#"{"time":4.5,"label":"Intro"}"#;
        let stop: PauseStop = serde_json::from_str(json).unwrap();
        assert!(stop.zoom.is_none());
        assert_eq!(serde_json::to_string(&stop).unwrap(), json);

        let default_duration: PauseStop =
            serde_json::from_str(r#"{"time":1.0,"zoom":{"x":50.0,"y":50.0,"scale":2.0}}"#).unwrap();
        let re_json = serde_json::to_string(&default_duration).unwrap();
        assert!(!re_json.contains("durationMs"));
    }

    #[test]
    fn video_snippet_no_transitions() {
        let json = r#"{
            "id": "simple-id",
            "title": "Simple Video",
            "description": "No transitions",
            "videoFile": "videos/simple.mp4",
            "startTime": 0.0,
            "endTime": 10.0,
            "hotkey": "Ctrl+Shift+3",
            "speed": 1.0
        }"#;
        let snippet: VideoSnippet = serde_json::from_str(json).unwrap();
        assert_eq!(snippet.transition_actions, None);
    }

    #[test]
    fn script_round_trip() {
        let json = r#"{
            "id": "unique-id",
            "title": "Setup Build Demo",
            "description": "Opens terminal and runs build command",
            "hotkey": "CmdOrControl+Shift+5"
        }"#;
        let script: Script = serde_json::from_str(json).unwrap();
        assert_eq!(script.hotkey.as_deref(), Some("CmdOrControl+Shift+5"));
        assert!(script.contribution_groups.is_empty());

        let re_json = serde_json::to_string(&script).unwrap();
        assert!(!re_json.contains("idempotencyKey"));
        let re_script: Script = serde_json::from_str(&re_json).unwrap();
        assert_eq!(script, re_script);
    }

    #[test]
    fn automation_without_optional_fields_deserializes() {
        let json = r#"{
            "id": "automation-1",
            "title": "Automation",
            "description": "Only required fields"
        }"#;
        let script: Script = serde_json::from_str(json).unwrap();
        assert!(script.hotkey.is_none());
        assert!(script.contribution_groups.is_empty());
    }

    #[test]
    fn automation_contributions_round_trip() {
        let json = r#"{
            "id": "automation-1",
            "title": "Prep Demo",
            "description": "Opens required sites",
            "hotkey": "CmdOrControl+Shift+5",
            "contributionGroups": [
                {
                    "id": "group-1",
                    "title": "Setup",
                    "contributions": [
                        {
                            "id": "docs",
                            "kind": "openSite",
                            "title": "Docs",
                            "url": "https://snipsy.dev",
                            "idempotencyKey": "legacy-ignored"
                        }
                    ]
                }
            ]
        }"#;
        let script: Script = serde_json::from_str(json).unwrap();
        assert_eq!(script.hotkey.as_deref(), Some("CmdOrControl+Shift+5"));
        assert_eq!(script.contribution_groups.len(), 1);
        assert_eq!(script.contribution_groups[0].contributions.len(), 1);

        let re_json = serde_json::to_string(&script).unwrap();
        assert!(!re_json.contains("idempotencyKey"));
        let re_script: Script = serde_json::from_str(&re_json).unwrap();
        assert_eq!(script, re_script);
    }
}
