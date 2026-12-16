---
name: snipsy-authoring
description: Build and edit Snipsy demo projects (text snippets, variables, images, automations, hotkeys) with snipsy-cli, preferably from one project spec file applied with `snipsy-cli apply`, instead of editing JSON by hand. Use when asked to set up, script, check, preview, or change a Snipsy demo project.
---

# Authoring Snipsy projects with `snipsy-cli`

Snipsy is a desktop app for live demos. A project is a folder of JSON files: `project.json`, text snippets, video snippets, `automations/<id>.json`, and an `images/` folder. `snipsy-cli` creates and edits those files safely. Use it rather than writing the project files yourself, because it:

- validates every edit with the app's own rules and refuses changes that would break the project,
- keeps fields it doesn't know about,
- writes atomically, and
- returns stable JSON and exit codes.

The best way to build a whole project is **one spec file** (a single JSON file describing everything) that you `apply`. The per-item commands (`snippet add`, `automation action add`, ...) are there for small edits.

## Rules

- **Always pass `--json`** and read the single JSON object printed to stdout:
  - success is `{"ok":true,"data":{...}}`;
  - failure is `{"ok":false,"error":{"code","message","issues"}}`.
- **Always pass `--project <dir>`** (it defaults to the current folder).
- Check the exit code:

  | Exit | Meaning | What to do |
  |---|---|---|
  | 0 | ok | Carry on. |
  | 2 | usage | Fix the arguments. Run `snipsy-cli <command> --help`. |
  | 3 | invalid | Bad input or the edit would break the project. Fix what `error.issues` names. |
  | 4 | runtime | `not_found`, `not_a_project`, `broken`, `busy` (another edit holds the lock; retry), `io`. |

- The CLI never prompts, never types or touches the clipboard, and never runs an automation. The only command that starts anything is `open`, which starts or signals the Snipsy app itself. `project check --live` makes short read-only requests to `waitFor` URLs and ports; nothing else reaches the network.
- **Trust:** you may add `launch-app` actions. The CLI can't approve them. The first time the app runs an automation with a new or changed launch, the user must review it (**Run once**, **Trust on this machine**, or **Cancel**). Never try to bypass that, and never edit Snipsy's app-data trust store. Tell the user the review will appear.
- **The app doesn't watch files.** After editing, run `snipsy-cli --json --project <dir> open`. It makes the running app open (or reload) the project, or starts Snipsy with it. If the user has unsaved edits in the app, the app asks before switching. Don't edit or `open` while a demo is running.
- Read warnings in `data.warnings`. They don't block the edit but usually mean something will go wrong during the demo, such as a duplicate hotkey or a program that's missing on this machine.

## Spec-first workflow

1. **Write the spec**, for example `demo.snipsy.json` next to the project folder. Start from the worked example below. Get the exact schema with `snipsy-cli schema spec`.
2. **Preview the plan:** `snipsy-cli --json --project <dir> apply demo.snipsy.json --dry-run`. It lists every change (`data.changes`: `add`/`update`/`remove` of `project`, `variable`, `text-snippet`, `video-snippet`, `automation`, `image`, `video`) and the files it would write. Nothing is written.
3. **Apply it:** `snipsy-cli --json --project <dir> apply demo.snipsy.json`.
   - A missing or empty folder becomes a new project (the spec needs `project.name`).
   - An existing project converges to the spec. Applying the same spec again changes nothing (`"changes": []`).
   - If the result would be invalid, it exits `3` and writes nothing.
4. **Check it before the demo:** `snipsy-cli --json --project <dir> project check --live`. It validates offline, then checks this machine:
   - `launch-not-found` (error): a `launchApp` program isn't on this machine.
   - `wait-not-ready` (warning): a `waitFor` URL or port isn't answering yet. That's expected if a launch step starts it.
   - It never launches anything. Hotkey clashes, missing variables and missing images are reported too.
