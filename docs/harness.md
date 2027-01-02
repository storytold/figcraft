# The in-app agent (harness)

FigCraft can run an AI agent **inside the app**: the Agent tab of the left sidebar, which edits the
open document through the same commands and tools an external MCP client uses. This document is
the module's contract: what it is made of, which lines it adds to the upstream tree, how to keep
those lines rebasing cleanly, and what it deliberately does not do.

## Opening it

The rail (the far-left icon column) has an **Agent** tab beside File and Assets
(`LeftTab::Agent`). While it is selected the left panel holds the conversation alone: a header
(New chat, Connections), the messages, and the composer pinned to the bottom. File and Assets
bring Pages and Layers back. The window remembers whether it was left on the Agent tab (`panel`
in `agents.json`) and opens on it next time; a build with no settings folder (the browser, tests)
never does, so every test that measures the File tab is unchanged.

The conversation reads like a chat: the person's messages in bubbles on the right, the agent's
answers as plain text, and each run of tool calls folded into one line ("5 steps", "Running
frame.create") that opens to show every call. A failed turn is a card with a way to check the
connection; a permission request is a card with Allow and Deny. With no conversation yet, the tab
offers a few example requests, or the connection choices when nothing is connected.

## Working with the canvas

- **Selection chips.** The layers selected on the canvas show as chips above the composer (icon and
  name). A request carries them: its context is their `inspect.designContext` and the agent is told
  their names and ids. A chip's × leaves that layer out of the next request (a new selection
  brings it back); clicking a chip selects the layer. The sent message shows the layers it carried,
  and clicking one there selects it again.
- **@ names a layer.** Typing `@` at the start of a word lists the file's layers whose names hold
  what follows (components first, then pages, frames, instances, text, the rest; with nothing typed,
  only components, pages and frames). Arrows move, Enter or Tab picks, Escape closes. The pick
  replaces the typed word with `@Name` and joins the chips, so the layer goes with the request
  like a selected one, without selecting it.
- **Suggestions for the selection.** With the composer empty, up to three requests for what is
  selected show above it (text: rewrite, translate, type hierarchy; a component: states, a check,
  a description; frames: spacing, auto layout, variations; instances and other layers their own).
  A click sends one.
- **Tone dial.** With text selected, two sliders under the suggestions set the tone of a rewrite:
  Formal to Casual and Concise to Expanded, each in five steps. Tab reaches them and the arrow keys
  move each along its axis (Home and End go to either end). The line below names the tone, read
  out as it changes. **Rewrite in this tone** sends the request: the agent edits the selected text
  layers in place, as one version whatever the Versions setting says. The answer's Undo takes the
  rewrite back. With no model connected, the dial says so and offers **Connect a model…** instead.
- **Design system.** A request carries the file's styles (`style.list`), variables
  (`variable.list`) and components (names and ids; a variant set once), with an instruction to
  build with them (`{$var}`, `fillStyle`, `textStyle`, `effectStyle`, `instance.create`) and to
  say when a raw value was needed. It goes once per conversation and again only when it changed
  (a hash of the text), so it does not cost tokens on every turn.
- **Design-language documents.** The file's Markdown documents (the Document tool's layers, where
  a team writes its rules: voice, spacing, which component to use when) go with the design system,
  on the same terms, with an instruction to follow them (`crates/agent/src/documents.rs`). Each is
  sent whole under its id and name while all of them, names and notes included, fit their room:
  16,000 characters at most, and never more than what the smallest request a model takes (60,000
  characters) leaves after the person's words, the attached images a model that reads images is
  sent, the skills, the design system, the pages and the
  layers' context. Past that each gets an even share, shortened in the middle, and the agent reads
  a shortened one with the `design_documents` tool. With more documents than fit at all, the rest
  are only counted. An edit anywhere in a document, a part left out included, sends them again. A
  file with documents and no design system still sends them. The in-app agent sees at most
  60,000 characters of any one tool result, so it reads a longer document as both ends with the
  middle left out; an MCP client gets every source whole.
- **Screenshot to layers.** With an image attached and the box empty, *Rebuild as editable
  layers* sends a short request; the model also gets fixed instructions (a new frame beside the
  content, nested auto layout, real text, the file's design system, then a screenshot to compare
  and fix) that the bubble does not show.
- **Time and tokens.** Under each answer: how long it took and the tokens it used (the turn's
  difference in the provider's count; no count, time only).
- **Pages.** A request carries the file's pages and the top-level frames on each (names and ids,
  which one is in front), once per conversation and again when they changed, with how to read
  one (`design_context` with its frames), open one (`page.select`, said aloud), add one
  (`page.add`) and move frames (`object.moveToPage`). The rules put the design system on
  `00 · Design System` and screens on pages named by flow; the list says when that page is missing. A page named with `@` stands
  for the frames on it. (The selection context also stopped sending a `maxBytes` that
  `inspect.designContext` refuses, which had left requests without it.)
