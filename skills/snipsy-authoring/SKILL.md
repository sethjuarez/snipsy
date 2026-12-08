---
name: snipsy-authoring
description: Build and edit Snipsy demo projects (text snippets, variables, automations, hotkeys) with the snipsy-cli command line instead of editing JSON by hand. Use when asked to set up, script, or change a Snipsy demo project.
---

# Authoring Snipsy projects with `snipsy-cli`

Snipsy is a desktop app for live demos. A project is a folder of JSON files: `project.json`, text snippets, video snippets, and `automations/<id>.json`. `snipsy-cli` creates and edits those files safely. Use it rather than writing the JSON yourself, because it:

- validates every edit and refuses changes that would break the project,
- keeps fields it doesn't know about,
- writes atomically, and
- returns stable JSON and exit codes.

`snipsy-cli` ships with the Snipsy app. On Windows the installer puts it on the user `PATH` (`%LOCALAPPDATA%\Snipsy\snipsy-cli.exe`); on macOS it's `/Applications/Snipsy.app/Contents/MacOS/snipsy-cli`; the Linux `.deb` installs `/usr/bin/snipsy-cli`. Its version matches the app's.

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

- The CLI never prompts, never runs anything, never opens a browser, never launches a program, and never reaches the network.
- **Trust:** you may add `launch-app` actions. The CLI can't approve them. The first time the app runs an automation with a new or changed launch, the user must review it (**Run once**, **Trust on this machine**, or **Cancel**). Never try to bypass that, and never edit Snipsy's app-data trust store. Tell the user the review will appear.
- **The app doesn't watch files.** If the project is open in Snipsy, ask the user to close and reopen it (or open it from Recent Projects) to see your edits. Don't edit while a demo is running.
- Read warnings in `data.warnings`. They don't block the edit but usually mean something will go wrong during the demo, such as a duplicate hotkey or a program that's missing on this machine.

## Workflow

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
7. Tell the user what you built and how to run it:
   - Automations run from the **Automations** list (**Run**) when no demo is live, or by hotkey during a demo.
   - The first run of a `launch-app` asks for the trust review.

Useful reads:
- `project show`
- `snippet list`
- `automation list`
- `automation show <id>`
- `var list`
- `hotkey list`
- `schema [project|text-snippets|video-snippets|automation]`, the JSON Schema generated from the Rust types.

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

`open-site` URLs and titles may use `{{var:…}}`, date/time and random tokens, but not cursor, clipboard or images. An undefined variable is a validation error. Fix it with `var set`.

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

## Worked example

This builds a demo that opens a local web app, waits for it, and types a prompt into it:

```sh
snipsy-cli --json project new my-demo --name "Contoso chat demo" --description "Local web app tour"
snipsy-cli --json --project my-demo var set customer "Contoso"
snipsy-cli --json --project my-demo var set port "5173"

snipsy-cli --json --project my-demo snippet add --id ask --title "Ask the bot" \
  --text "What did {{var:customer}} order last week?{{cursor}}" --hotkey "CmdOrControl+Shift+1" --shift-enter

snipsy-cli --json --project my-demo automation add --id setup --title "Set up the demo" --hotkey "CmdOrControl+Shift+9"
snipsy-cli --json --project my-demo automation step add setup --id start --title "Start the app"
snipsy-cli --json --project my-demo automation action add setup launch-app --step start \
  --path npm --arg run --arg dev --working-dir "C:/src/contoso-chat" --skip-if-running
snipsy-cli --json --project my-demo automation action add setup wait-for --step start \
  --url "http://localhost:{{var:port}}/" --timeout-ms 60000
snipsy-cli --json --project my-demo automation step add setup --id open --title "Open it"
snipsy-cli --json --project my-demo automation action add setup open-site --step open \
  --url "http://localhost:{{var:port}}/" --title "Contoso chat"

snipsy-cli --json --project my-demo project validate
snipsy-cli --json --project my-demo automation show setup
```

Afterwards, tell the user:
- Open `my-demo` in Snipsy (or reopen it if it was open).
- Run **Set up the demo** from **Automations**. The first run shows the launch review for `npm run dev`.
- During the demo, press `CmdOrControl+Shift+1` to type the prompt.

The `wait-for` URL uses `{{var:port}}`, so validation requires the `port` variable. If the working folder or `npm` isn't on this machine, validation warns but still succeeds.