5. **Preview the text:** `snipsy-cli --project <dir> snippet preview <id>` prints exactly what the app will type, with variables, dates and random values resolved. `{{cursor}}` is removed (`data.cursorBack` says how far the caret moves back), `{{clipboard}}` shows as `⟦clipboard⟧`, and images show as `[image:key]`. Add `--spec demo.snipsy.json` to preview straight from a spec before applying. It never types or touches the clipboard.
6. **Open it in Snipsy:** `snipsy-cli --json --project <dir> open`.
7. Tell the user what you built, how to run it, and that the first run of each `launchApp` asks for the launch review.

To change the project later, edit the spec and repeat from step 2. To start from a project someone built in the app, `snipsy-cli --project <dir> export --out demo.snipsy.json` writes its spec; applying that spec to an empty folder rebuilds the same project.

## Spec rules

- Every list is optional. **An omitted list means "leave it as it is".** A listed item is added, or updated in place if its ID exists.
- Items are matched by `id` (variables by `name`, images by `key`, videos by `file`). Keep IDs stable, so re-applying updates instead of duplicating.
- Items in the project but not in a list are kept, unless you pass `--prune`. With `--prune`, they're removed, and an omitted list means empty. Always `--dry-run` first with `--prune`.
- Fields the spec doesn't mention keep their current values, and unknown fields in the project are kept.
- Item fields use the project-file JSON format (see `snipsy-cli schema spec`):
  - Text snippets: `id`, `title`, `text`, optional `description`, `hotkey`, `delivery` (`"fast-type"` default or `"paste"`), `typeDelay`, `typoChance`, `typeVariation`, `shiftEnter`.
  - Automations: `id`, `title`, optional `hotkey`, and ordered `contributionGroups` (steps), each with `id`, `title` and ordered `contributions` (actions): `{"kind":"openSite","id","url","title"?}`, `{"kind":"launchApp","id","path","args"?,"workingDir"?,"skipIfRunning"?}`, `{"kind":"waitFor","id","target":"url","url"}` or `{"kind":"waitFor","id","target":"port","host"?,"port"}` with optional `timeoutMs`.
  - `images`: `{"key": "logo.png", "source": "assets/logo.png"}`. `source` is relative to the spec file. Images must be PNG or JPEG; the CLI copies them into the project's `images/` folder, the same way the app does. Use them in text as `{{image:logo.png}}` (fast-type only; `paste` delivery can't include images).
  - `videos`: `{"file": "intro.mp4", "source": "media/intro.mp4"}` copies a video file into `videos/` as is, for `videoSnippets` to reference. The CLI doesn't inspect or convert video.

## Worked example

`demo.snipsy.json`, next to an `assets/logo.png`:

```json
{
  "specVersion": 1,
  "project": { "name": "Contoso chat demo", "description": "Local web app tour" },
  "variables": [
    { "name": "customer", "value": "Contoso" },
    { "name": "port", "value": "5173" }
  ],
  "textSnippets": [
    {
      "id": "ask",
      "title": "Ask the bot",
      "text": "What did {{var:customer}} order last week?{{cursor}}",
      "hotkey": "CmdOrControl+Shift+1",
      "shiftEnter": true
    },
    {
      "id": "brand",
      "title": "Brand reply",
      "text": "Thanks from {{var:customer}}! {{image:logo.png}}",
      "hotkey": "CmdOrControl+Shift+2"
    }
  ],
  "automations": [
    {
      "id": "setup",
      "title": "Set up the demo",
      "hotkey": "CmdOrControl+Shift+9",
      "contributionGroups": [
        {
          "id": "start",
          "title": "Start the app",
          "contributions": [
            { "kind": "launchApp", "id": "dev", "path": "npm", "args": ["run", "dev"],
              "workingDir": "C:/src/contoso-chat", "skipIfRunning": true },
            { "kind": "waitFor", "id": "ready", "target": "url",
              "url": "http://localhost:{{var:port}}/", "timeoutMs": 60000 }
          ]
        },
        {
          "id": "open",
          "title": "Open it",
          "contributions": [
            { "kind": "openSite", "id": "site", "url": "http://localhost:{{var:port}}/", "title": "Contoso chat" }
          ]
        }
      ]
    }
  ],
  "images": [{ "key": "logo.png", "source": "assets/logo.png" }]
}
```

