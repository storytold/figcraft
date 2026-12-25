# Hosting FigCraft for the web

`figcraft-web-<version>.zip` (from the GitHub release, or `packaging/web/package.sh`) holds a
static site in `figcraft-web-<version>/`:

| File | What it is |
|---|---|
| `index.html` | The page. It loads everything through relative URLs. |
| `figcraft-web-<hash>.js` | wasm-bindgen glue (generated, ES module) |
| `figcraft-web-<hash>_bg.wasm.bin` | Gzip-compressed WebAssembly, with its own content hash |
| `_headers`, `.htaccess` | Sample header rules for Netlify/Cloudflare Pages and Apache |

Upload the folder's contents to a static file server. The packaged page uses the browser's
`DecompressionStream` to feed the module to the wasm-bindgen glue generated from the Rust app
(`apps/figcraft-web`). No server-side code or special compression configuration is needed.

The editor runs entirely on the visitor's device. The web build starts with one new document;
there is no desktop TCP control server, and native file dialogs aren't wired up yet. A browser
with WebGPU or WebGL2 and WebAssembly SIMD is required (any current browser; Safari 16.4 or later).

## File and image formats

Sketch import and Penpot import/export require the desktop app. To use those documents in the
browser, open them on desktop and save as `.figcraft`. Browser conversion requests report this
requirement instead of producing an incomplete document. Native `.figcraft`, `.fig`, SVG and PDF
support is retained.

The browser package keeps PNG, JPEG, WebP, GIF and the common bitmap codecs. Less-common
formats (TIFF, OpenEXR, JPEG 2000, JPEG-LS, DDS, DICOM, DPX/Cineon, FITS, IFF, Netpbm, TGA and XPM)
require the desktop app. Convert those images to PNG, JPEG or WebP before importing them in the
browser. Existing native documents keep their original image bytes and stored dimensions when saved in the browser;
images in these omitted formats require the desktop app to display. Desktop format support is
unchanged.

## Fonts

The web build draws text with the fonts it was built with. In browsers with Local Font Access
(Chromium: Chrome, Edge, Opera), the font menu's "Use fonts installed on this computer…" adds the
computer's fonts after the browser asks for permission; each is read only when text uses it.

## Live sessions

The web build can join a live session hosted by the desktop app (File ▸ Join live session…, then
paste the invite link), join files on a `figcraft-server`, and publish files to one (Share ▸ Online with
the server in Preferences, or Share ▸ Publish to server…); it can't host a session itself. Desktop-hosted sessions use plain `ws://`, which
browsers block from a page served over `https://` except to the same computer. To join sessions on
other machines, serve the site over `http://` on a trusted network (or use the desktop app);
`wss://` comes with the standalone server.

A site served beside its own `figcraft-server` can name it in `index.html`:
`<meta name="figcraft-server" content="wss://figcraft.example.com/">` (a `ws://` or `wss://`
address without a query). The page then uses it as the server for online sharing, join codes and
the server's team list (Home ▸ Online), without anyone setting it in Preferences.