- **The design system page.** Every file's design system lives on the page `00 · Design System`,
  first in the file. The agent's `design_system` tool (`crates/agent/src/brief.rs`) reads it (the
  page, its *Design guidelines* text, the variable collections) or, with a spec (product,
  platform, language; primary, secondary, accent, greys, status colours, light/dark; heading,
  body and code fonts and a type scale; spacing step, corners, shadows, border; an open-source
  icon set by name with style, stroke and size; tone, imagery, contrast, notes), makes or updates
  it: the page, moved first; through `command.batch` in one undo step the Primitives collection
  (ten-step OKLCH ramps), Theme (roles aliasing them, Light and Dark), Sizes (space, radius,
  border, icon), ten text styles, three shadow styles and FigCraft's design review settings
  (`design.configure`: grid, radii, brand colours, AA/AAA preset); and a *Design guidelines* text
  on the page with the choices tokens can't hold. Running it again updates them instead of making
  copies. Icons are never downloaded: the agent draws them in the named set's manner or the person
  imports them.
- **How the agent works.** Its rules (`app_rules` in `crates/agent/src/session.rs`) let it read
  and change every page and layer (no approval for canvas, page, variable or style commands; only
  files and the network ask), and give a design request three steps. (1) Foundations first: the
  file must have `00 · Design System`. Without it the agent proposes a design system in a few
  lines and waits for the person to confirm or change it, then calls `design_system` with the spec
  and lays out the foundations and base components on that page (*Design system setup* skill).
  With it, the agent reads it first. A file that needs none (brand explorations, icon drawing,
  one-off comps): when the person declines the proposal or says not to ask in this file, the agent
  calls `design_system` with `skip: true`. That choice is kept in the file itself (document data
  `figcraft.agent` / `designSystem`, saved, synced and undone like any edit), so later
  conversations skip step 1 there without asking; `skip: false` brings the proposal back, and
  asking for a design system still makes the page. (2) Design with the system. (3) Before finishing, the *Design
  review* skill: `design.audit`, `design.fix`, `design.audit` again, then a screenshot for what no
  rule measures, with the score before and after. Small edits to existing layers skip step 1. The
  idea of starting from a design library with variables and themes comes from pen.dev's public
  documentation (docs.pencil.dev); nothing of its app was opened or copied (AGENTS.md, clean
  room).
- **Screenshot check.** The agent can take a screenshot whenever it needs to. **Always check with
  a screenshot** in the composer's **+** menu (also Connections › Advanced) makes it take one
  after every answer that changed the canvas and fix what differs from the request.
- **Skills.** Named instructions for a kind of work (`crates/agent/src/skills.rs`, on craft-agent's
  skills from craft-libs). Five come
  with the app (mobile app screen, landing page, design review, design system setup, dark mode); the person's own are Markdown files in `agent-skills/` beside `agents.json`
  (`---` header with `name` and `description`, then the instructions), and one with a built-in
  skill's name replaces it. The book icon in the header opens the Skills screen: the list, a
  read-only view of a built-in skill (*Make a copy to edit*), and an editor (name, when to use
  it, instructions; Save, Delete). Typing `/` at the start of a word lists the skills; the pick
  becomes a chip and its instructions go with the request (the bubble shows `/Name`). The model
  is told the list (names and descriptions; through an API key once per conversation and again
  when it changed, through Claude Code, Codex and OpenCode with every request) and loads one with
  the `load_skill` tool: the API-key loop answers it itself, and the loopback MCP endpoint adds it
  to FigCraft's tools for the command-line agents.
- **Ask agent.** The canvas's context menu, for a selection, starts with *Ask agent…* (open the tab
  with the selection attached and the composer focused) and *Agent quick actions* (tidy up, make a
  component with variants, three variations, a contrast check), which send at once. ⌘⇧M
  (Ctrl+Shift+M) does what *Ask agent…* does.