```sh
snipsy-cli --json --project my-demo apply demo.snipsy.json --dry-run
snipsy-cli --json --project my-demo apply demo.snipsy.json
snipsy-cli --json --project my-demo project check --live
snipsy-cli --project my-demo snippet preview ask      # What did Contoso order last week?
snipsy-cli --project my-demo snippet preview brand    # Thanks from Contoso! [image:logo.png]
snipsy-cli --json --project my-demo open
```

On a machine without `C:/src/contoso-chat`, apply and check warn that the folder is missing, and check warns that `http://localhost:5173/` isn't answering. Both are fine until demo day. Afterwards, tell the user:
- Run **Set up the demo** from **Automations**. The first run shows the launch review for `npm run dev`.
- During the demo, press `CmdOrControl+Shift+1` to type the prompt and `CmdOrControl+Shift+2` for the reply with the logo.

## Editing one item at a time

For small changes you can use the item commands instead of a spec. They validate the same way.

1. Create the project: `snipsy-cli --json project new <dir> --name "<name>"`.
2. Define variables first: `var set <name> <value>`. Reference them as `{{var:name}}`.
3. Add text snippets with `snippet add --title ... --text ...`.
   - For multi-line text, use `--text-file <path>` or `--text-file -` (stdin).
   - Give each an `--id` you can reference later.
4. Add automations. These are ordered steps, each with ordered actions:
   - `automation add --id <id> --title <title> [--hotkey <accel>]`
   - `automation step add <automation> --id <step> --title <title>`
   - `automation action add <automation> open-site|launch-app|wait-for ... [--step <step>]`

   Without `--step`, actions go to the last step, and "Step 1" is created if there are none. Steps and actions run in the order you add them.
5. Optionally set hotkeys: `hotkey set text|video|automation <id> <accel>`. Use Tauri accelerator format, such as `CmdOrControl+Shift+1`.
6. Validate: `snipsy-cli --json --project <dir> project validate`.
   - Exit 0 means valid; `data.warnings` may still list problems worth fixing.
   - Exit 3 means errors to fix, listed in `error.issues` (and in `data.errors`).
7. Images: `image add <file>` copies a PNG or JPEG into `images/` and prints its key (use it as `{{image:<key>}}`); `image list`; `image remove <key>` (refused while a snippet uses it).

Useful reads:
- `project show`
- `snippet list`
- `automation list`
- `automation show <id>`
- `var list`
- `hotkey list`
- `schema [project|text-snippets|video-snippets|automation|spec]`, the JSON Schema generated from the Rust types.
- `export`, the whole project as a spec.

## Text and tokens

Snippet text may contain these tokens:

| Token | Meaning |
|---|---|
| `{{var:name}}` | A project variable. |
| `{{date}}`, `{{date:PRESET}}`, `{{time}}` | The current date or time. Presets: `iso`, `short`, `long`, `us`, `eu`, `year`, `month`, `weekday`. |
| `{{random:N}}` | N random characters, 1–64. |
| `{{cursor}}` | Where the caret ends up after the text is typed. At most one per snippet. |
| `{{clipboard}}` | The clipboard contents. |
| `{{image:...}}` | An image (snippets only). |

Action text fields (`open-site` URL and title, `launch-app` program, arguments, working folder and title, `wait-for` URL, host and title) may use `{{var:…}}`, date/time and random tokens, but not cursor, clipboard or images. An undefined variable is a validation error. Fix it with `var set`.

Snippet delivery options:
- `--delivery fast-type` (the default, types character by character) or `--delivery paste`.
- `--type-delay <ms>` (milliseconds between keystrokes), `--typo-chance <0-20>` (percent per character) and `--type-variation <0-100>` (percent of the delay) make typing look human. All are whole numbers.
- `--shift-enter` types new lines as Shift+Enter, for chat boxes.

## Actions

- `open-site --url <http(s) url> [--title <title>]`
- `launch-app --path <program> [--arg <a>]... [--working-dir <dir>] [--skip-if-running]`
  - Arguments are a list, not one string. Repeat `--arg`.
- `wait-for --url <http(s) url> | --port <n> [--host <host>] [--timeout-ms <ms>]`
  - Waits for a 2xx response or an open port.
  - Default 30 s, range 1–600 s.
  - Put it after a `launch-app` that starts a server.