Add `<meta name="figcraft-workspace" content="on">` beside it to make the page a workspace on that
server: it opens on Home ▸ Online instead of a blank file, and every file made or opened in it
(a new design, a file from the computer, one kept from a stopped page) is published to the server
once, by itself, as File ▸ Publish to server… does. Pair it with the server's `team_publish = true`
([A workspace for the team](../../docs/server.md#a-workspace-for-the-team)): each new design is
then on the team list for everyone at once and every edit is kept there, with no link to keep.
A file opened from the server is never published again as a copy. If the server refuses (it has no
`team_publish`), the file stays in the page unsaved and the notifications say why. Host mode and
`#present=` pages ignore it.

## Sizes

On a local 0.21.0 build, the 28.5 MiB module compressed to 14 MiB. Cloudflare Pages and
Workers static assets cap each file at **25 MiB** (26,214,400 bytes). The packaging script
checks every file in the staged site against this limit. Deploy the contents of the ZIP.
The intermediate `dist/web` directory holds Trunk's uncompressed development site.

## Any path works

All URLs in `index.html` are relative (`public_url = "./"` in `apps/figcraft-web/Trunk.toml`),
so the site works at a domain root (`https://example.com/`), under a prefix
(`https://example.com/tools/figcraft/`) and from a CDN bucket. The asset names carry a content
hash, so they can be cached forever. Only `index.html` needs revalidation.

## Required server settings

- **MIME type:** serve `.wasm.bin` as `application/octet-stream` and `.js` as `text/javascript`.
- **Compression:** serve the `.bin` file unchanged, without adding a `Content-Encoding: gzip`
  header. The browser page checks the compressed bytes and decompresses them itself.
  Server compression works as usual for `.js` and `.html`.
- **Caching:** `Cache-Control: public, max-age=31536000, immutable` on the hashed `.wasm.bin` and
  `.js` files, and `no-cache` on `index.html`.
- **HTTPS:** WebGPU (and the clipboard) only work in a secure context, which means `https://`
  or `http://localhost`. Over plain HTTP elsewhere, the app falls back to WebGL2.
- **No special isolation headers:** FigCraft doesn't use `SharedArrayBuffer`, so it doesn't
  need `Cross-Origin-Opener-Policy` or `Cross-Origin-Embedder-Policy`. If your site already sends
  COEP `require-corp`, also send `Cross-Origin-Resource-Policy: same-origin` (or `cross-origin`
  when the files live on a CDN) on the app's files.

nginx example:

```nginx
location /figcraft/ {
    types { application/octet-stream bin; text/javascript js; text/html html; }
    gzip on;
    gzip_types text/javascript;
    location ~* \.(wasm\.bin|js)$ { add_header Cache-Control "public, max-age=31536000, immutable"; }
    location ~* index\.html$ { add_header Cache-Control "no-cache"; }
}
```

Local test: `python3 -m http.server 8767` inside the folder, then open http://localhost:8767/.

## Presenting a prototype from a link

Put `.figcraft` files next to the web build (or anywhere on the same site) and link to
`index.html#present=<file>&start=<frame>`: the page downloads that file, opens it and presents its
prototype full-window, with no editor behind it. A static folder of the web build and its files is
then a set of prototype links.

- `present` is the file's path, relative to the page (`protos/App.figcraft`) or absolute on the
  same site (`/protos/App.figcraft`); escape a `&` in it as `%26`. Only a file on the page's own
  site, over HTTP(S), is fetched; the page's cookies go with the request, as for the page itself,
  and a redirect to another site is refused.
- `start` (optional) is the id of the frame to start at, as Cmd/Ctrl+L in the presenter gives it
  (`figcraft://present/<id>`); without it, or when the file has no such frame (the user is told),
  the prototype starts at the first flow of the page the file opens on, else its first frame.
- The presenter is view only: no Close (Escape and Cmd/Ctrl+W do nothing), no comments, no device
  or responsive choice. Scale, hotspot hints, Inspect, restart and stepping between frames stay.
  Nothing is saved.
- When the file can't be fetched or opened, or has nothing to present, the page says why.
- The fragment isn't sent to the web host, but the address bar and history keep it. In host mode
  (`?host=parent`, `data-host="page"`) the entry is ignored: the host sends the files.

## Showing a shared file read-only (`embed`)

The page at `embed` beside `index.html` (`https://example.com/app/embed`, served as
`index.html`) with `#join=<view link, escaped>` joins the file behind that view link at once and
shows its canvas with no tabs, toolbar or panels; with `#play&join=…` (or `#play=<frame>&join=…`)
it plays the file's prototype. Any link but a view link is left at once. This is what the embed
codes of a `figcraft-server` point at, so serve the editor at that path too, and let other sites
frame that path only: send `Content-Security-Policy: frame-ancestors 'self'` (and
`X-Frame-Options: SAMEORIGIN`) for every other page. See
[`docs/server.md`](../../docs/server.md#embedding-a-file-in-another-page) and the Caddy example in
`packaging/server/Caddyfile`. The path alone makes the page an embed: it never connects to a host
page, opens the workspace or the editor, or reopens the files a page of this site kept in the
browser, and without a valid `#join=` it only says that the address names no file. The canvas
only pans and zooms: no context menu, shortcuts or menus.

## Embedding in a page (iframe)

```html
<iframe
  src="https://example.com/figcraft/"
  title="FigCraft interface design tool"
  style="width: 100%; height: 720px; border: 0;"
  allow="fullscreen; clipboard-read; clipboard-write"
  allowfullscreen>
</iframe>
```

- The app fills the iframe and follows its size, so size the iframe and not the app.
- Keyboard shortcuts go to the iframe after the user clicks into it, as with any embedded app.
- **Sandboxed iframes** need at least `sandbox="allow-scripts allow-same-origin allow-popups"`
  (`allow-popups` lets Help links open in a new tab).
- Don't send `X-Frame-Options: DENY` or a `frame-ancestors` CSP that excludes the embedding page.

## Host mode (`?host=parent`, or the page's own document)

A page can embed FigCraft so that it hands files over instead of downloading them and reports
unsaved changes. Two opt-in transports carry the same messages:

- **`?host=parent`** on the iframe's URL (`https://example.com/figcraft/?host=parent`): a
  **same-origin** framing page talks to the app over `postMessage`. Opened outside an iframe, the
  URL gives the normal app with downloads; with a parent on another origin there is no host mode
  either (messages to another origin are dropped silently, so saves would be lost while the
  document looked saved).
- **`data-host="page"`** (the exact value `page`) on the canvas: a page that loads the module into
  its own document gets the same behaviour over DOM `CustomEvent`s on the canvas, with no iframe
  (see below).

| Message | Direction | Fields |
|---|---|---|
| `figcraft:ready` | app → page | `version`, `appVersion`: the app is running and listening; send a file now |
| `figcraft:open` | page → app | `name`, `bytes` (an `ArrayBuffer` or `Uint8Array`): open like File › Open (a payload over the browser open limit of 512 MB is refused; anything malformed is ignored) |
| `figcraft:save` | app → page | `name`, `saveAs`, `bytes` (a transferred `ArrayBuffer`), and `id` for a document save to a page that confirms saves (below): every file the app would otherwise download. The page stores it and reports failures itself. `saveAs` says whether the file becomes the document's file: `false` after Save of the file the page sent, by the document it opened as, under its own name; `true` for File ▸ Save as… (Ctrl/Cmd+Shift+S), even when the suggested name matches the current file, or a Save of a document file (`.figcraft`, `.json`) the page does not yet own for that tab, after which the next Save carries that name with `false`; `false` for copies and exports that don't become the document (rendered images, SVG, PDF, `.fig` copies, the variables exports) |
| `figcraft:saved` | page → app | `id`: the page stored the `figcraft:save` that carried this `id` (only with confirmed saves) |
| `figcraft:dirty` | app → page | `dirty`: unsaved changes appeared or went away |
| `figcraft:failed` | app → page | `error`, and `id` for a save the page didn't confirm in time: the app couldn't start (no WebGPU or WebGL2, for example), or that save counts as not stored |
| `figcraft:publish` | page → app | `name` (optional): publish the open file to the server the page names in `<meta name="figcraft-server">` (below) |
| `figcraft:published` | app → page | `file`, `name`, `edit`, `view` once the server has the file (its id, its name there, and the links to edit and to view it), or `error` |

Files reach the page through the app's download service, the path this web build saves by: Save As
(and a Save of a document with no file yet), the `.fig` copy, the export panel and its dialog,
Export frames as PDF, plugin output and the variables export (Variables panel ▸ Export…). In host
mode each arrives as `figcraft:save` instead of a download. Only the document the page's file
opened as (or the one a Save As handed over) is saved under that file's name: a new file, or another
document opened since, saves as a Save As under its own name. Even when that name is the page's
file's name, it goes out as `saveAs: true`, a new file, never as a Save of the page's file.
With `control` on as well (`window.figcraft`, see `docs/control-protocol.md`), a script's
`figcraft.execute("file.save")` with no `path` saves a document the page opened as the user's Save
does: `figcraft:save` under the page's file name, answered with the save's `name` and `saved`
(`pending: true` while a confirmed save waits for the page), or an error when it wasn't handed over.
Parameters `file.save` doesn't take are refused before anything is handed over.

In host mode the app starts with no document (the home screen), so the page sends the file to edit
and guards leaving the page while changes are unsaved. `&author=` on the URL names the user for
comments and board notes.

### Confirmed saves

By default a file counts as saved as soon as the app posts it, so a page that fails to store it
must say so itself. A page that wants the app to wait opts in with `&save=managed` on the URL (or
`data-save="managed"` on the canvas in same-document mode). Then:

- Each Save and Save As of the document carries an `id` (`save-1`, `save-2`, …, never reused on a
  page). The document keeps its unsaved changes (`figcraft:dirty` stays `true`) until the page
  answers `figcraft:saved` with that `id`. Edits made while the save was on its way stay unsaved
  after the answer: the document is saved as of the file the page stored.
- A Save As (`saveAs: true`) becomes the document's file only once confirmed. If it fails, Save
  still targets the previous file, or requests a new file if the document had none.
- One save waits at a time. A newer save replaces it, and a `figcraft:saved` for any other `id` (an
  older save, a repeat) is ignored. A `figcraft:open` forgets the save still waiting: the user is told it wasn't saved, and the document it was for keeps its unsaved changes.
- A save the page doesn't confirm within 30 seconds counts as not stored: the user is told, and the
  page gets `figcraft:failed` with that `id`.
- Copies and exports (images, SVG, PDF, `.fig` copies, the variables exports) carry no `id` and
  `saveAs: false`, and count as delivered once posted, as before.

There is no message yet for a page to refuse a save with a reason; until the shared contract has
one, a page that can't store a file leaves it unconfirmed and the save fails at the timeout.

### Publishing to the page's server

A page served beside its own `figcraft-server` (named in `<meta name="figcraft-server">`, see Live
sessions) can ask for the open file to be put on that server, so the team finds it there: send
`figcraft:open`, then `figcraft:publish` (`{ name }`, or `{}` for the file's own name); a publish
sent while that file is still opening waits for it.

- The app opens File ▸ Publish to server… for the file in front, addressed to the page's server
  and with that name. **The user still presses Publish**: the page can't publish without them, as
  in the app. The dialog asks the server whether it is open to the public and shows its terms; a
  server that needs its key takes it only when the user types it into the address.
- The page gets `figcraft:published` with `file`, `name`, `edit` and `view` once the server has the
  file. A file put on an open server without the key also shows the user its owner token, once,
  as the dialog always does; the page never gets the token.
- Otherwise it gets `{ error }`, and nothing was published to its server: `"cancelled"` when the
  user closed the dialog (or switched files) without publishing; the reason when the page names no
  server, no file is open, another `figcraft:publish` still waits, the publish failed, or the
  user changed the address to another server (that file's links aren't sent to the page).
- Only the server in the page's meta tag is ever used: a server or URL in the message is ignored.

### Same-document host mode

The host application loads the wasm-bindgen module itself and gives FigCraft one of its own
canvases, so there is no iframe and no `?host=parent`. It opts in with `data-host="page"` on that
canvas — the exact value `page` — and the canvas keeps the id the app looks up
(`id="figcraft_canvas"`):

```html
<canvas id="figcraft_canvas" data-host="page" style="width: 100%; height: 720px; display: block;"></canvas>
```

The page and the app then talk with DOM `CustomEvent`s on the canvas instead of `postMessage`. The
app dispatches the same messages it would post to a parent — `figcraft:ready`, `figcraft:save`,
`figcraft:dirty`, `figcraft:failed`, `figcraft:published` — with the message fields (without the
type) as the event's `detail`, and it opens a document when the page dispatches a `figcraft:open`
event with `detail: { name, bytes }` (and offers to publish it on `figcraft:publish` with
`detail: { name }`). Events do not bubble, so listen on the canvas itself (two editors on
one page can't hear each other).

Use the two distinct hashed filenames and the module integrity value from the packaged
`index.html`. Add the listeners before `init`: the app announces itself with `figcraft:ready` while `init` is
still running, and a file sent in reply would otherwise be missed.

```js
import init from "./figcraft-web-<hash>.js"; // the wasm-bindgen glue shipped with the app

const canvas = document.getElementById("figcraft_canvas");

canvas.addEventListener("figcraft:ready", async () => {
  // The app is listening; hand it a document now, if you have one.
  const bytes = await documentBytes(); // an ArrayBuffer or Uint8Array
  canvas.dispatchEvent(new CustomEvent("figcraft:open", {
    detail: { name: "Poster.figcraft", bytes },
  }));
});

// Every file FigCraft would otherwise download arrives here.
canvas.addEventListener("figcraft:save", (event) => {
  const { name, saveAs, bytes } = event.detail; // bytes is an ArrayBuffer
  // Store the file under `name`; `saveAs` says whether it becomes the document's file.
  // Report your own errors.
  storeFile(name, bytes, saveAs);
});
canvas.addEventListener("figcraft:dirty", (event) => {
  unsaved = event.detail.dirty; // warn before leaving, as you like
});
canvas.addEventListener("figcraft:failed", (event) => {
  showError(event.detail.error); // the app couldn't start
});

const packed = await fetch("./figcraft-web-<module-hash>_bg.wasm.bin", { integrity: "sha384-<digest>" });
const stream = packed.body.pipeThrough(new DecompressionStream("gzip"));
await init({ module_or_path: new Response(stream, { headers: { "Content-Type": "application/wasm" } }) });
```

- Saves are not downloads in this mode: the `bytes` in `figcraft:save` hold the file, and the host
  decides where it goes.
- `?author=` on the page's URL still names the user for comments and board notes.
- An unframed page that uses `?host=parent` keeps the normal app with downloads.
  `data-host="page"` turns this mode on only when `?host=parent` is absent: if `?host=parent` is
  present it takes precedence, so a same-origin framed page uses the parent bridge, while an
  unframed or cross-origin page gets no bridge and keeps normal downloads.

The messages and both transports are the shared contract of [`craft-web-host`](https://github.com/storytold/craft-libs/tree/main/crates/web-host) (storytold/craft-libs#420), the same for every Craft app: its README lists every message, including `saved`, with the compatibility notes. In `figcraft:ready`, `version` is the contract's (`"1"`) and `appVersion` is this app's release. FigCraft reads bytes, so a host sends `bytes`, not a `File`. `figcraft:publish` and `figcraft:published` are FigCraft's own (the contract has no message for a server): they travel the same way, with the same checks.

### Trust and limits

- **Who is trusted.** In page host mode the page and FigCraft share one document, so any script on the page can drive the app: open files in it, receive what it saves and offer to publish the open file to the page's server (the user still confirms). Use this mode only for a page you control. The iframe mode (`?host=parent`) answers only the parent window, on the page's own origin.
- **Files from the host are untrusted input.** An opened file goes through the same reading as one picked with File ▸ Open or dropped on the window, with the same format limits; before it is copied into the app's memory, its size is checked against the host open limit (512 MB) and a larger file is refused, and a name is cut to 255 characters.
- **The event and message names are the interface.** `figcraft:ready`, `figcraft:open`, `figcraft:save`, `figcraft:saved`, `figcraft:dirty`, `figcraft:failed`, `figcraft:publish` and `figcraft:published`, and the fields they carry (the same as the `?host=parent` messages), stay stable; changing one is a breaking change.

## A page's own document (`data-document-key`)

A page can be for one document that the browser keeps: it opens in place of the home screen and is
saved as it changes, with no server and no host page. The page serves its own copy of `index.html`
and names the document on the canvas:

```html
<canvas id="figcraft_canvas" data-document-key="user-17/design-42" data-document-name="Poster"></canvas>
```

| Attribute | Meaning |
|---|---|
| `data-document-key` | The key the document is kept under: 1 to 1024 bytes, no control characters. Opaque to FigCraft. An unusable key opens nothing. Without the attribute the page is the normal app |
| `data-document-name` | The document's name, trimmed and cut to 255 characters; `Untitled` when missing. The page's name wins on every load, so File ▸ Rename is unavailable for this document |

**Keys.** Everyone who uses the same browser profile on the same origin (the same scheme, host and port)
shares its storage. Put the user in the key (`<user>/<document>`), or the next person to sign in there
gets the last one's document. The key keeps documents apart; it doesn't protect them: any script of
the origin can read the database.

**What is stored.** An IndexedDB database `figcraft-documents` with one object store, `documents`
(out-of-line keys, no indexes). The value under a key:

| Field | Type | |
|---|---|---|
| `name` | string | the document's name at the last save |
| `updatedMs` | number | when it was last saved (`Date.now()`) |
| `bytes` | `ArrayBuffer` | the whole document as a `.figcraft` file |
| `id` | string | the document's own id, random, made with its first record; missing in one another page wrote without it |
| `revision` | number | how many times it was saved; missing counts as 0 |

A page of the same origin can list the store, delete a record, or put one there; a page of another
scheme, host or port (a subdomain, for one) has a database of its own. Whatever writes a record over
another must keep its `id` and count `revision` up by one from it, in the same transaction. A record
put where there is none needs a new random `id` (`crypto.randomUUID()`), never one used before: a tab
still open on a deleted document takes a record with the same `id` and `revision` for its own and
saves over it. Open the database
without a version number: FigCraft raises it when it has to add the object store, and closes its
connection when another page asks for an upgrade. Do the same in your page (`db.onversionchange = () =>
db.close()`): until every connection is closed FigCraft can't add the store, and the document doesn't
open.

**Saving.** A change is saved a second after the last one, and at least every 10 seconds while changes keep coming.
The tab strip shows Saved, Saving… or why a save failed; a failed one is tried again until it works.
Closing the page with changes that aren't stored yet hands them to the browser and asks first. The
browser may still drop them when the user leaves at that question. Documents over 512 MB are
neither opened nor saved, and one with more images, versions or branches than FigCraft reads from one
file isn't saved. A kept document that can't be opened, or not in full, stays as it is; the
page says why and, when it could read the file, offers it as a download. The browser can clear an origin's storage: ask for
`navigator.storage.persist()` in the page if that matters.

**Two tabs.** A save only replaces the `id` and `revision` its tab last loaded or saved. When another tab saved or
deleted the document in between, the later tab stops saving, keeps its work open and asks:
download a copy, or load the stored version (offered only when there is one). The stored version opens
in place of the tab's own, which goes only once the other is open.

**Other files.** The document's tab can't be closed. Other files opened in the same window are not
kept: they show no save state, and closing the page asks while they have unsaved changes.

**When FigCraft stops on an internal error.** Files with unsaved changes go to local storage
(`figcraft.recovery:<key>`) as far as it has room, behind those of another tab that stopped. The next
page of the same document opens them again, unsaved. The document itself is among them until its last
changes are stored, and stays there when they can't be: another tab changed it, for one. The page says
what comes back, and says to keep it open while changes are only on their way to the database.

**Which mode wins.** `embed` pages ignore `data-document-key`. On every other page it comes before
`data-host`, `?host=parent`, the workspace meta tag, `#present=` and `#join=`, which are then ignored.

A screen reader is told when saving fails and when it works again, through a `role="status"`
element FigCraft adds to the page.

## Renderer selection and fallback flags

FigCraft renders with wgpu. It uses **WebGPU** when the browser has it and falls back to
**WebGL2** on its own. A URL query flag overrides this, and it works on the iframe `src` too:

| Flag | Effect |
|---|---|
| *(none)* | WebGPU if available, otherwise WebGL2 |
| `?webgl` | Force the WebGL2 backend (useful when a WebGPU driver misbehaves, and in headless browsers) |

For example: `<iframe src="https://example.com/figcraft/?webgl" ...>`.

A browser with neither WebGPU nor WebGL2 gets a message in place of the app.

## Smoke test (headless Chrome)

Headless Chrome exposes `navigator.gpu` but its adapter request returns nothing, so force WebGL2
on SwiftShader:

```sh
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new \
  --use-angle=swiftshader --enable-unsafe-swiftshader --window-size=1440,900 \
  --timeout=30000 --screenshot=figcraft-web.png "http://127.0.0.1:8767/?webgl"
```

## Tests in a browser

The code only the browser build has (the document database, a page's own document from open to stop)
is tested in a real browser with [`wasm-bindgen-test`](https://crates.io/crates/wasm-bindgen-test). The
runner's version must be `wasm-bindgen`'s in `Cargo.lock`, and ChromeDriver's must be Chrome's:

```sh
cargo install wasm-bindgen-cli --version 0.2.129
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner CHROMEDRIVER=/path/to/chromedriver
cargo test -p figcraft-web --target wasm32-unknown-unknown
```

A Chrome that isn't in the usual place, or needs flags (`--no-sandbox` as root), is named in a file
`WASM_BINDGEN_TEST_WEBDRIVER_JSON` points at:
`{"goog:chromeOptions": {"binary": "/path/to/chrome", "args": ["--headless", "--no-sandbox"]}}`.
`NO_HEADLESS=1` serves the tests for any browser to open instead. The other tests of the crate run
natively, with `cargo test -p figcraft-web`.