- **Rename layers.** *Rename layers* (`object.renameFromContent`) names the selected layers and
  everything in them after their content, in one step: the canvas's context menu, the Actions
  palette, and the Agent tab's asks for any selection (*Rename the layers from their content*).
  From the context menu it renames the layers the menu was opened on: right-clicking one row of
  the layers panel renames that layer and what it holds, not the rest of the selection.
  The window asks the connected model on its own, outside the conversation and with no tools, so
  the composer's draft, attachments and versions setting are untouched: each layer's kind, name,
  text (its first 160 characters), the component an instance comes from and the layer it is in,
  150 layers per request, every layer of the selection. Each layer to rename also carries a short
  summary of what it holds, read from the whole selection (up to 12 entries, each once, nearest
  first: texts, overrides in instances included, then components, then hand-given names in the
  room left), so a container is named from its contents even when they fall in another request.
  What a layer to rename holds beyond its own request and that summary (text, components or
  hand-given names, in any later part of 150 layers, whether that part renames layers or not) is
  first summed up by the model: one phrase per layer and part (up to 200 characters), about that
  layer's own contents only, quoting the telling text; text counts as covered only when the
  summary quotes all of it (an entry cut to 60 characters doesn't). Layers that hold the same
  layers of a part share one phrase, and one request asks for at most 20 phrases about at most
  600 layer ids. The layer carries those phrases, so an
  override deep in a long list still reaches the request naming its frame, and a nested frame is
  not described by its sibling's text. Every request is sized for the connected model: what it
  sends and the answer it asks for fit the model's context window and answer length (an
  estimate on the safe side), so a small model gets more, smaller requests. The limits are the
  ones the Agent tab sizes its requests by: what the model's endpoint reports (asked once per
  rename), else the connection's own; a request asks for an answer no longer than that. An
  endpoint that reports no answer length isn't sent one and may stop answers at a shorter
  limit of its own: when it cuts a naming or summing-up request short, that request alone is
  asked again in two halves (half its names, or half its phrases), down to one name or one
  phrase about one layer, and everything already answered is kept. A request takes as many layers as fit; a frame whose
  text follows it is planned together with that text where they fit, so it needs no phrase about
  it. A naming request
  writes each phrase once, however many of its layers carry it, and keeps room for one phrase
  per layer that may get some (one holding something that neither the request itself lists nor
  its summary quotes in full); when a request's phrases take more, the model first joins a
  layer's phrases into one (each phrase is kept short enough, quoting included, that two
  always fit such a request). When the model cuts its answer to such a join short, the window
  joins those phrases itself instead: the start of each, in order, cut to the room of one phrase,
  so later phrases may be left out. The rename then goes on to the names. A model whose window can't take even one layer is refused before
  anything is sent; one with room for names but not for phrases is refused only when the
  selection needs phrases. A file shown at an earlier version, or one
  that can't be edited in a live session, is refused before the model is asked. Only a model
  connected with an API key is asked: a command-line agent (Claude Code, Codex, OpenCode) runs
  with the tools, hooks and MCP servers of its own setup, so with one connected the command is
  refused and says why, before anything is sent. An answer that isn't the JSON asked for, leaves
  out a layer of its request or gives one back the default name it has is asked for once more; if
  that one falls short too, nothing is renamed and the window says so. It keeps only names for the
  layers it asked about and applies them with the same command (`names`), as one undo step of its
  own, and each to its own layer only, even while matching layers of all variants are edited
  together, and with the instances that follow a renamed component in the same step, so Undo
  from an instance's page takes it back. Names that arrive during a drag or resize wait for it to
  end; names that arrive after switching to Inspect are dropped, and so is a name for a layer that
  was removed meanwhile, even if a new layer took its id (the other selected layers are still
  renamed). The command checks them again against the selection and
  the rule, skips a name a layer already has (it stays a default name), and refuses them, leaving
  undo and redo as they were, while an earlier version is shown. A selection of more than 5,000
  layers, or more than 1,000 to rename, is refused before anything is sent. **Only default names change**: a name
  the app gave ("Frame 12", "Rectangle 3", "Text", "Union") is replaced. A name given by hand
  (Rename, Batch rename, `node.set {name}`; marked on the layer, so a typed "Frame 12" is kept too),
  a text layer named after its own first line, an instance named after its component and a
  library's read-only copy stay. An instance's contents follow its component and are never
  renamed, but they are sent as context: their text, overrides included, says what the instance is
  for. Files from before the mark have
  none: there a default-looking name is renamed. A selection with no default name is refused.
  With no model connected the command is refused and says so, whatever is selected (a notice in the
  window; the error in CLI and MCP results); while a rename is waiting for the model it says that
  instead. A call that names a file behind the tab in front (`document`) is refused too, before the
  model is asked: the names would come back to the file in front. Without a model, `list: true` returns the same description and `names` applies names an
  MCP client chose, to the layers of `ids` (or the selection) only.
- **Generate vector.** *Generate vector* (`vector.generate {prompt, size?, stroke?}`) draws a
  description, such as "a settings gear", as an icon of editable vector layers. Type the
  description in the Agent tab's composer and choose **Make an editable icon** above it (the
  description is drawn, not sent to the agent), or pick the empty conversation's *Draw a settings
  gear icon with rounded strokes*. From the Actions palette it opens the Agent tab for the
  description (the browser version has no Agent tab and doesn't list it). The window asks the connected model on its own, outside the conversation and with
  no tools, for SVG drawn with strokes on a 24-unit grid, and imports the answer with FigCraft's
  own SVG importer: a frame of vector layers named after the description, whose strokes stay
  strokes, with their weight, caps and joins, not outlined. The frame is what gets selected: to
  edit points, select a shape inside it (double-click into the frame, or pick it in the layers
  panel) and press Enter for vector edit mode. It is sized so its longer side is `size` (24 px by default; strokes scale with it,
  or are all `stroke` px wide when that is given), placed in the middle of the one selected frame
  (put inside it), else in the middle of the view, selected, and recorded as one undo step. The
  drawing must contain at least one editable stroke when you specify `stroke`. If the drawing
  has none, the command asks you to try again. Filled details can appear alongside strokes. The
  place, page included, is taken when the command runs: selecting another frame or going to
  another page while the model draws doesn't move it (it is selected only when it lands on the
  page shown), and a frame deleted meanwhile leaves the drawing in the middle of that frame's
  page's view (as that page was last left). The importer's limits apply: markup it can't read (an
  answer cut off before `</svg>` included) is refused with its reason, and so is a drawing with no
  shapes, or with text or images, which have no points to edit; nothing changes then. An answer
  the model was cut off in at its length limit is never placed: the window says so, with what the
  importer says of the SVG it began. When the importer had to leave parts out (past its depth or
  layer limits, or something it can't represent), the notice after placing says what. The description stays in the
  composer until the drawing is placed, so after a failure it is there to try again. With no model connected, or only a
  command-line agent, the command is refused and says why before anything is sent; one drawing is
  made at a time, and a file shown at an earlier version, one that can't be edited in a live
  session, or one behind the tab in front is refused too. A drawing that arrives during a drag
  waits for it to end; one that arrives in Inspect or after another file came to the front is
  dropped. With `svg` (markup of an MCP client's own) no model is asked, and `parent`, `x` and
  `y` choose the frame and the point the middle goes to.
- **Images.** The composer's **+** pastes an image from the clipboard or attaches a render of the
  selection (`file.export` PNG); ⌘V in the composer attaches a clipboard image; an image dropped
  on the Agent tab is attached instead of placed on the canvas. Images are scaled to 1568 px at
  most, sent as PNG, six per request at most. API-key models get them as image blocks (a model
  whose *reads images* is off is told they were left out); Claude Code reads them from a
  `stream-json` message on its input; Codex and OpenCode get files (`--image`, `--file`) written
  under `agent-chats/cli/attachments/`. Each image in the composer shows its name and size before
  conversion. Hover to read a long name in full. Tab to the remove button and press Enter to
  leave the image out of the request.
- **Messages.** *Copy* under an answer, *Edit* under the last request (it goes back in the box),
  *Try again* on a failed turn. A request typed while the agent works is queued above the composer
  (removable) and sent when the turn ends; a failed turn holds the queue. A request queued in
  Developer Mode is sent read-only, even if the window is back in Design by then, and so is *Try
  again* on a request that was sent in Developer Mode. Each error's *Try again* sends the request
  that failed there, and the conversation keeps which requests were sent in Developer Mode, so a
  chat opened again later retries them read-only too (the saved history keeps that mark with its
  request).
- **History.** The clock in the header lists this file's chats; *New chat* keeps the last one there.
  Each chat is `<slug>[-<time>].ui.json` / `.context.json`, and `<slug>.current` names the one
  shown. *Delete this chat* removes its files.

## What it is

| Piece | Crate | Layer |
|---|---|---|
| Provider adapters, the tool-call loop, the bridge | `crates/agent` (`figcraft-agent`) | L6 |
| The panel (composer, conversation, setup) | `crates/ui-egui/src/chat.rs` (ours) | L6 |
| Tool surface | `figcraft-mcp`'s `tool_definitions` / `call_tool` (unchanged) | L6 |
| Command execution | `figcraft-ui-egui`'s control queue (unchanged) | L6 |

The agent is **not** a second implementation of the tool set. It implements
[`figcraft_mcp::Backend`] over a channel to the UI thread, so every tool call becomes the same
control request `figcraft-cli mcp --attach` sends. Window routing, screenshot admission and command
behaviour are therefore identical for both. File access is not: the agent's requests are confined
to the automation roots the app was started with, or to the agent folders (Preferences › AI agents,
`Documents/ArtCraft/Agents/FigCraft` by default) when it was started without any, as an outside
agent's are (#3866). An `--attach` request is confined only by the launch roots.

```
chat panel (UI thread)
   │ send prompt
   ▼
Worker thread ──── HTTPS + SSE ────► provider (OpenAI Completions / Anthropic Messages)
   │  tool calls
   ▼
Remote (Backend) ── Call ──► Chat::take_bridge_calls ──► app.control_queue
                                                              │
                                              control::handle │ (UI thread)
                                                              ▼
                                                        FigCraft session
```

## Connecting a model

The **Connections** screen (the `…` button in the header, or the empty tab) has two groups, and
neither asks for an endpoint, a model id or token limits.

**Use a subscription** runs a command-line agent the person already installed and signed in to,
so their own plan pays for it and FigCraft never holds that login:

| Card | Program | Plan |
|---|---|---|
| Claude Code | `claude` | Claude Pro / Max |
| Codex | `codex` | ChatGPT |
| OpenCode | `opencode` | whatever OpenCode is signed in to (OpenCode Go, Zen, …) |

`cli::status` looks for the program on `PATH` and in the folders installers use (`~/.local/bin`,
`~/.opencode/bin`, Homebrew, …) and asks it whether it is signed in. On Windows it takes the
`.exe`, or for Codex and OpenCode also the `.cmd` launcher pnpm and npm install; a batch launcher
can't pass a line break in an argument, so those two then get the request on standard input
(Codex: `-` as the prompt). A card then shows **Connect**, or the install or sign-in command with a
Copy button; the install command is the one for the platform (`CliPreset::install_command`; Codex
on Windows: its PowerShell installer).

The command-line agents run through craft-libs' `craft-agent` crate; FigCraft hands it its tools
and rules (`crates/agent/src/tools.rs`). A turn runs the program once, non-interactively, and reads
its JSON event stream (craft-agent's `cli`): Claude
Code with `-p --output-format stream-json --include-partial-messages`, Codex with `exec --json`,
OpenCode with `run --format json`. The program keeps the conversation and the next turn resumes it
by the session id it reported (kept in `<slug>.context.json`). Its built-in tools are left out
(Claude Code: `--tools "" --strict-mcp-config`; OpenCode: an agent whose only tools are
`figcraft_*`; Codex: a read-only sandbox) and FigCraft's tools are attached over MCP:

craft-agent's `mcp_http` serves FigCraft's tools on `127.0.0.1:<random port>/mcp` for the length of
the conversation (Streamable HTTP, JSON answers only). It needs the bearer token handed to the run of
the program, a new one for each run, and refuses a request with an `Origin` header or a non-loopback
`Host`. Its tool calls go through the same Ask/Auto gate and Developer Mode rules as the in-app loop,
then to a thread of FigCraft's that runs them through the same bridge and control queue
(`tools::serve`), and their cards reach the panel from there, so the conversation looks the same
whichever way the model is reached. The model picker
offers the program's own aliases (Claude Code: sonnet, opus, haiku; OpenCode: `opencode models`),
with **Default model** leaving the choice to the program.

OpenCode takes its agent and the MCP server from `OPENCODE_CONFIG_CONTENT`. OpenCode 2's `run`
joins a background service when one is running (the OpenCode desktop app keeps one up), and that
service never sees the variable: the turn would fail with "Agent not found". So the turn runs as
`run --standalone`, on a server of its own that is started with FigCraft's config. Conversations
still resume, because OpenCode keeps its sessions in a data folder that all its servers share.
Before the first turn FigCraft asks `opencode run --help` whether the option exists, because an
older OpenCode refuses an argument it doesn't know. An answer is kept per program until FigCraft
quits; a question that fails or is stopped is asked again on the next turn, and Stop pressed while
it runs ends it and starts no turn.

On Windows every program the Agent tab starts (the turn, the sign-in, model and `--help` questions,
and the `taskkill` that Stop uses) is created without a console window.

**Use an API key** opens a card with one key field: Anthropic, OpenAI, OpenCode Go, OpenCode Zen,
OpenRouter, DeepSeek, and the local Ollama and LM Studio (no key). **Connect** lists the
endpoint's models (`GET {base}/models`) as the check that the key works, then picks a model with
`config::pick_model`: the preset's preferred family, newest first, skipping small and non-chat
models. A refused key, an unreachable host and a missing local server each get a plain message.

Everything else — endpoint, key, model by hand, reads images, prices, the review pass — is under
**Advanced** on the Connections screen (alongside the active connection's **Reasoning** fallback).
Switching model, connection, and **Thinking effort** (for API-key models that support configurable
effort) is done directly from the model chip in the composer (`Model · Effort ▾` when a non-Auto
effort is active, or `Model ▾` otherwise).

Connections are stored in `<settings folder>/agents.json`, mode `0600` on Unix because the file
holds API keys. A connection left with neither a key nor a model (an older, half-finished setup)
is dropped when the file is read. Connections are not read from environment variables; a proxy
environment variable is honoured by `ureq` as usual.

An `https` endpoint's certificate is always verified, against the authorities live sessions trust
([server.md](server.md#behind-a-reverse-proxy-tls)): Mozilla's roots, the operating system's
certificate store (unless `FIGCRAFT_NO_SYSTEM_ROOTS` is set) and the PEM file `FIGCRAFT_CA_FILE`
names. A model server behind a private or company authority works once that authority is added to
the computer's trusted certificates or named in the variable. An unknown authority's error names
both ways; an unreadable `FIGCRAFT_CA_FILE`, or one with no certificate the app can use, fails
every request rather than trusting less. The authorities (or that error) are read once, the first
time the agent needs them, and kept until FigCraft quits: after adding an authority to the
computer or setting or fixing `FIGCRAFT_CA_FILE`, restart FigCraft.

## Step limit

Through an API-key connection, one request may take up to 60 model steps (each step may run
tools); a turn that reaches the limit ends with *the agent stopped after N steps without
finishing; ask it to continue*. Set `FIGCRAFT_AGENT_MAX_STEPS` before starting the app to change
it: a whole number from 1 up, capped at 10,000. Anything else (empty, `0`, not a number) keeps 60.
The value is read when the panel starts its agent, so restart the app after changing it.
Command-line agents (Claude Code, Codex, OpenCode) run their own loop and are not affected.

### API-key dialects

- **OpenAI Completions** — `{base}/chat/completions`: OpenAI, OpenCode Zen/Go, OpenRouter,
  DeepSeek, Ollama, LM Studio, any compatible gateway. Requests carry `x-opencode-session` for
  `opencode.ai` hosts (stable id per conversation, for prompt cache affinity).
- **Anthropic Messages** — `{base}/messages` with `x-api-key` and `anthropic-version: 2023-06-01`.

A provider is ready when it has a base URL and a model id; a subscription is always ready (an
empty model means the program's default).

**Model limits.** On the first request to a connection (dialect, endpoint, key and model), the
agent reads the selected model's entry from `GET {base}/models`: its context window
(`context_window`, `context_length`, `max_input_tokens` or `max_context_length`) and its output
limit (`max_output_tokens`, `max_completion_tokens`, `top_provider.max_completion_tokens` or
`max_tokens`). Where the endpoint lists neither, or the lookup fails, the connection's stored
`contextWindow` / `maxTokens` (128,000 / 8,192 by default) apply; a failed lookup is tried again
after a minute, and at once when the connection changes. A lookup that takes longer than ten
seconds counts as failed, and Stop ends the request at once while it waits. The answer may use the reported output
limit up to 32,768 tokens (or a higher `maxTokens` saved on the connection), never more than half
the context window nor half of what the instructions and tool definitions leave of it, so a small
model still has room for the request; an OpenAI-compatible request sends it as `max_tokens` only when the endpoint
reported one. The conversation is sized at about three characters a token, and each image as
about 1,600 tokens, which is what providers charge for a scaled-down image whatever its encoded
size: the window less the
answer's output limit (and at least 24,000 characters where half the window has them) and less the
instructions and tool definitions every request carries, up to 800,000 characters. A request
larger than that is refused before it is sent, and a window with no room left at all refuses
every request with a message saying so. Older tool output is left out of the conversation to fit,
the last eight messages stay whole where they can: when the older ones are not enough, the end of
recent tool output and of the design context attached to recent requests is clipped too (every
tool call keeps its result, and the person's own words are never shortened there), and a
conversation that still does not fit is refused before it is sent. The attached context travels
in a block of its own beside the person's words, so older context is left out before any of them,
and the newest request is refused as too large only when its words and images alone do not fit:
its attached context is clipped to the room the model has, or left out with a note when not even
its start fits. The check runs on a shortened copy, so a refused request leaves the conversation as it
was. The conversation itself is shortened only once the model's limits are known: a
reopened one is not trimmed when it is loaded, and while a lookup has failed each request sends a
shortened copy, so the conversation keeps every step for when the lookup succeeds. For a model that
reads no images, the images are left out before the conversation is sized, and its requests are
shortened on a copy only, so images it never gets cost the conversation no text. A failed lookup
is logged without the endpoint's answer.

## Tools and permissions

The tool set is `figcraft_mcp::tool_definitions()` — `run_command`, `batch`, `create_node`,
`set_properties`, `inspect_document`, `design_context`, `screenshot`, `export`, `undo`, and the
rest. Tool results are translated to each dialect (OpenAI: `tool` messages plus a user message for
images; Anthropic: `tool_result` blocks, images inside them).

Two permission modes, toggled in the composer:

| Mode | Canvas edits | Files, network, plugins, fonts, the share server |
|---|---|---|
| **Ask** (default) | run at once | ask: a card names the tool and why |
| **Auto** | run at once | run at once |

A denial is returned to the model as a tool error, so it can continue with what it may do. In
both modes the agent opens and saves files only inside the automation roots the app was started
with (`--automation-read-root`, `--automation-write-root`), or, without them, inside the agent
folders; it reaches only the collaboration servers allowed for agents. A path outside is refused.

Every command runs with `agent: "FigCraft Agent"`, so the app shows the agent's avatar and outline
while it works and signs the comments it makes.

## Developer Mode: reading without editing

While the window is in Developer Mode (the Inspect tab, Shift+D), the agent can be asked about the
design but changes nothing. A request sent then gets a read-only tool set (`figcraft_agent::readonly`)
and a note in its instructions saying so:

- the reading tools: `inspect_document`, `get_node`, `design_documents`, `design_context`,
  `component_mappings`, `screenshot` and the skills;
- `read_command`, which runs only reading commands: code (`inspect.code`, `inspect.componentCode`),
  properties, the comparisons (`dev.compare` since a frame was marked ready for dev or since a saved
  version, `version.compare` for the whole file), `version.list`, `inspect.assets`,
  `inspect.readyForDev`, comments, variables and styles;
- `offer_export`, which lists the assets in and under layers (the ids it names, else the selection
  then; export settings, icons as SVG, images as PNG) as a card in the conversation with an
  **Export** button. The card keeps those layers, not only the assets found, so a refresh finds an
  asset added under them later. The card shows the first few
  files, each by the whole name it will be written under with its format and size (one file: the
  name its save dialog suggests), and a header that opens to list every one.
  Nothing is written until the person clicks Export; the click writes the files the card stood
  for when it was shown (each layer, file name and setting), a save dialog for one file, a folder
  for several. It works only while the file the list came from is in front, also when the dialog
  closes (switching to another file while it is open writes nothing); a card read back from
  an earlier session can't be told from another file of the same name, so the agent is asked again.
  If the files changed since (one added under a listed frame, one gone, a new suffix or format, or
  a layer undone and made again under the same id), also while the save dialog or folder picker was
  open, nothing is written: the card shows the list as it is now, to be confirmed again. When none
  of its assets are left, the card says there is nothing to export and has no Export button.

Asking for a frame's React code shows `inspect.code`'s text whole, in a code block with Copy,
however much of it the model is sent (a tool result is clipped for the model). Asking what changed
since a saved version gets the comparison's list: the result of `dev.compare` or `version.compare`
is shown whole too, as JSON in a block with Copy, while the model sums it up.

Any other tool is refused with a message saying Developer Mode only inspects. That includes one
the model remembers from earlier in the conversation, and a call made after the person switched to
Developer Mode during a turn. A turn works in the window whose panel sends it, whichever window
has focus, and its mode is taken from that window when it is sent and goes with it: a turn sent in Developer Mode stays read-only to its end, even if the
person switches back to Design meanwhile. A turn sent in Design that continues after the window
switches to Developer Mode sends its next requests with the reading tools and the mode note.
FigCraft checks every call the agent makes, whether the
Agent tab is showing or not, against the mode of the window the turn works in (not the main
window's), and runs only reads while either holds. Each call is checked again by the window it
reaches, with that window's own mode, before anything starts, also a call that waited for a later
frame or one that runs on a worker (a save, a video export): a separate window in Developer Mode
refuses an edit or a save queued while it was in Design. A command-line agent gets
the same tool list and refusals from FigCraft's endpoint. Every resumed Codex request states the
current mode because Codex gets the system prompt only when the conversation starts. Other
command-line agents receive a reminder when the mode changes. If that turn stops or fails, the
next request states its mode even if the person has switched back. The program controls its own
tools, including its shell and file edits. The panel says it is in Developer Mode above the
composer, offers reading requests on an empty conversation, and leaves out the editing asks and the
Versions setting. Switching back to Design gives the next request the full tool set again.

## Self-review

When a turn changed the canvas and **Look at the canvas after each change** is on (Connections ›
Advanced, on by default), the agent takes one screenshot through the `screenshot` tool (a step
named *Checking the result*), hands it back with a short instruction, and the model fixes what it
sees or replies. One pass per turn, so the cost is one extra request with one image.

- API key: the loop continues with the picture; skipped when the model's **Reads images** is off.
- Command-line agent: the endpoint notes when a tool call changed the document; after the run, the
  same conversation is resumed once with the picture (`--resume` / `--session`). A failed check is
  a line in the answer, not a failed request.

## Reasoning effort

For OpenAI-compatible API-key models that support configurable effort, the composer's model chip
opens a per-model **Thinking effort** submenu listing only the levels that model supports. When the
endpoint's `/models` catalog advertises capabilities — OpenRouter (`supported_parameters` and
`reasoning.supported_efforts`), DeepSeek (`effort.supported_levels`), or OpenCode
(`capabilities.reasoning.effort`) — those entries are authoritative (and an advertised model with
no `reasoning_effort` support stays a direct item). Otherwise FigCraft falls back to model-id
heuristics: on direct OpenAI (`api.openai.com` and regional `*.api.openai.com`), `gpt-5.4+`
(`gpt-5.4`, `gpt-5.5`, etc.), `gpt-6-sol`, and `gpt-6-luna` offer only Auto and None because Chat
Completions function tools require `"none"`; Responses-API-only and Responses-only-tool models
(`gpt-6.1-terra`, `gpt-6.1+`/`gpt-6.2+` Sol, `gpt-6*` Astra, `gpt-5*-pro`, `gpt-5*-codex`,
`o1-pro`, `o3-pro`, and `*-deep-research`) stay direct model items with no effort submenu because
FigCraft sends turns to `/chat/completions`; and pre-5.4 Chat Completions models (`gpt-5.1`–`5.3`
with Auto through High; base `gpt-5`, `gpt-5-mini`, `gpt-5-nano`, `o1`, `o3`, and `o4-mini` with
Auto, Low, Medium and High) keep their supported levels. On direct DeepSeek (`api.deepseek.com`
and regional `*.api.deepseek.com`) and for DeepSeek's `effort.supported_levels` catalog entries,
choices are restricted to Auto and None when the model supports disabling thinking, and direct
model items with no effort submenu for mandatory-thinking models (`deepseek-reasoner`,
`deepseek-r1`), because DeepSeek requires replaying streamed `reasoning_content` on subsequent
assistant tool-call messages while thinking is active and FigCraft's OpenAI Chat Completions
adapter currently discards it. For those direct DeepSeek models that support disabling thinking,
tool-bearing `Auto` requests (`api.deepseek.com` / `*.api.deepseek.com`) also send
`reasoning_effort: "none"` (while tool-less requests omit it) so multi-turn agent tool calls
succeed without `reasoning_content` replay; `deepseek-reasoner`, `deepseek-r1`, and `deepseek-chat`
omit `reasoning_effort` at every effort level, including tool-bearing `Auto` requests. On
non-direct OpenAI-compatible gateways,
DeepSeek V4 / Flash omit Medium (a compatibility alias for High), offering Auto, None, Low and
High; Auto, None, Low, Medium and High apply to `gpt-5.1+`, `gpt-6-sol`, `gpt-6-luna`,
`gpt-6.1-terra`, `deepseek-v3.2`, `qwen3`, `kimi-k3`, `glm-5`, `gemini-2.5` Flash, and
OpenAI-compatible `claude-sonnet-4.6`/`claude-haiku-5*`; Auto, Low, Medium and High apply to
`o1`/`o3`/`o4-mini`, base `gpt-5`, `gpt-5.*-codex`, `gpt-6.1-sol`, `gpt-6.2-astra`, `gpt-6*-codex`,
`gpt-oss`, `gemini-2.5-pro`, `gemini-3`, `qwen3.8-max`, and OpenAI-compatible
`claude-sonnet-5.5+`/`claude-opus-5.5+`/`claude-fable-5*`/`claude-mythos-5*`; Auto, Medium and
High apply to `gpt-5.*-pro`; and Auto and High apply to `gpt-5-pro`. Picking a
level sets the model and effort together and shows `Model · Effort ▾` on the chip when non-Auto;
Connections › Advanced exposes the same choices for the active model. Models without configurable
effort (such as `gpt-4.1`, `gpt-4o`, `*-chat`, `*-coder`, `*-instruct`, `*-embed`, `*-rerank`,
`*-safeguard`, `*-search`, `*-audio`, `*-realtime`, `*-transcribe`, `*-tts`, `*-image`,
`*-deep-research`, `gpt-6*-cyber`, and earlier `claude-*`) stay direct checkable items in the model
menu and omit `reasoning_effort` on requests, even if another model previously used a non-Auto
effort. The Anthropic adapter leaves the provider's own default alone, and command-line
subscriptions (Claude Code, Codex, OpenCode) stay direct model choices until CLI effort forwarding
is enabled.

Some reasoning models (OpenAI's GPT-6 family, for one) take the agent's tools on Chat Completions
only with `reasoning_effort` set to `"none"`, and answer anything else with a 400 that says so.
When a request gets that answer, it is sent once more with `"none"`, whatever level was chosen, so
the turn runs without reasoning. Choose **None** for such a model to skip the rejected request on
every step.

## Variants

The composer's **×1 / ×2 / ×3** button makes one request build that many versions side by side: the
first exactly as asked, the others as alternatives in their own frames, 96 px apart. One worker
still does the work in one turn, so there is no concurrency to reconcile; the extra cost is the
model's own tool calls.

## Tokens and cost

The panel shows `{input} in · {output} out` after the first turn. Fill **In $/1M** and **Out $/1M**
in Connections › Advanced and it adds `≈ $… at API rates` — an estimate from the provider's own usage
numbers, not an invoice. With the prices empty, no amount is guessed.

## Stop

**Stop** interrupts the stream (or ends the command-line agent's process), denies any permission request still waiting for an answer, and
leaves the edits already made. If the agent thread ever ends unexpectedly (a panic), the panel
says so and starts a fresh worker on the next request instead of staying "working" forever.

## Chat history

Each document keeps its conversation under `<settings folder>/agent-chats/`:

| File | Holds |
|---|---|
| `<slug>.ui.json` | what the panel shows: messages, tool cards, notes (the last 200 lines) |
| `<slug>.context.json` | the model's own messages and token usage, so a request after a restart continues the conversation |

`<slug>` is a readable part of the file path (or the document's name while unsaved) plus a hash of
the whole string. New chat starts a new pair of files and keeps the old one in the history. Switching tabs switches the
conversation; a running turn keeps the one it started with, and its edits stay pinned to the
document and window it began in.

## Context

Each request carries a short `inspect.designContext` of the selection (or the page when nothing is
selected), so "make this bigger" applies to what the person is looking at. The model reads more
with the tools. Older tool output is shortened once the conversation passes 600 000 characters.

## What an answer changed

The panel keeps the document as each turn found it and as each step left it, and compares them
(`changed_layers`): a new layer counts once (not each child), an edited child counts without the
frame that only holds it, pages and library copies are left out.

- Each step in the opened *N steps* list has **Show N layers**: it selects them (on the page of the
  first) and zooms to them.
- After an answer that changed the canvas, a line says *Changed N layers* with **Show** and
  **Undo**. Undo walks back every undo step the answer made at once, and is offered only for the
  last answer, made in this run of the app, on the document in front, while nothing else changed
  since (otherwise its hint points to Edit › Undo). After it, **Redo** brings the changes back on
  the same terms. Neither works in Developer Mode.

## The seams: every line this module adds to upstream files

| File | Change |
|---|---|
| `Cargo.toml` | `figcraft-agent` workspace member and `ureq` |
| `crates/agent/**` | new crate (ours entirely) |
| `crates/ui-egui/Cargo.toml` | depends on `figcraft-agent` |
| `crates/ui-egui/src/lib.rs` | `pub mod chat;` and `FigApp.chat` |
| `crates/ui-egui/src/state.rs` | `LeftTab::Agent` |
| `crates/ui-egui/src/app.rs` | initialise `chat`; read `agents.json` on the first frame and open on the Agent tab; ⌘⇧M (`chat::shortcut`); the panel's accessible name for the tab |
| `crates/ui-egui/src/panels/layers.rs` | the Agent tab in the rail, remembering it, and the tab's arm in `left_panel` |
| `crates/ui-egui/locales/en.toml` | the panel's English strings (English only, as feature PRs do) |
| `crates/ui-egui/src/control.rs` | drain bridge calls, pump replies (two call sites); `ui.set {leftTab: "agent"}` |
| `crates/ui-egui/src/menus.rs` | the canvas context menu's Agent entries (one call, for a selection) |
| `crates/ui-egui/src/services.rs` | `agent_config_path` (defaulted method, no breakage) |
| `apps/figcraft/src/services.rs` | the desktop path for `agents.json` |
| `xtask/src/layers.rs` | table entry and two same-layer pairs |

Everything else lives in files upstream does not touch. Keep the table above current: it is the
checklist for a `git rebase`.

## Browser build

The Agent tab is not in the browser build's rail (an `Agent` left tab falls back to File there);
no keys are stored in a page. Provider calls from the browser would also face CORS, so the browser build is out of scope
for now.

## Adding a provider dialect

Implement a module beside `openai.rs` / `anthropic.rs`:

1. `payload(...)` — the request body from `system`, `messages`, `tools`.
2. `stream(...)` — send it, read SSE with `sse::Sse`, call `on_text` per delta, return a `Step`
   (text, `Invocation`s, stop reason, usage).
3. Translate `neutral::Block` both ways; do not leak the dialect into `session.rs`.
4. Add a case to `ApiKind` and to `Agent::stream`.

Tests are fixture-based: no network in CI.
