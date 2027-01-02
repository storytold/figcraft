# Real-time collaboration protocol (draft)

Status: milestone M9. **Step 1 (the core, no networking) is implemented** in `crates/collab`:
identifiers, the object/property model, change sets, ordering and validation, client
reconciliation, derived data and the message encoding. **Step 2 is implemented** in
`crates/collab-net` and the engine: the WebSocket transport, the session host the desktop app
embeds, invite links, document sync end to end (several apps edit one file), live cursors,
selections, avatars and follow. **Step 3 is implemented**: per-user undo and redo, rejection
handling and offline queueing with reconnect (`crates/collab`, wired into the engine's live
session and the transport). **Step 4 is implemented**: the browser build joins sessions a desktop
app hosts and publishes files to a server, and `figcraft://` invite links open the app's Join dialog. Styles, variables, collections,
modes and comments created in a session take ids from their creator's id space, and others' text
carets, cursor chat and spotlights show live (see Presence). **Step 5 is implemented**: the
standalone `figcraft-server` (`apps/figcraft-server`, running it: [`server.md`](server.md)) keeps
many files with persistence and compaction, and share links that let people edit or only view;
the app publishes to it, and a file's team library lives there for other files to use. Files are
shared with **join codes** (see *Sharing with a join code*): online through a server that names
its links with short codes, or on the local network with a code that carries the host's address.
A file put on a server stays its owner's: the app records it with its owner token and lists
**your online files** (see *Your online files*), which open again as their owner. Sessions
are per document: an app hosts, joins and publishes several files at once (see Hosting and
joining). The rest is the plan the next implementation PRs follow and update;
sections say what is built.

Goal: several people edit the same `.figcraft` file at the same time and see each other's edits,
cursors and selections live, on the desktop app and in the browser, without a central cloud
service being required.

## Design in one paragraph

Clients talk to a **session server** over **WebSockets** using small **binary messages**. The
server is the single authority for ordering: it assigns every accepted change a sequence number and
rebroadcasts it. The document syncs as **state, not operations**: each change says "property P of
object O is now V" (plus create, delete and move), and conflicting writes to the same property
resolve **last-writer-wins in server order**. Clients apply their own edits immediately
(optimistically) and reconcile when the server echoes or overrides them. Cursors, selections and
viewports are **ephemeral presence** messages that are never stored. The desktop app can **host a
session itself** (LAN or a forwarded port), so no public server is needed to start; the same
server code also builds as a standalone `figcraft-server` binary for self-hosting.

## Why this shape

Public engineering write-ups about multiplayer design tools converge on the same choices, and they
fit FigCraft's architecture:

- **WebSockets**: one long-lived, bidirectional, ordered connection; works natively (tungstenite)
  and in the browser build (the browser's WebSocket API through `web-sys`), passes through proxies
  and TLS (`wss://`) like ordinary HTTPS. Plain HTTP polling adds latency and overhead; WebRTC
  peer-to-peer complicates NAT traversal and gives up a single ordering authority.
- **A central authority instead of OT or a full CRDT**: a design document is a tree of objects with
  properties, not a text buffer. Operational transformation is complex and fragile for that shape;
  general CRDTs carry metadata and tombstones we don't need when a server orders everything. With
  per-property last-writer-wins plus a few tree rules (below), every client converges to the
  server's state, and the server can reject invalid changes (cycles, edits to deleted objects).
- **State-based changes instead of replaying commands**: FigCraft's commands are deterministic
  locally, but replaying them on other clients would require identical documents, fonts and
  floating point everywhere. Instead a command runs once, on the client that issued it, and the
  resulting document difference is what gets sent. FigCraft's document is a persistent map of
  `Arc<Node>` with dirty tracking, so computing the exact changed nodes and properties after a
  command is cheap.
- **Binary encoding**: cursor traffic is frequent and documents are large; a compact, schema-based
  binary format keeps messages small and fast to decode. JSON stays available for debugging and
  for agents (the same messages have a JSON form).

## Identifiers

*Built.*

- **Client id**: a 32-bit id the server assigns to each connection on join. The server starts
  above every client id space already used by node ids in the file, so ids from earlier sessions
  are never handed out again. The counter is part of the session state a server saves
  (`Server::state` / `Server::restore`), so a restarted server doesn't hand ids out twice either;
  a client that reconnects keeps its id.
- **Node ids** are unique across clients without coordination: with a client id set
  (`Document::set_client_id`), `Document::alloc_id` returns `client_id << 32 | counter`,
  continuing after the highest id of that space already in the document. Ids in existing files
  stay valid (they occupy client id 0), and a document without a client id allocates exactly as
  before. The counter is saved as the file's `next_id`; the client id is never saved, and neither
  is part of document equality.
- An id is never *allocated* twice. A deleted node can come back with its id only by being
  created again whole (what undo does): the server accepts creating an id that doesn't exist only
  if it was deleted before or lies in the sender's own id space.
- **Document-level ids** (`figcraft_doc::ids`): styles, variables, variable collections, modes
  and comment threads created during a session take a number from the same allocator as node ids
  (`client_id << 32 | counter`, never handed out twice): `S:<n>`, `VariableID:<n>`,
  `VariableCollectionId:<n>`, `<collection>/mode<n>` and comment id `n`. So two people creating a
  style (or a variable, a comment…) at the same moment get different ids and both survive; before,
  both got the next free number and the later write replaced the earlier object. Outside a session
  ids are made exactly as before (`S:<k>` with the first free `k`, one above the highest for
  variables, collections and comments, the first free `mode<k>`), so existing files and single-user
  editing are unchanged. The number's high 32 bits are its id space; ids from before (small
  numbers) and ids of other forms (library copies `library:key`, files placed into the document)
  are in space 0. Server client ids start above every space used by any of these, not only by
  layers.
- The server refuses a batch that creates a document-level entry (by `Put` or by replacing a whole
  list) whose id lies in the space of another client this session gave an id to, unless the entry
  was removed earlier in the session (undo puts entries back, whoever made them). Ids in space 0 or
  in spaces this session never handed out (earlier sessions, other files) are accepted: they can't
  collide with what a connected client makes, because a client's numbers continue above every id of
  its space already in the document. Removed entries are part of the saved session state
  (`SessionState::removed`).
- **Branches** of a file in a live session sync across everyone when both sides announce the
  `branches` capability in `Hello::client_version` (older clients never receive branch messages, and
  clients connected to an older server keep branches local to their author). Right after `Welcome`,
  the server sends `ServerMsg::Branches(Vec<SharedBranch>)` with each branch encoded as diffs from
  the current main state (`base_diff` to base, `head_diff` to head; at most `MAX_SHARED_BRANCHES`,
  64). Editors send `ClientMsg::Branch(BranchReq)` (`Create`, `Edit`, `UpdateFromMain`, `SetState`
  for `Merged`/`Archived`) and peers receive `ServerMsg::Branch(BranchEvent)`. The server refuses
  branch mutations from view or comment links, stamps `client` from the authenticated sender, checks
  node/entry id spaces, geometry, and image entries on every branch change, and persists branches in
  `SessionState::branches` and the server journal (`Journal::BranchCreate` / `BranchEdit` /
  `BranchUpdateFromMain` / `BranchState`; `figcraft-server` falls back to decoding pre-branch
  snapshots without `branches`). Each editor allocates new branch ids in their own client space,
  2^24 above every id made there on the main file and its branches. When any editor merges a shared
  branch, the merge goes out as one ordinary batch on main (the server accepts node and entry ids
  that already belong to a kept shared branch), and peers with that branch tab open have it closed.
  Merging an offline or earlier-session branch whose new layers, styles, variables or comments lie
  in another id space is still refused by the app before anything is sent (see
  `crates/engine/src/sharing/branches.rs` and `crates/engine/src/sharing/live/branches.rs`).
- **A shared branch's version history** (versions saved by hand or autosaved on its tab, and its
  own entries for its creation and updates from main) syncs too when the client also announces
  `branch-versions` (and its server answers): after `ServerMsg::Branches` the server sends
  `ServerMsg::BranchVersion(BranchVersionEvent::Ready)`, then each branch's whole history, oldest
  first, in as many `History` messages as the message size limit takes (the last one `done`). Each
  `SharedVersion` carries its `diff` from the branch's base as the server holds it, and `History`
  names that base's revision (`base_rev`: the `rev` of the branch's last update from main). Clients
  keep that base apart from their own unconfirmed update from main. Editors send
  `ClientMsg::BranchVersion(BranchVersionReq)` (`Save` naming its `base_rev`, `Rename`, `Delete`)
  and everyone that reads histories, the sender too, gets `Saved` / `Renamed` / `Deleted`; clients
  put their histories in the order the server accepted them, with versions still on their way
  after. A `Save` made from an older base comes back as `Rejected` with `retry`, after the update
  from main that moved the base, and the sender makes it again from the new base. Other refusals
  (view or comment link, unknown branch or version, a full history of `MAX_SHARED_VERSIONS`, 100,
  a version that would bring in ids from another client's space or not fit in a message of its
  own) come back as `Rejected` to the sender only, whose version then stays on their computer. A
  `Rename` whose name or description would make the version too large, and an update from main
  that would make one too large, are refused the same way: saves, renames, updates from main and
  the batching of `History` all measure a version's encoded size against one room, so a history
  is always sent whole. A version that no longer fits anyway (the server restarted with a lower
  limit) is still sent, with an empty diff, no description and its name cut short to fit, and
  listed in `History`'s `withheld`; clients that hold it keep their own copy, name and
  description included, and none treats it as deleted. Histories persist in `SessionState::branch_versions` and the
  journal (`Journal::BranchVersionSave` / `BranchVersionRename` / `BranchVersionDelete`;
  `figcraft-server` falls back to decoding snapshots saved without them). A branch edit may bring
  back layers and entries that one of the branch's versions holds (restoring it). Versions saved,
  renamed or deleted while disconnected go out after the next welcome; a branch tab's version ids
  end in its client id, so two people's versions never share one. Older clients, and clients of
  older servers, keep a branch's history on their own computer (see
  `crates/engine/src/sharing/live/branch_versions.rs`).
- Objects inside an entry are not separate objects: modes are part of their collection, a
  variable's values per mode part of the variable and replies part of their comment thread. Two
  people adding a mode to the same collection, editing different modes of one variable, or replying
  to the same thread at the same moment still resolve last-writer-wins on the whole entry (mode ids
  no longer collide, so nothing is mixed up; one of the two additions is lost).

## The document as objects and properties

*Built* (`figcraft_collab::{Change, Prop, DocProp, Entry, Replica}`).

Every synced thing is an **object** with an id, a type and a set of **properties**:

- Nodes: every field of `Node` that is saved in the file is a property (name, geometry, fills,
  strokes, effects, auto layout, text content and runs, component data, bindings, prototype
  interactions…). Large or list-valued fields (fills, text runs, vector networks) are a single
  property each: replaced whole, last writer wins.
  A client that preserves vector edge strokes announces `segment-strokes` in
  `Hello::client_version`. An older editor can join and edit other properties.
  If its whole-vector replacement would erase the existing edge strokes, this
  server rejects the batch and returns the current property. This also applies
  when the same batch then deletes the vector, including on a shared branch.
  The server also rejects a merge or an update from main when an older
  editor would lose the source vector's edge strokes, even when both sides
  already have that vector. A merge reaches main as ordinary changes.
  While an active branch holds a styled version of a vector, this guard
  can therefore also block an older editor's local replacement or restoration
  of that vector on main. A deletion can restore an older weight or ink the
  source explicitly cleared. A different known generation of the same id
  is independent. A creation with no known token is checked by id alone.
  The server tracks the last successful creation and any subsequent token
  write on each side. A skipped duplicate, a kind write or a token restored
  from a local deletion cannot identify the source of a transfer. A kind
  write can still edit the branch's own layer. A zero token stays zero on
  replay. It cannot prove a new generation, so a compatible local undo
  restores the saved ink. An incompatible restoration is refused.
  Other properties remain editable.

  An older editor can mark a branch `Merged` only once main has its edge
  changes. An accepted rename or an empty merge batch alone does not confirm
  them. On refusal the sender alone receives `Rejected` and the current
  `Active` state at the same revision. Archiving remains available.

  On `UpdateFromMain`, both the proposed base and the proposed head must
  include main's edge changes since the branch base, even for an empty diff
  or a rename. Without such changes the branch can keep its own strokes.
  A refused update leaves both revisions unchanged. The sender should
  reconnect to refresh any local changes to the base.

  If main deletes a layer while a transfer is in flight, the server checks
  the last recorded edge settings for that generation, including a cleared
  override. This applies when a branch or checkpoint first receives the
  layer and when the batch deletes it again. Taking main's deletion into
  the base still allows the branch to keep its own head. Editors without
  `node-guid` can omit a generation change along with its edge settings.
  For a delayed update or checkpoint the server checks the deleted source
  by id in that case, even if the transfer contains only a rename.

  A merge in the other direction carries no branch id. Once a layer has
  disappeared from a branch, the server cannot distinguish a delayed
  merge from a local edit to the live layer on main. A branch deletion
  alone therefore does not block that edit.

  A shared version saved from the branch base must retain the head's ink,
  even if its diff omits the vector. If the branch head lost the layer
  while the save was in flight, a checkpoint containing that generation
  must preserve the last recorded edge settings. A checkpoint omitting
  the layer or carrying a different known generation remains valid.

  A branch edit or save names no source version. When the incoming path
  matches a saved path of this generation and shape, an older editor must
  preserve its edge settings, including a cleared override. This can block
  an indistinguishable local edit or undo. Without a conflicting version,
  a tokenless undo on a branch uses its own deletion record. An explicit
  token for a different layer cannot claim that exception.
  An editor announcing `segment-strokes` can deliberately keep main's
  settings or clear the strokes. Older servers lack this guard.

  When an older editor undoes a deletion, the server restores the edge settings
  before broadcasting the vector. It remembers them with the deleted layer's
  generation, separately on the main document and on each branch's base and head.
  For each id the server uses the last successful creation and its final token,
  including any later token writes in the batch. If the batch then deletes the
  vector or an ancestor, the server checks the edge settings saved at deletion
  against the transfer source.
  These records survive snapshots and journal replay. A shared branch journals
  a deletion with the changes leading up to it, so even the last complete
  record before a crash can restore the final edge settings. The live branch,
  its snapshot and a replay all use the group repeat in effect at deletion.
  Peers still receive just the net changes. See [server backups](server.md#backups) before
  an upgrade or rollback. Each set holds at most
  262,144 edge overrides. If the server still knows the deletion but could not
  keep all the settings for that vector, or if its segment count or the saved
  endpoints no longer match, it asks the editor to upgrade. A new generation
  with the same numeric id does not inherit the deleted layer's strokes.
- **Tree structure** is two properties on the child: `parent` (an object id) and `position` (a
  **fractional index** string, e.g. between `"a0"` and `"a1"` sits `"a0V"`). A parent's children
  are its children sorted by `position`, so two clients inserting into the same frame never
  conflict, and a move is one property write. The server rejects a `parent` write that would
  create a cycle or point at a deleted object, and replies with the current value.
- Document-level data (pages order, styles, variables, collections, modes, published library
  metadata, comments, versions) are objects with properties in the same way.

As built:

- **Node properties** are `parent`, `position` and one property per saved field of `Node` (name,
  kind with its per-type data, visibility, lock, opacity, blend, transform, size, fills, strokes,
  stroke settings, effects, corners, constraints, auto layout, child layout, clip, masks, grids,
  guides, exports, interactions, overflow, scroll position, style links, variable bindings and
  modes, instance source, overrides, property references, plugin data, handoff status and note,
  annotations). `children` is not a property: it follows from the children's `parent` and
  `position`. The build fails when `Node` gains a field that isn't listed.
- **Positions** are fractional keys (`figcraft_collab::frac`: base-62 digits after a length-coded
  integer part, so appending keeps keys short; deterministic; never ending in `0`). A replica
  orders every parent's children, and the pages, by `(key, id)`; equal keys from simultaneous
  inserts fall back to id order. Existing documents get keys in their current order on first sync.
  A diff gives new keys only to the children that need them (the longest run of old keys that is
  still increasing keeps its keys) and re-spaces a parent whose keys would grow past 48 characters.
- **Document-level objects covered now**: the file name, the current page, document colours, the
  colour profile, image presets, annotation categories, the design review settings
  (`DocProp::DesignReview`, sent only to clients whose `client_version` announces
  `design-review`; a client that doesn't gets every batch, catch-up delta and snapshot without
  them, and an accepted batch still reaches it when nothing of it is left, so sequence numbers
  never skip; a snapshot saved with longer lists opens clamped to the limits `design.configure`
  keeps, and a session restored from such a snapshot catches every resuming client up with that
  snapshot, since its saved batches still hold the value past the limits; a host refuses to share
  a file whose settings are already past the limits) and library data (whole values); styles,
  comment threads, variable collections and variables (one entry per id plus the order of ids;
  the whole list when ids aren't unique); dev-mode snapshots (per layer); images (per content
  hash, the encoded bytes as base64; as an entry applies the claim is checked: every key is
  1–128 ASCII letters, digits, `-` or `_` (a saved file names the image `images/<key>`), a key
  with the shape of a content hash (64 hex chars) must be exactly the lowercase sha256 hex of
  those bytes (as the app writes them); a side is at most 65 535 px and the decoded bytes at
  most 256 MiB (`ImageData::MAX_BYTES`, what the importers read), base64 that can't decode is
  refused, a key that already holds an image can't be given other bytes, and an image a layer or
  style still shows can't be removed; a snapshot or a server log written before these checks
  opens without the image entries they refuse — judged against the state they apply to, so a
  logged replacement or removal is left out too — rather than failing, and a file published to a
  server is kept without them; a restarted server that left image entries out, or whose saved log
  puts images, catches every resuming client up with its snapshot instead of that log); a
  board's timer, vote and the results of earlier votes (whole values, `DocProp::Timer`,
  `DocProp::Vote` and `DocProp::VoteHistory`; the app keeps the last 20 votes' results) and the vote's ballots
  (`Entry::Ballot(voter)`, one per voter, so people voting at once write different entries). The timer travels as its end time (or, paused, the time left),
  never as ticks: each client counts down on its own clock. The page order is the pages'
  positions.
- **Next**: this file's published library (it embeds a snapshot document; it moves with an asset
  channel, together with images, which then stop travelling inside batches); the version history
  (kept beside the document, not in it) on the standalone server; finer entries for modes,
  per-mode variable values and comment replies (see Identifiers).
- **Changes** (`Change`): `Create {id, kind, parent, position, props}` (only the properties that
  differ from a new node of that kind), `Set {id, prop, value}`, `Delete {id}` (the subtree; a
  delete of something already gone does nothing), and for document-level data
  `SetDoc {prop, value}`, `Put {entry, value}` and `Remove {entry}`. Values are JSON.
- **Diff** (`figcraft_collab::diff(replica, edited_document)`): only nodes whose `Arc` differs are
  visited (the persistent map skips shared structure), so the cost follows the size of the edit. A
  batch lists field writes, creations (parents first), moves, deletions (one per subtree, after
  the moves out of it), then document-level changes. `Replica::apply` applies a batch strictly
  (stop at the first invalid change, then check the result: the server's mode) or leniently (skip
  what no longer applies: a client replaying its pending edits). For random edits made by real
  engine commands, `apply(diff(a, b), a) == b`, positions included (tested).

## Messages

*Built* (`figcraft_collab::message`): the types below and both encodings. Protocol version 2 (the
`Hello`'s `protocol`): the welcome says what the client may do, and a connection can manage a
server's files or use a file's team library instead of joining one; a client of another version is
refused with the reason. (The library messages came later within version 2: a server from before
them can't read them and refuses the connection.)

**Signals (cursor chat, spotlight)** came later within version 2 too, without breaking older apps
in either direction. A client that reads them says so with the word `signals` in its hello's
`client_version` (`"0.3.1 signals"`); the server sends `Signal` messages only to those clients, so
an older client never gets a message it can't read. A server that takes them answers such a
client, right after its welcome, with a `ready` signal about the client itself; a client sends
signals only after that, so an older server never gets one either (the app says the host runs an
older version). A signal is a kind and a text, so kinds added later are skipped by clients and
dropped by servers that don't know them. The `name` kind (a rename) came after the first signals:
a server that knows it keeps the new name and tells everyone with the client's `PeerJoined`
(apps take a `PeerJoined` for someone already there as their new name and colour); an older
server drops it, so the session keeps showing the name the client joined with.

**Comment links** came later within version 2 the same way. A client that reads the `comment`
access says so with the word `comments` in its `client_version` (hello, managing and library
connections); a server welcomes a client that doesn't with a comment link as a viewer (and enforces
it as one), and lists comment links to such a managing client as view links, so an older app never
gets a level it can't read. This build reads a level it doesn't know (a later one) as `view`, in
both encodings. An older server can't read `Admin createLink` with the `comment` access: the app
asks for the comment link on a connection of its own and shares without one when it fails.

**Link expiry** came later within version 2 the same way. `Admin createExpiringLink {file, access,
label, expires}` makes a link that stops opening at `expires` (seconds since 1970, UTC; later than
now); a hello or library connection with it after that is `Refused` with the date it expired. A
managing or hosting client that reads a link's expiry says so with the word `link-expiry` in its
`client_version`, and gets `Admin linksWithExpiry [link]` and `linkWithExpiry {link, token}`, each
link with `expires` (null: never), in place of `links` and `link`. Those, `published` and `hosted`
encode a link as before, without it, so an older app reads them unchanged. The app sends
`createExpiringLink` only when an expiry is asked for: an older server can't read it, and the app
says the server can't make links that expire.

**Open hosting and reports** came later within version 2 the same way. A connection that opens
with `OpenHosting` asks a server about its hosting, publishes without the key when the server is
open to the public, or manages one file with its owner token; a server older than that can't read
the message and refuses the connection, which the app reports as "takes files only with its key".
A client that reads `Hosting` and `Reported` says so with the word `hosting` in its hello's
`client_version` (`"0.3.1 signals hosting"`); only those clients get a `Hosting` after their
welcome, and a client sends `Report` only to a server that sent it one. New variants only ever go
at the end of an enum, and existing messages keep their fields, so nothing an older peer reads
changes.

**Join codes** came later within version 2 the same way: a connection that opens with `Resolve`
asks a server which file a code opens, and `Admin code` asks it for a link's code. Both are new
variants at the end of their enums, so everything an older peer reads is unchanged. A server from
before join codes can't read either message and refuses the connection ("that message couldn't be
read"): the app then says the server doesn't know join codes (joining) or shows the invite links in
place of a code (sharing). An older app never sends them and joins by link as before.

**Owned files** came later within version 2 the same way: `Admin owned` on an open hosting
connection asks what became of the files a list of `(file id, owner token)` pairs owns, in one
request. It is a new variant at the end of `Admin`, and its answer one at the end of the replies,
so everything an older peer reads is unchanged. A server from before it can't read the request and
refuses the connection ("that message couldn't be read"): the app then shows the files it has
recorded as they are, without their state on the server. An older app never sends it.

**The image cache** came later within version 2 the same way (#1313). A file that is mostly
pictures is mostly image bytes, and every welcome used to carry all of them. A client that keeps the
images it has seen by content hash (the browser build, in IndexedDB) says so with the word
`image-cache` in its hello's `client_version`; the desktop app doesn't, and gets whole welcomes as
before. Such a client's welcome is `CatchUp::Lean {base, images}`: `base` is the document (a delta
snapshot, packed or plain snapshot as the other words say) without the images whose key is a
content hash, and `images` lists those by key, size and length. The client takes the bytes from its
cache and asks for the rest with `Images {keys}` (at most 1,024 keys a request; the browser asks for
at most 8 MiB at a time and has at most 32 MiB on its way, an image bigger than that going alone
once nothing else is); the server answers with `Images {images, missing, done}` in as many messages
as its message size limit takes, raw bytes rather than base64, each key once, `missing` naming keys
the file no longer holds (a batch after the welcome removed them); a key that isn't a content hash
gets no answer, so the answer fits the limit whatever is asked for. An image too big for one such
message stays in `base`. A `Lean` inside a `Lean` is refused while it is read. The document and the
images left out of it share the limits a whole welcome has: the client refuses a lean welcome whose
`base` and listed images together exceed its message size limit, and one whose delta snapshot and
listed images (keys and bytes) together exceed the 512 MiB a delta snapshot's reader may build; the
server sends `base` as a delta snapshot only within that ceiling and as a snapshot otherwise. The
client holds at most 65,536 messages behind a lean welcome, and no more bytes of them in all than
its size limit for one message from the server (1 GiB by default). The
connection holds the welcome and everything after it until every image is there, checks that each
image is as long as the welcome said and that its bytes hash to its key before keeping or showing
it (a server that sends anything else ends the join; bytes from the cache that fail the check are
asked of the server instead, and the browser copies a cached image out of IndexedDB only if it is
as long as the welcome says, each key once, so a lookup never holds more than the images listed),
and only then hands the engine the welcome with the images filled in,
so the engine and the sync client see a whole document as before. Images in later batches are kept
too. A cache that doesn't answer within 10 s is given up on (every image is asked for). The
image-less base is small even for a large file, so the server keeps it cached per sequence number
(up to 16 MiB, like the whole document's). A file opened a second
time in the same browser moves only what changed. A reconnecting client's catch-up by batches is
unchanged. The new variants go at the end of their enums, so nothing an older peer reads changes;
an older server never sends `Lean`, so a new client never asks it for images.

**Encoding (decided):** a binary message is a 1-byte wire version followed by **postcard** (serde),
which is compact and needs no schema files. Property values inside are compact JSON text: the
document types use tagged and flattened serde forms that only self-describing formats can read
back, and JSON keeps them exact (floats round-trip). The **JSON form** of every message is the same
types through `serde_json`, externally tagged (`{"changes": {"base_seq": …}}`; postcard can't read
internally tagged enums). Measured: a typical edit (one layer moved: its transform) is **43 bytes
binary vs 139 JSON**; a cursor update is **23 bytes vs 93**. Decoders take a size limit, refuse
trailing bytes and never allocate much beyond the message's size; JSON nesting is capped by the
parser; both are fuzzed.

Client → server:

| Message | Meaning |
|---|---|
| `Hello {protocol, file, token, name, color, client_version, resume?}` | Join a file's session; `resume {session, client_id, seq, secret}` when coming back after a dropped connection. |
| `Changes {base_seq, batch_id, changes: [Change]}` | One user action's changes (one undo step). |
| `Presence {cursor?, selection?, viewport?, editing_text? {node, caret, selection?}}` | Ephemeral; throttled to ~30 Hz, latest wins. |
| `Ack {seq}` | Highest sequence applied (lets the server trim per-client buffers). |
| `Ping` | Keep-alive. |
| `Manage {protocol, key, client_version}` | Instead of `Hello`: manage a server's files with its key. |
| `Admin {publish {name, snapshot} \| files \| links {file} \| createLink {file, access, label} \| createExpiringLink {file, access, label, expires} \| revoke {file, link} \| remove {file}}` | A request on a managing connection; each gets one `Admin` reply, in order. |
| `OpenLibrary {protocol, file, token, client_version}` | Instead of `Hello`: use a file's team library with one of the file's share links. |
| `Library {fetch {have?, usage?} \| publish {archive} \| usage \| reportDetached {file, components} \| detached \| reportInserted {file, components} \| actions \| reportAssets {file, styles, variables} \| assets \| reportAssetActions {file, inserted, detached} \| assetActions}` | A request on a library connection; each gets one `Library` reply, in order. `usage` is `{file, components: [(id, instances)]}`; `reportDetached` gives the asking file's detached instances per component the same way (answered `noted`), `detached` asks for every file's. The last two are newer: a server from before them can't read them and refuses the request. |
| `Signal {kind, text}` | Ephemeral presence, only after the server's `ready`: `chat` (the cursor chat message; empty: closed), `spotlight` (`"on"`, or empty: stopped), `highFive` (the client id, in decimal, of the person a hand is raised to; at most one a second per client; only from a client whose hello announced `high-fives`; the server passes it on to every such client, its sender too, as `"<id>"` or, when it met the hand `<id>` raised to the sender within 4 s on the server's clock, `"<id> clap"`: the server's verdict, never the client's) or `name` (your new name: the server keeps it, cleaned like a hello's, and sends everyone, you too, your `PeerJoined`; never passed on as a signal). |
| `OpenPlugins {protocol, key, client_version}` | Instead of `Hello`: use the server's plugin directory; `key` empty to browse, the server key to publish too. |
| `OpenHosting {protocol, client_version, file, owner}` | Instead of `Hello`: ask about the server's hosting; publish without the key (`Admin publish`) when it is open to the public; with a file's id and owner token, manage that file (`Admin links \| createLink \| revoke \| rename \| remove` of it). Answered with `Hosting` or `Refused`. |
| `Admin {rename {file, name} \| listing \| reports \| block {ip} \| unblock {ip} \| blocked}` | Later managing requests: rename a file on the server, the files with what the operator moderates by, the reports, blocking addresses (an IPv6 address: its /64). Owner tokens may only rename their file. |
| `Report {reason}` | On a joined connection, only to a server that sent `Hosting`: report the file to the operator (at most 500 characters kept; ten an hour per address). |
| `Plugins {list {query} \| fetch {id, version?} \| publish {bundle} \| unpublish {id, version?}}` | A request on a plugin directory connection; each gets one `Plugins` reply, in order. `bundle` is a plugin bundle's bytes (`figcraft_plugin::bundle`). |
| `Plugins {received {id}}` | Newer: sent only after a `bundleWithInstalls` reply, to say that bundle of plugin `id` arrived in full, which counts it as an install once the server has also written all of it out (once; nothing for a plugin other than the one sent last). Answered, once counted, with `Plugins noted {installs}`, the plugin's count then (null when the claim matched no bundle sent). A client that doesn't send it (one from before the counts) has its download counted once the server has written it all out. |
| `Plugins {publishWithHosts {bundle}}` | Newer: publish a bundle whose plugin reads from the web (`permissions.network`). A client sends it only to a server that opened with `readyWithHosts`; against an older one it refuses to publish the plugin itself. |
| `Resolve {protocol, client_version, code}` | Instead of `Hello`: ask which file a join code opens (the code's nine symbols). Answered with `Resolved`, then the server closes the connection; a code it doesn't know, too many wrong ones from the address, or a session hosted by an app is `Refused` with the reason. |
| `Images {keys}` | Only to a server that sent a `CatchUp::Lean` welcome: the bytes of these images of the file (content-hash keys, at most 1,024; other keys are ignored). Answered with `Images`. |
| `Admin {code {file, token}}` | A later managing request (with the server key, or the file's owner token on an open hosting connection): a new join code for the link of `file` whose token this is. A link has one code; asking again replaces it. |
| `Admin {owned {files: [[file, owner]]}}` | A later request, on any open hosting connection (also one that named no file when it opened): what became of the files these `(file id, owner token)` pairs own, at most 200 a request. Answered with `Admin owned`. |

Server → client:

| Message | Meaning |
|---|---|
| `Welcome {session, client_id, seq, catch_up: Snapshot, Delta, Packed or DeltaSnapshot, processed, peers, access, secret}` | Use the nonzero `secret` for reconnect. Join accepted: the full document, or for a reconnecting client the batches it missed; `Packed` is the full document compressed (deflate of the snapshot's postcard bytes), sent only to clients whose hello announced `packed`, which read it back within the size an uncompressed welcome could have had; `DeltaSnapshot` is a direct compressed mirror-delta and deduplicated-vector snapshot (`FCDS` header + version byte + exact inflated length + deflate), sent only to clients whose hello announced `delta-snapshot` (and `design-review`), enforcing inflated-byte, node-count and materialized-memory budgets during streaming decode; what the server did with that client's batches (`processed {last_batch, refused}`); `access` is `edit`, `view` (a view link: every batch is refused) or `comment` (a comment link: a batch is refused unless every change in it is to comment threads: a thread's `put` or `remove`, their order or the whole list). |
| `Changes {seq, author, batch_id, changes}` | Accepted changes, in order, to everyone (the author gets its own back as confirmation). |
| `Reject {batch_id, reason, fixes: [Change]}` | A batch (or part of it) was invalid: the current values to roll back to. |
| `Presence {client_id, …}` / `PeerJoined` / `PeerLeft` | Other people's cursors, selections and arrivals. |
| `Refused {reason}` | The connection is refused (protocol version, token, session full, a message out of place). |
| `Pong` | Keep-alive. |
| `Admin {ready \| published {file, edit, view} \| files \| links \| link \| done \| failed {reason}}` | A managing connection's answer: the key is right, a published file with its first two links (tokens shown once), listings, a new link, done, or why not. |
| `Library {ready {access} \| library {version, archive} \| unchanged {version} \| empty \| published {version} \| usage [{usage, updated}] \| failed {reason} \| noted \| detached [{detached, updated}] \| actions [{week, component, insertions, detachments}] \| assets [{file, styles, variables}] \| assetActions [{week, component, insertions, detachments}]}` | A library connection's answer: the link is right (with its access), the library (a `.figcraft` archive holding it), no newer version, no library yet, kept, the usage reports, or why not; then (newer) a detach report kept, and the detach reports. |
| `Signal {client_id, signal: {kind, text}}` | Someone's cursor chat or spotlight, cleaned by the server; `ready` (about the client itself, after its welcome): signals may be sent. Only to clients whose hello announced `signals`. |
| `Hosting {open, operator, terms, idle_secs, max_file_mb, expires?}` | The answer to `OpenHosting`, and after a welcome to clients whose hello announced `hosting`: anyone may publish, how to reach the operator, the terms (a URL), how long files published without the key are kept unopened, the largest file, and this file's expiry (seconds since 1970). |
| `Admin {hosted {file, edit, view, owner, expires?} \| listing [row] \| reports [report] \| blocked [ip]}` | A file published without the key with its links and owner token (shown once), and the answers to the later managing requests. |
| `Reported {error?}` | The answer to `Report`: kept, or why not. |
| `Plugins {ready {publisher} \| list [entry] \| bundle {entry, bundle} \| published entry \| removed [version] \| failed {reason}}` | A plugin directory connection's answer: opened (with the key or not), the latest version of each plugin with the versions kept, a bundle and its entry (its SHA-256 among them), kept, unpublished, or why not. |
| `Plugins {readyWithHosts {publisher} \| listWithHosts [entry] \| bundleWithHosts {entry, bundle} \| publishedWithHosts entry}` | Newer, sent only to a client whose `OpenPlugins` `client_version` announces `plugin-hosts`: the same answers, each entry with `hosts`, the hosts its plugin reads from the web (empty when it doesn't). The older answers carry entries without `hosts`, as an older server sends them, so an older client reads them as before (and refuses to install a plugin that reads the web). |
| `Plugins {listWithInstalls [(entry, rating, installs)] \| bundleWithInstalls {entry, installs, bundle}}` | Newer still, sent only to a client whose `client_version` announces `plugin-installs` beside `plugin-ratings` (and `plugin-team-libraries`): the listing with each plugin's ratings and `installs`, how many times it was installed (each completed download, at most once a day per address), and a bundle with the count as it would be with that download (`noted` gives the count once it is counted). The count goes beside the entry, never in it, so every other answer's bytes stay as they were; a client that doesn't read counts gets the answers it reads, and reads a missing count as unknown, as from an older server. |
| `Resolved {file, token}` | The answer to `Resolve`: the file the code opens and its link's token, which the client then joins with in an ordinary `Hello` on a new connection (so reconnects, access and revocation are the link's). |
| `Images {images: [{key, width, height, bytes}], missing, done}` | The answer to `Images`, in one or more messages within the size limit (the last `done`): the images' raw bytes, and the keys the file no longer holds. |
| `Admin {code {code}}` | The answer to `Admin code`: the link's new join code, shown this once (the server keeps only what it needs to recognise it). |
| `Admin {owned [{name, links, expires?} \| null]}` | The answer to `Admin owned`, one entry per pair asked about, in order: the file's name on the server, the ids of its share links (the owner's own and the ones made for others) and its expiry; `null` when that token manages no file of that id (removed, expired, never there, or a wrong token: they read the same). |

`Change` is one of: `Create {id, type, props}`, `Set {id, prop, value}`, `Delete {id}` (deleting a
node deletes its subtree; ids are never allocated twice), plus the document-level `SetDoc`, `Put`
and `Remove` (see above). A snapshot is the list of changes that builds the document from nothing;
`Welcome` carries one, or the missed batches when a client reconnects (see Offline and
reconnect). A whole batch is accepted or rejected.

## Ordering, optimism and convergence

*Built* (`figcraft_collab::{Server, Client}`: pure state machines; the transport only moves
messages).

1. A user action runs locally as today (one command or gesture = one undo step). The client diffs
   the document before and after, sends the `Changes` batch and shows the result immediately.
2. The client keeps its **unconfirmed batches** in order. Changes from others are applied to the
   confirmed state; the client's unconfirmed property values are then re-applied on top, so a
   user never sees their own pending edit flicker away.
3. When the server echoes a batch, it moves from unconfirmed to confirmed. On `Reject`, the client
   drops the rejected values and applies the server's `fixes`.
4. Result: every client's document equals the server's once everyone has caught up.

As built: the server validates each batch as a whole by applying it to a copy (limits on changes
per batch and layers per file; values of the right type; finite, in-range sizes, transforms and
opacity; known nodes; parents that exist and can hold layers; pages only at the top; no cycles; at
least one page; new layer ids from the sender's space; new styles, variables, collections and
comments not in another client's space), then either commits it with the next sequence
number or rejects it with the current values of what it touched as fixes. The client keeps the
confirmed state, applies its own batches at once, and on someone else's batch or a rejection
rebuilds its view as the confirmed state with its pending batches replayed leniently (the fixes
are for clients that keep no confirmed copy). `figcraft_collab::sim` runs a server and N clients
over in-memory links that deliver in order per connection after random delays, through the binary
or the JSON encoding. Tests drive it with synthetic edits and, in the engine, with random real
commands (creating, moving and reparenting layers including cycle attempts, deleting, grouping,
auto layout, components and instances, styles, variables, text, pages, comments): after quiescence
every client's state equals the server's, for every seed (more seeds run as an ignored test).
The same runs with undo, redo and dropped connections are described below.

### Rejections

*Built.* When the server refuses a batch (a layer it changes was deleted by someone else, a move
would make a cycle, a value is out of range…), the `Reject` carries a short reason (a deleted
layer reads "a layer it changes was deleted by someone else") and the current values of what the
batch touched. The client drops the batch, applies the fixes to its confirmed copy (a no-op there:
every batch ordered before the rejection arrived first; they matter to clients that keep no
confirmed copy), rebuilds its view from the confirmed state and its remaining batches, and takes
the batch's step out of the undo history, together with any undo or redo of it still waiting to be
sent. It then queues a notice (`Client::take_notices`, `Notice::message`); the engine shows it as
the UI's toast (`Session::message`).

### Derived data

*Built.* Decided per property:

- **Synced with the authoring change** (the client making an edit runs the engine's normalize pass
  before diffing, so its batch carries consistent values, which receivers apply as they are): auto
  layout positions and sizes of children and hugging frames, text box auto-size (it depends on the
  fonts installed, so it is computed once, never per machine), group and boolean bounds, instance
  contents (copies of their mains with their own ids, overrides respected), values written by
  variable bindings and style links, ready-for-dev "changed" flags and snapshots, comment pins
  following their layers.
- **Repaired after concurrent edits:** when a client's batch is confirmed after someone else's
  batch was ordered before it, that client (only the author) runs the recompute hook over the
  nodes its batch touched, on the confirmed state, and sends any difference as a follow-up batch
  (leaving out properties its own later pending batches write). The engine's hook is its normalize
  pass (`figcraft_engine::collab::EngineRecompute`). Because only the author recomputes, clients
  never fight over a value, even with different fonts; a test checks that a derived invariant
  broken by concurrent edits is restored.
- **Not synced:** each person's selection, viewport, tool and text caret (presence), the id
  counter and client id, and (for now) this file's published library.

## Undo and redo

*Built* (`Client::{undo, redo}`; in the engine, `edit.undo` / `edit.redo` and the UI's undo route
there while the document is in a live session). Outside a live session the engine's snapshot undo
works exactly as before; a document entering or leaving a session starts with an empty history.

Undo stays per user and undoes only **your own** actions: an undo turns your last batch into a new
batch that writes back the values your batch replaced, for the properties nobody has changed since
(a property someone else changed afterwards is left alone). Redo is the inverse. Remote changes
never enter your undo history.

Decisions, as built:

- **A step per batch.** Every undoable batch of the user (one command, one gesture, one
  `command.batch` / `Session::grouped` group) becomes a step: per target (a node property, a
  document-level property or entry) the value before and after, plus the nodes it created and
  deleted, each as the change that creates it as it was. Batches that aren't commands' edits
  (derived-data follow-ups) never become steps.
- **"Nobody has changed it since"** is decided by server order: a batch from someone else that the
  server ordered after the step's last confirmed batch takes the targets it writes away from the
  step for good (a write to a list as a whole takes every entry of that list; creating a node again
  takes all its properties; a taken parent takes the position too). Batches ordered before it are
  what the step replaced: the step learns their values when its batch is confirmed or replayed, so
  an undo restores the value that was there in server order, not the one the user happened to see.
- **Creates become deletes, deletes create the subtree again** with the same ids, positions and
  values (the server accepts re-creating deleted ids). A created layer someone else has since put
  layers into is not deleted (and if nothing else of the step is left, the step is skipped); a
  layer whose parent is gone is not brought back. Changes are checked in order against the current
  state, so an undo is never refused for what the client can see.
- **An undo or redo waits for what came before it.** It shows at once, but goes out only when
  every earlier batch of the client is confirmed or refused, and is then made again from the
  confirmed state. So it never rests on an edit the server refused (the step and its undo are
  dropped with the edit) or on values the client hadn't seen yet. Undoing right after an edit
  costs one round trip before it reaches the others; edits made meanwhile queue behind it.
- **Derived data** that the restored values imply (auto layout, groups…) is recomputed with the
  recompute hook and sent as a follow-up batch, like the repairs after concurrent edits.
- **A step that no longer changes anything is skipped** (the next undo goes one step further).
- Concurrent edits the undoing client couldn't have seen (made while its undo was on the way, or
  while it was offline) are ordered last-writer-wins like any other edits.

Tests: the in-memory simulation checks every undo and redo the server accepts against the log of
accepted batches: a value it changes was last written by its author (or after the client's last
seen sequence number), and every layer it deletes was created by its author or moved into the
deleted layer after that. Random sessions of synthetic edits and of real engine commands, with
undo, redo and dropped connections, converge with no violation (thousands of seeds were run while
building it; an ignored test runs more). The engine's tests (its live session with a scripted
link) also cover a gesture staying one step while others edit, a group of commands syncing as one
step, an undo right after an edit waiting for it, a refused edit's toast, a dropped connection
resuming with its offline edits, and leaving the session going back to snapshot undo.

## Presence

*Built* (`figcraft_engine::live`, `crates/collab-net`, `crates/ui-egui/src/live.rs`).

- Cursor position in page coordinates plus the page id; selection ids; viewport rectangle; whether
  the user is typing in a text layer, with their caret and selection inside it
  (`editing_text {node, caret, selection}`, in characters). The message is the core's `Presence`; the engine builds yours from the active document (page, selection, view,
  edited text) and the pointer over the canvas, and sends it only when it changed.
- Shown as named, coloured cursors on the canvas (a pointer drawn in code with a name tag in the
  person's colour, gliding to each reported position; reduced motion makes it jump), selection
  outlines in the person's colour, and avatars (initials) at the top of the right panel beside
  Share; click an avatar to **follow** that person's viewport (`collab.follow {client}`), click
  again, press Escape or pan/zoom yourself to stop. The chevron lists everyone.
- **Removing someone.** Right-click their avatar ▸ "Remove <name> from session"
  (`collab.removePerson {client}`), when you host the session or own the file on a server. The
  hub closes their connection with "You were removed from this session" (close code 1001: the
  session is over for them, no reconnecting) and bars their address (its `ip_key`) from that file
  while it runs, so the invite they hold no longer gets them in; everyone else stays connected. On
  a server the owner asks on an open hosting connection with the file's owner token
  (`Admin::RemovePeer {file, client}`; the operator may too, with the server key). Addresses are
  the only identity a session has: someone behind the same address (one NAT) is barred too.
- **Text carets.** While someone types in a text layer of the shared document on your page, their
  caret and selected characters show on it in their colour (the text layout's own caret and
  selection geometry, so they sit at the right glyphs of your copy), with their name in a tag above
  the caret. Their caret counts characters of their own copy: typing syncs as one batch when they
  finish (text editing is one gesture), so until then a caret past the end of your copy sits at its
  end. Remote carets don't blink, so they never ask for frames of their own.
- **Two people in one text layer.** Starting to type in a layer someone else is typing in shows
  "Hana is editing this text too: the version finished last is kept" (the session's message), and
  their caret's tag reads "Hana is editing this text" while you type. Both edits sync when each
  person finishes, as whole values: the one the server orders last wins, as for any property.
  `collab.peers` reports who types where (`editing {node, layer, caret, selection}` per person, and
  yours).
- Never stored; dropped when a client disconnects. Throttled to about 30 updates a second on both
  ends, latest wins (a value offered too soon waits and is replaced by newer ones, so the last
  position always arrives). A newcomer gets everyone's latest presence after its welcome.
- Presence lines up with your canvas while the session's document is in front
  (`Session::live_shared`): cursors on your page, selections outlined, following switches pages.
  With another document in front (or before the welcome arrives), cursors show in page
  coordinates on whatever page you look at and nothing is outlined.
- Colours and names: the host hands out the first free colour of an eight-colour palette and
  "Guest N" to people without a name (Preferences ▸ Collaboration ▸ Your name, `pref.userName`; also in the Share
  popover and the Join dialog; a desktop start arrives named unless you have set one, because it
  takes the system account's name into that preference). Clearing it goes back to "Guest N" as
  before, with one exception worth knowing: clearing is not a lasting choice - the next desktop
  start fills the name from the account again, so it stays cleared only for as long as that run
  lasts, or until a name of your own is set, which the start-up does not touch. Changing it while
  in a session renames you there at once (a
  `name` signal, sent again after a reconnect, whose hello has the old name); clearing it keeps
  the session's name until you join again. After a newcomer's `Welcome` the host sends it its own `PeerJoined`, which is how it
  learns its name and colour.
- Idle cost is zero: network threads block, wake the window (`request_repaint`) only when a
  message arrives, cursors only ask for frames while they glide, and text carets never do.
- **Cursor chat.** In a live session `/` on the canvas (`collab.cursorChat` without `text`) opens a
  bubble in your colour at your pointer. What you type goes out as you type (a `chat` signal per
  change, at most 100 characters; control characters become spaces), and others see it next to
  your cursor in place of your name tag, under your name. Enter (or clicking away) sends it and
  closes the box; it fades a few seconds after its last change on every screen (5 s, then a
  1 s fade; reduced motion makes it vanish without fading), and your app then closes it with an
  empty `chat`. Escape takes it back at once (and doesn't deselect); a box left open without typing
  closes the same way. Bubbles ask for frames only until they have faded. Agents use
  `collab.cursorChat {text}` (their bubble fades on others' screens unless they send it again).
- **Spotlight.** Your avatar's menu (Spotlight me / Stop spotlighting, `collab.spotlight {on?}`)
  sends a `spotlight` signal: everyone else follows your view and page as with a follow, the
  session says who started it, and someone who pans, zooms or presses Escape stops following while
  a banner on the canvas ("Hana is spotlighting", Follow) lets them follow again. People who join
  later are told by the server and follow too. A newer spotlight takes over (the earlier presenter
  follows it); the presenter leaving or stopping ends it. While you spotlight a banner says so,
  with Stop. After a reconnect your spotlight goes out again once the host says it reads signals.
  With no accounts, anyone in a session can spotlight.
- **High-fives.** Waving your pointer itself quickly side to side next to someone's cursor (three
  changes of direction within a second, each stroke at least 16 pixels and more across than up
  or down, made all along within 160 pixels of their cursor on your page, and only while View ▸
  Multiplayer cursors shows it; agents' `collab.highFive` doesn't depend on it) raises a hand at
  your pointer to them: a
  `highFive` signal naming their client id, which everyone in the session sees at your cursor.
  When they raise theirs back within 4 seconds, both hands play a short high-five (0.8 s: they
  lean toward each other with a burst around them), then fade over half a second; a hand nobody
  answers fades after its 4 seconds. Whether two hands met in time is the host's to say, on its
  clock: it passes each hand on to everyone who reads high-fives, the sender included, marked
  `clap` when it met the other's. Apps play the high-five when that arrives and never match
  hands on their own clock, so hands held back by the network and delivered together, or late,
  show the same high-fives on every screen. Your own hand shows at once as feedback, and each
  hand the host passes back replaces it, in the order the host sent them. When someone leaves,
  the hands raised to them can no longer meet one, even if they come back under the same id.
  Reduced motion keeps the hands still, without the burst, and
  makes them vanish without fading. A hand goes up at most once a second per person: the host
  drops the ones that come sooner, on its own clock, and each app keeps to it for its own hands
  (raising again sooner is refused before anything is sent). An app doesn't measure the gap again
  for others' hands: the ones the host passed on can arrive together after a delay, and each
  shows as it does for everyone else. Agents use `collab.highFive {peer}`;
  `collab.peers` shows each hand that is up (`highFive: {to, clapped}`). Only the pointer's own
  movement on the screen counts: the view panning or zooming under a still pointer never makes a
  wave, and neither does moving with a button held or during a drag; a held button, a drag or
  leaving the canvas starts the wave over, and so does a click, even one where the pointer
  doesn't move.
  High-fives are negotiated on their own, on top of signals: a client that reads them adds the
  word `high-fives` to its hello's `client_version` (`"0.3.1 signals … high-fives"`), and a
  server that takes them answers such a client right after its `ready` with a second `ready`
  whose text is `highFive`. The server passes a high-five on only from and to clients that
  announced the word, so an app that reads signals but not high-fives never gets one. An app
  raises hands only after the host's `ready` for `highFive`: against a host that reads signals
  but is older than high-fives, `collab.highFive` says so and nothing is sent (`highFives` in
  `collab.peers` is false). Apps from before high-fives drop a `ready` with a text, so they never
  take it for the plain one.
- **Signals are presence**: never in the document, the log or a saved state; the server keeps only
  who spotlights (for newcomers). It cleans each one (unknown kinds, malformed spotlights, a
  high-five that doesn't name someone else in the session or comes within a second of the
  sender's last one, a client's `ready` and anything over 1 KiB are dropped; chat text is cut to 100 characters with
  control characters replaced) and passes it on to the others that read signals; the app checks
  what arrives again before showing it. A client may send 20 signals a second on average (bursts
  of 40); more are dropped without closing the connection.

## Hosting and joining

- **Host from the app** (first step, no public server): "Share ▸ Local network ▸ Start sharing"
  (or `collab.host`) starts the embedded server on the local machine for the open file and shows
  a join code and an invite link
  (`figcraft://join?host=192.168.1.20:47900&file=<id>&token=<secret>`; also a plain
  `ws://`/`wss://` URL). Others on the same network (or through a forwarded port / VPN such as a
  mesh VPN) join with "File ▸ Join live session" or by opening the link. When the host leaves, the
  session ends; everyone keeps a local copy.
- **Self-hosted server**: the same server as a `figcraft-server` binary that keeps many files,
  persists them (a snapshot plus an append-only log of accepted batches, compacted into new
  snapshots), and survives restarts. TLS comes from a reverse proxy (`wss://`). *Built*, below.
- **Auth**: an unguessable per-session token in the invite link (hosting from the app); per-file
  share links that let people edit or only view, and a server key that manages files (the
  standalone server). User accounts come later.

*Built* (hosting from the app and joining):

- "Share" in the right panel opens a popover: your name, a choice between **Online** and **Local
  network**, and **Start sharing**; while sharing, the join code (large), **Copy code** and **Copy
  link**, what the code lets people do (can edit, can comment or can view), who is here, and **Stop
  sharing**; while joined, **Leave session**. **Join with a code** is one field in the popover, on
  the home screen and in "File ▸ Join live session…": it takes a code of either kind or an invite
  link. Another server, a server key, the port and "this computer only" are under **Advanced**;
  the server for online sharing is in Preferences (see *Sharing with a join code*). Commands:
  `collab.share {via?: "online" | "local", access?, …}`,
  `collab.host {port?, bind?: "local" | "lan" | <ip>}`, `collab.stop`, `collab.join {code | link}`,
  `collab.leave`, `collab.peers`, `collab.follow {client?}`, `collab.cursor {x?, y?}` (an agent's
  pointer), `collab.cursorChat {text?}`, `collab.spotlight {on?}`, `collab.removePerson {client}`.
- **Sessions are per document.** Every open file has its own session or none: hosting, joined,
  being published, reconnecting or failed. Several run at once (host one file, join another,
  publish a third), each with its own people, links, undo history, cursor chat, spotlight and
  follow, and all of them keep syncing while another tab is in front (others' edits apply to the
  files behind; your presence there is empty: no cursor, selection or view). The window shows the
  session of the tab in front, so a new or other file says "Not in a live session" and offers
  Start, Join and Publish for itself; each window shows its own file's. The commands act on the
  active file's session, and `collab.peers` also lists every session (`sessions`). Joining never
  touches another file's session: the session's file opens in a tab of its own, and until it
  does the join shows on the tab it was started from (a failure too, unless that tab has a
  session of its own; the message says why either way). Closing a file ends its session only: a
  host stops hosting it, a guest leaves it. In the engine a session is a `Live` in
  `Session::live` (`Lives`), found by its document's uid (`Session::live()` for the active
  document, `live_of(uid)`); one `LiveLink` carries them all, each under the `SessionId` the
  engine gave it, and every event it hands back names its session, so nothing crosses over
  (`crates/collab-net/src/sessions.rs`: one mailbox per session, in the desktop link and the
  browser's). Each hosted file listens on its own port.
- The host listens on port 47900 (any free port when it's taken, or `port`), on 127.0.0.1 unless
  the user chooses the local network (`lan`: the address of the interface the default route uses)
  or names an interface (`bind: "<ip>"`, e.g. a VPN's). It runs the core's `Server` as the
  authority and takes part itself without a socket.
- Links: `figcraft://join?host=<ip:port>&file=<id>&token=<secret>` or
  `ws://<ip:port>/?file=<id>&token=<secret>` (either works for joining). The client connects to
  `ws://<ip:port>/` and sends the token only inside its `Hello`. Links are pasted into the Join
  dialog (its field has the keyboard when it opens; Escape closes it), or opened from anywhere:
  see *Opening invite links* below.
- TLS off this machine: a host others reach (any address but loopback) without a join code
  serves TLS with an Ed25519 certificate made for the session (gone when it stops), and its links
  pin it: `figcraft://join?server=wss://<ip:port>/&cert=<sha256>&file=…&token=…` or
  `wss://<ip:port>/?cert=<sha256>&file=…&token=…` (`<sha256>`: the certificate's SHA-256 in
  URL-safe base64 without padding). A guest trusts no authority for it: it accepts only exactly
  that certificate, with the handshake signed by its key, and refuses any other before its
  `Hello` (someone in between gets nothing). A plain `ws://` client gets no session from such a
  host. A local network share with a join code stays plain `ws://`: a 20-symbol code has no room
  for the pin.
- Reconnect: a connection that drops after it was live reconnects until you leave, with growing
  pauses (0.5 s, doubling up to 10 s, 12 attempts), then a minute's pause and as many again. A
  server turning a live session away is taken as passing (busy, a limit, a file it couldn't read
  just now) unless it says why in words that are for good: the link, the file or your place in it
  is gone, or the versions can't talk (`FINAL_REFUSALS` in `crates/collab-net/src/join.rs`). Those
  and the host ending the session are final; a first join that can't reach the host fails at once.
  Messages queued while offline go out paced, so they stay within what a server takes from a
  connection.
- Disconnected: while it reconnects, and after it can't go on, the tab shows a red mark and a strip
  across the top of the canvas says so, with **Retry now** (`collab.reconnect`). The tab can still
  be edited. A session you joined that ended stays on its tab with **Try again**, **Save a copy…**
  and **Dismiss** (`collab.leave`). **Try again** joins it in the same tab, as the same client when
  the server still knows it, and what changed since it lost the server goes on top as one undoable
  edit, through the three-way merge of `crates/collab/src/merge.rs`. The same thing changed both
  ways keeps the other person's, and layers a new client can't make aren't sent; in those cases
  your whole version also opens beside it as an unsaved "offline copy", so nothing is lost. A
  session that gets out of step, or a server that no longer knows you, does the same by itself. A
  reconnecting guest sends `Hello.resume` (see Offline and reconnect).
- Upload status (#2945): a session you joined or published says where your changes stand, and
  calls them saved only once the server has confirmed them (a live connection or a saved local
  file says nothing about that). Publishing goes Preparing, Uploading, Waiting for the server to
  confirm, then saved when the server answers with the file's links; an edit is waiting until the
  server orders the batch. The Share popover shows the stage, bytes sent of the total with a bar
  while they go out, the changes the server hasn't confirmed while reconnecting, and when it last
  confirmed everything; a tab whose changes have been on their way for a second shows a thin bar
  and the same line on hover. The desktop app and the MCP server count what the connection writes
  (a large change in 256 KiB pieces, `Sending` in `crates/collab-net/src/net.rs`, reported as
  `Event::Upload`); the browser can't see what its socket has sent and shows waiting instead.
  `collab.peers` reports it as `upload {stage, …}` and `confirmedAt`.
- The browser build joins and publishes to a server (see *Built (the browser client)*); hosting
  needs the desktop app.

*Built* (sharing with a join code; `figcraft_collab::code`, `collab.share`, `collab.join {code}`):

- **Why codes.** An invite link is long and carries a 128-bit secret; a code is what one person
  reads to another. Both kinds use Crockford's base32 alphabet (digits and capitals without `I`,
  `L`, `O`, `U`); reading one ignores case, spaces and dashes and takes `O` as `0` and `I` or `L`
  as `1`. The join field tells the kinds apart by length (anything with `://` is a link).
- **Online** (`collab.share {via: "online"}`, the default): the open file is published to the
  server in Preferences (`pref.publishServer`; built in: `wss://collab.craftapps.dev/`, written
  once, as `figcraft_engine::live::DEFAULT_SERVER`; empty turns online sharing off) exactly as
  `collab.publish` does on a server open to the public, owner token included; the app then asks
  for a code for the edit link and one for the view link (`Admin code`, as the file's owner) and
  shows the edit code, `K7M-2QX-9TD`: **nine symbols, 45 random bits**, a different code per link.
  A joiner's app sends `Resolve {code}` to its own server in Preferences, gets the file and the
  link's token, and joins with them as with the link.
- **The file is its owner's.** Publishing gives the file its first edit and view link and its
  owner token; those stay with the owner, whose app joins with that edit link. Sharing makes three
  more links for others (`Admin createLink`, labelled "Shared (edit)", "Shared (view)" and
  "Shared (comment)") and
  asks for their codes; those are what the popover shows and copies. **Stop sharing**
  (`collab.stop`) revokes these links (`Admin revoke`, as the owner): their codes stop
  resolving ("That code has expired or its sharing was stopped"), the links stop joining, and
  everyone who joined with them is disconnected at once with close code 1001 and "Sharing was
  stopped: the link you joined with no longer works. Your copy stays open", which apps take as
  the session's end (no retries; older apps too). The owner stays connected, the file stays on
  the server, open only to its owner, and the popover offers Start sharing again: new links and
  codes for the same file, nothing published twice. If the server can't be reached, nothing is
  stopped and the app says so. Taking the file off the server is a separate, confirmed step
  (Share ▸ Advanced ▸ Remove from server…, or `collab.manageFile {action: "remove"}`). Closing
  the tab, quitting or `collab.leave` leave the file and its sharing as they are.
- **What the server keeps of a code.** Never the code. It is stretched (SHA-256 of the code under
  a fixed label, then 10,000 more rounds); a hash of the result finds the link, and another is the
  pad the link's token is wrapped with (XOR), so only the code gives the token back. Lookups
  compare every link's hash in constant time. A code goes with its link: revoking the link,
  removing the file or the file expiring ends it, and a newer code for the link replaces it (such
  a code is answered "That code has expired or its sharing was stopped" until the server restarts,
  then "No session with that code").
- **Guessing online.** 45 bits are far fewer than a link's 128, so the server limits tries, on
  every server (private ones too): an address may try 10 codes a minute; 10 wrong ones in a row
  (within 15 minutes of each other) lock it out of codes for 15 minutes, during which nothing is
  looked up for it; and everyone together may get 1,000 wrong an hour, after which codes are
  paused for all until the budget refills (links keep joining). IPv6 addresses count by /64, and
  their /56 and /48 with 2 and 4 times the limits. With 20,000 live codes a guess is right with
  probability about 6 in 10 billion, so the hourly budget gives a chance of roughly one hit in two
  hundred years; an attacker can make codes unavailable for a while, not find one. A copy of the
  data directory lets someone try codes offline at 10,000 hashes a guess: slow, not impossible
  (the files themselves are in that directory, unencrypted).
- **Local network** (`collab.share {via: "local"}`): the app hosts the session itself (as
  `collab.host` on the local network's interface) and there is no server to ask, so the code
  carries what a joiner needs: **20 symbols** (shown in fives), 100 bits: the host's IPv4 address
  (32), its port (16), the session's secret (44) and 8 check bits that catch a mistyped code
  before anything connects. The session's token is that secret (`local-<11 hex digits>`, file id
  `local`), so a local share is protected by 44 bits, not 128: a code is guessed over the network
  at the rate the host accepts connections, which makes 44 bits years of trying, but treat it as
  a secret for the local network, not for the internet. The invite link names the same session.
  Whoever sees the code learns the host's address. The session has three secrets, so three codes:
  the **edit code**, a **view-only code** and a **comment code** (the same address and port, each
  a 44-bit secret of its own, never one of the others). The host welcomes whoever joins with the
  view secret as a viewer (`Access::View`): they see every change and everyone's presence, the
  app makes the file read-only for them, and the session refuses any batch they send anyway, as a
  server does for its view links. Whoever joins with the comment secret is welcomed as a
  commenter (`Access::Comment`), as with a server's comment link: they see every change and
  presence, get the "Can comment" badge and the comment tool, add, reply to, react to and resolve
  comment threads, and the session refuses any batch that changes anything else. The Share
  popover picks which code shows (Can edit / Can comment / Can view, also before sharing starts,
  so the edit code need never be on screen; `collab.share {access}`, whose `link` and `url` are
  the ones that go with the code shown, so a view-only or comment share never hands out the edit
  secret); picking one later changes nothing for who already joined. A host without an IPv4
  address gets no codes and shares its links.
- **Private session** (`collab.share {via: "private"}`, Share ▸ Private): the app hosts the session
  itself for people it lets in one by one, with no server in between.
  - Always over TLS with the session's own certificate, on this machine too, and never with a join
    code: a code has no room for the pin, so a code's join would not be encrypted.
  - Each person gets an invite of their own (`collab.invite {access}`: edit, comment or view): an ordinary
    pinned `wss://` invite link with a 128-bit secret that works for one person, once. The session
    has no link of its own, and its other tokens let nobody in (nor a library connection).
  - A hello with an unused invite **waits**: it is not answered, and nothing of the file is sent.
    The person hosting sees the name given, the address and what the invite allows, and lets them
    in (`collab.admit {request}`) or turns them away (`collab.decline {request}`, which also ends
    the invite). At most 16 people wait at once, two per invite, ten minutes each. Letting one in
    turns away whoever else waits with the same invite. Someone waiting from an address the host
    removed meanwhile is refused instead. A session keeps 256 invites; past that `collab.invite`
    fails. An invite or an answer the session doesn't get to within two seconds fails and is never
    acted on later. A name is shown without the characters that can't be seen, or that turn the
    text around them the other way.
  - **Code to compare.** Both ends of a TLS connection work out the same eight digits from it (the
    exporter, label `EXPORTER-figcraft-session-code`). The host sees the code of who waits; their
    app shows them theirs to read out. Someone who got hold of a leaked link has another connection,
    so another code. A client that shows it says so (`session-code` in its `client_version`), so
    the host isn't told to expect one from an app that can't.
  - **Coming back.** A used invite only brings back the client that came in with it, proven by the
    reconnect secret of its welcome (an id whose secret was forgotten doesn't pass). Removing someone
    ends their invite as well as barring their address.
  - **Older apps.** Nothing here is new on the wire. A client that waits hears a `Pong` every few
    seconds, which every version ignores, so it doesn't count the host as gone (45 s). So 0.19.0 and
    later, which read pinned links, join a private session by pasting its invite where they join a
    network share; they show no code. Earlier versions can't read a pinned link and can't join.
  - **Other networks** (`collab.outside {on}`, Share ▸ Private ▸ Let people on other networks join):
    off until the person hosting turns it on. The app asks the home router (UPnP IGD) to forward one
    TCP port to it, and the unused invites name the router's public address while it does; the
    same invites with the host's own address (`near`) are for people on its network, whom many
    routers don't lead back in from outside. The
    certificate pin, the invite's secret and the lobby hold as before: the router only lets
    connections arrive. The mapping is a 20-minute lease renewed at half of it, and is removed when
    sharing stops or this is turned off; a router that only allows permanent ones gets one, which a
    crash leaves behind. It fails, and says why, when no router answers, the router refuses, or the
    router itself has no public address (the provider shares one between customers).
    Only a router that answers from a local address and describes itself at that same address is
    asked. When two answer and name different public addresses, neither is asked, and the host is
    told which two: any device can claim to be the router. One that is alone in answering can't be
    told apart; it could keep people out, and not read the session or stand in for the host, whose
    certificate the invite pins. Guests need nothing new. Turned off and on again, or sharing stopped and started again
    on the same port, the new request waits until the old one has finished with the router (at
    most 30 seconds; whether or not the router removed the mapping), and news of an earlier request
    is ignored (each is numbered). The address is given out only while the router confirms both the
    mapping and a public address. Once it is lost, the invites name it no longer, before the router is
    asked to close what is left (`private.outside.status` is `asking` until that is done, then
    `failed`). Removal names only the outside port, so the router is asked first
    where that port leads: one that leads to another device by then is left alone. A router
    did what it was asked only when a whole SOAP answer to that request says so, whatever its HTTP
    status. An opening without that word isn't given out and is undone; after a removal without it
    the router is asked whose the port is now. A port is asked for only once the router says that
    nobody has it, and renewed only while it leads nowhere else: some routers let a computer's new
    mapping replace one it had for another program, or one made by hand. A port that a crash left
    open is therefore not used again while it is there; the session gets another one. A router
    that doesn't remove the mapping when asked, or doesn't say whose it is, or never answered the
    request to open it, is reported
    (`private.outside.status` `kept`, with the router's address and the port): the
    port may still be open there, though an invite and the host are still needed to get in.
    Stopping doesn't wait for the router; quitting the app does, at most 8.5 seconds, also for a
    port turned off just before. One it still kept, or gave no word on by then, is told at the
    next start. A router is asked only for ports 47901 to 47916, and no session on the network
    listens on one of those, private or not: it is refused when `port` names one. While other networks
    are let in, a private session has a second listener, on the first of them that is free, beside its
    own port, and only at the address the router leads to. It closes when this is turned off, when sharing stops, and when the router says the port
    isn't open. So a port left open by this session, an earlier one, a crash or another window leads
    to nobody, or to a session that is open to other networks itself. When it closes, whoever came
    in that way and was let in stays in the session; whoever still waits, or hasn't said hello yet,
    is turned away, and their invite stays valid. When a renewal fails, the mapping is removed
    before the listener closes: its port may be another session's a moment later. Which ports
    routers kept is one list for all sessions: a port that another session opens again is no
    longer reported.
  - Not there: hole punching or a relay for hosts whose router can't do that (a VPN or a port
    forwarded by hand still works), and PCP or NAT-PMP. The browser can't join (it can't pin a
    certificate).
- **In the browser** a code joins like a link (the page asks the server over its own WebSocket,
  then opens the session's); it shares online through the server in Preferences as the desktop
  app does, and not on the local network (a page can't listen).

*Built* (your online files; `figcraft_engine::online`, `collab.files`, `collab.openFile`,
`collab.forgetFile`, `collab.manageFile`):

- **What is recorded, and where.** When a file reaches a server without the server's key
  (`collab.share` online, `collab.publish` on a server open to the public), the server's `hosted`
  answer carries its owner token, once. The app records the file with the preferences, per user
  and never in a document: the server's address (without a query), the file's id and name, the
  owner token, the owner's own edit and view links, when it was put there and last opened here,
  and the links and codes others join with while it is shared. At most 200 files, most recently
  opened first; recording another drops the one opened longest ago. The preferences are saved at
  once when the list changes, so a crash doesn't lose a token. A file published with the server's
  key has no owner token and is the operator's to manage: it isn't recorded.
- **The token is a password.** It is stored on this computer only (the desktop app's preferences
  file; the browser build keeps only your name across reloads, so a token it gets lasts as long as the page), is never logged, and no
  command result, summary or `ui.inspect` carries it or the owner's own links: `collab.files`
  says `hasOwnerToken: true`. The record's debug output leaves the secrets out. A session opened
  from a record holds no token either (`published.owner` is null there): requests that need it
  read it from the record. What is read back from the preferences file is validated entry by
  entry (addresses, ids, links, lengths, control characters); junk is dropped without costing
  the other preferences.
- **Opening one again** (`collab.openFile {file, server?}`): the app joins with the owner's edit
  link in an ordinary `Hello`, so reconnects and sync are a guest's, and the session is marked as
  the owner's of that server file: `collab.stop` and `collab.share` there stop and start its
  sharing with the recorded token, exactly as in the session that published it. A file that is
  open already comes to the front instead.
- **After a crash, nothing is lost** (`collab.recoverFile`, the desktop app's recovery). The
  recovery copy of a recorded file has a note written after it: the server, the file, and the
  app's `resume` there when the copy was made, including its last sequence number; so the copy is that confirmed state plus the app's own unconfirmed changes. The next start
  joins the file as its owner with that `resume`, its `seq` set past any real one so the welcome
  carries the whole document, and keeps the copy until the file arrives. If the resume succeeds,
  the sync client numbers its batches after the
  last one the server processed for that id (`Welcome.processed`), so they aren't taken for
  repeats. Then the copy is compared with the server's document (the same diff an edit syncs as):
  nothing differs: the copy goes; it differs, the app is the same client and the server's
  sequence number is the one in the note (nothing else changed there, so the difference is exactly
  what never arrived): it is applied on top as one edit, "Recovered changes", sent to everyone and
  undoable; anything else (others changed the file meanwhile, the server no longer knows the
  client and would refuse its layer ids, a view link): the copy opens beside the file as
  "<name> (recovered copy)", untouched, and a message says so. A file that can't be joined
  (offline, refused) opens its copy as an unsaved document, as any recovery copy; the record
  stays. The old copy is removed only after the outcome, once the new run has made its own copy
  of what it became. Recovery copies are written at most every ten seconds, so the last seconds
  before a crash are covered only when the server confirmed them.
- **What became of them** (`collab.files {refresh: true}`): one `OpenHosting` connection per
  server that names no file, then one `Admin owned` with every file recorded on that server.
  A file the server answers `null` for shows as gone (removed or expired) and can be cleared; a
  name changed elsewhere is taken over; share links that are no longer among the file's links
  mark it as not shared. Nothing is asked until the list is opened (Home ▸ Online) or refreshed
  by a command. A server that can't be reached, or is older than the request, leaves the records
  as they are and is reported beside them (`problems`).
- **Managing from the list.** `collab.manageFile {file, action}` takes the server and the token
  from the record when they aren't given: `share` makes new links and codes for others, `unshare`
  revokes the recorded ones (as `collab.stop` does in a session), `rename` renames the file on the
  server and in the record, `remove` deletes it from the server, drops the record and ends a
  session open on it (the copy stays open). `collab.forgetFile` drops the record only: the file
  stays on its server until it expires, and can't be managed from this computer again.
- **Asking opens nothing.** `Admin owned` reads the files' descriptions only: it doesn't count as
  opening a file, so looking at the list never postpones a file's expiry. Each pair is checked
  like an owner token on `OpenHosting` (its SHA-256 against the stored hash, in constant time).

*Built* (the team list; `figcraft_engine::team`, running it: [`server.md`](server.md#the-team-list)):

- **Listing.** On a server whose operator set `team_files`, `Admin team` on an `OpenHosting`
  connection that names no file (or a managing one) answers `AdminReply::Team {web, files}`: the
  files that have a link with a join code now (a link of their own, not a team link), each as a
  `FileInfo` with the list's access, most recently changed first, at most 500, and the address of
  the browser build (`web_url`). A server without a list answers `Failed`; one older than the
  request can't read it. `collab.files {refresh: true}` asks the server in Preferences (not the
  public server the app ships with), after the owned files.
- **Joining.** A team list link names the server and the file, `figcraft://join?server=…&file=<id>&team=1`
  (`Lookup::Team` in `Invite::parse_join`). The guest's first connection sends `ResolveTeam
  {file}` instead of a hello; the server makes the file's team link the first time (access from
  `team_files`, label `Team (<access>)`, its token kept in `links.json`) and answers `Resolved
  {file, token}` as for a join code, then the join goes on with that token on a new connection,
  in the desktop app and the browser alike. A file that isn't listed, or a server without a list,
  is `Refused` with the reason; an answer naming another file than the one asked about is taken
  for none.
- **Publishing to the list.** With `team_publish` (only beside `team_files = "edit"`, never with
  `open_publish`), `Admin publish` on an `OpenHosting` connection without the key answers
  `AdminReply::Hosted` with an owner token and no expiry, and marks the file `team` in its
  `meta.json`: it counts as shared for the list, its team link and admission until it is removed,
  and the idle sweep skips it. `Hosting` then says `open: true` with `idle_secs: 0`, so apps publish
  and share there as on an open server; no message changed. Without the setting the request is
  refused as before.
- **Revoking.** Revoking a link (`Admin revoke`) that leaves the file without a coded link revokes
  its team links too, in the same answer (`Handled::revoked` names every link revoked), so whoever
  joined with one is disconnected. Admission refuses a team link while the list is off, gives
  another access, or the file isn't shared, whatever `links.json` still holds, and the server
  removes such team links when it starts.

*Built* (document sync between apps):

- The host's session runs the core's `Server`, seeded with the document it shared; the host's
  window is a `Client` of it like everyone else (it joins through the hub, without a socket), so
  its own edits go through the same ordering. A guest's welcome carries the whole document
  (pages, layers, styles, variables, images): it opens as a new tab, the guest's own files stay
  open, and leaving keeps it as a local copy.
- The engine syncs one open document per session (`Live::doc_uid`). Every command, group of
  commands or gesture on it is diffed against the client's view into one batch
  (`ClientMsg::Changes`) that is one step of the user's undo history (`Session::record`); a gesture
  (a drag, a resize) is sent once, when it ends, and nothing is sent while a version or a live
  text preview shows (anything changed outside a command goes out at the next frame, not
  undoable). Batches the server orders (`Changes`, `Reject`) go through
  `Client::receive` with the engine's recompute hook, and the resulting document is installed with
  `Session::apply_remote`, which keeps your selection, page and view and never adds an undo step.
  Batches that arrive during a gesture wait for it to end. New layers take ids in the client's
  space (`client_id << 32 | counter`). Closing the session's document leaves the session. Revert to
  saved (`file.revert`) is refused while the document belongs to a session, including publishing,
  reconnecting and hosting before the welcome. Refusal keeps the document, previews and session
  unchanged; leave the session first to revert the local file.
- Each applied batch wakes the window (the inbox calls `request_repaint`); nothing runs while
  nobody edits or moves.

*Built* (the browser client):

- The web build's link speaks the same binary messages through the browser's WebSocket API
  (`web-sys`, binary frames as `ArrayBuffer`). Its connection logic is a target-independent state
  machine (`crates/collab-net/src/driver.rs`) that mirrors the native guest: hello on open
  (resuming as the same client after a drop), presence held until the welcome and changes made
  for an earlier connection dropped (the sync client sends them again once caught up), presence throttled to about 30 updates a second
  (latest wins), a `Ping` after 15 s without sending (browsers don't expose WebSocket ping frames;
  the host answers `Pong`), a connection silent for 45 s counted as dropped (5 minutes before the
  welcome: it carries the whole document as one message, which a large file on a slow link takes
  a while to download, and nothing counts as heard until it is complete), reconnects with the
  same growing pauses after a live connection drops, refusals and the end of the session final,
  and a first join that can't reach the host failing at once. The browser layer only feeds it the
  socket's events and one `setTimeout` for its next deadline, and every arrival wakes egui
  (`request_repaint`): an idle session draws nothing. The machine is tested natively against a
  scripted socket and against a real host over loopback.
- The page runs on one thread: sockets, callbacks and timers live in a thread-local table and the
  engine's link (which must be `Send`) holds only the session's number and its inbox.
- Hosting stays desktop-only (a page can't listen on a socket); the Share popover in the browser
  says so and offers only joining, and `collab.peers` reports `canHost: false`.
- **Mixed content.** A desktop-hosted session is plain `ws://`, or pinned `wss://`, which a browser
  can't check (it refuses such a link and says to join from the desktop app). Browsers block `ws://` from a page
  loaded over `https://`, except to this machine (`127.0.0.1`, `[::1]`, `localhost`), so an https
  page refuses other hosts up front with a message instead of failing obscurely. To join from
  other machines, serve the web build over `http://` on a trusted network (locally:
  `python3 -m http.server 8767` in the built site, then `http://localhost:8767/` or the machine's
  LAN address), or use `wss://` links of a `figcraft-server` behind a TLS reverse proxy (the
  browser opens them; see *Built (the standalone server)*). Some browsers also ask before a public
  site may reach private network addresses.

*Built* (the standalone server, `apps/figcraft-server`; running it: [`server.md`](server.md)):

- **One hub for both hosts.** The app's session host and the server run the same hub
  (`crates/collab-net/src/hub.rs`): the listener, a reader and a writer thread per connection,
  and one thread owning a core `Server` per open file. What differs sits behind a `Backend`: which
  hellos it admits and with what access, where a file that isn't open comes from, what it keeps
  of the changes, and the managing connections. The app's backend has one file and its session
  token; the server's is its data directory. Hellos carry the token to the backend, which checks
  it; the sessions themselves keep no secret.
- **Files and share links.** Each file has links, each with an access (`edit` or `view`), a label
  and a 128-bit token stored only as its SHA-256 hash (compared in constant time). A hello names
  the file and a link's token; the server joins it with that link's access (`Server::join_as`). A
  viewer gets every change and everyone's presence and sends its own presence; each batch it
  sends is refused (`Reject`, "you can only view this file") and rolled back. Revoking a link
  (people in the file are told as when a host stops: close code 1001 with the reason, final)
  (or removing a file) disconnects whoever joined with it, with the reason; the link no longer
  joins.
- **Links** name the server's endpoint: `figcraft://join?host=<host:port>&file=…&token=…` for a
  plain `ws://` endpoint at `/`, `figcraft://join?server=<ws(s)://host[:port][/path]>&file=…&token=…`
  for any endpoint (TLS, a path behind a proxy), or `ws(s)://…?file=…&token=…`. The desktop app,
  `figcraft-cli` and the browser all open `wss://`: natively through rustls (ring, Mozilla's root
  certificates compiled in, the operating system's certificate store unless
  `FIGCRAFT_NO_SYSTEM_ROOTS` is set, plus any authority in the PEM file `FIGCRAFT_CA_FILE` names), always
  verifying the certificate; the browser through its own WebSocket.
- **Managing files.** A connection that opens with `Manage {key}` instead of `Hello` sends
  `Admin` requests: publish a document (its snapshot) as a new file, which returns an edit link
  and a view link; list files and links; make and revoke links; remove a file. The server key is
  128 bits in the data directory. The server's command line (`figcraft-server files|links|key`)
  uses the same requests when a server is running on the directory, else it changes the directory
  itself (one process holds it at a time: an OS file lock).
- **Publishing from the app.** `collab.publish {server, name?}` (File ▸ Publish to server…)
  uploads the open document over a managing connection, then joins the new file with its edit
  link on the same connection thread; the tab becomes the session's synced document (read-only
  until the welcome arrives, its undo history per person after) and `collab.peers` reports
  `published {server, file, name, edit, view}`.
- **Persistence.** Each open file's server keeps a journal of what changes its lasting state
  (`Server::journaling`: client ids handed out, accepted batches, refused batch ids); the store
  appends it to the file's log and syncs it once per burst of messages, before the hub sends what
  the server said, so a confirmed edit is never lost to a crash. A restart restores the last
  snapshot (`Server::restore`) and replays the log (`Server::replay`; entries already in the
  snapshot change nothing, a log that stops making sense is cut there). Compaction writes the
  next generation's snapshot (`Server::state`) and an empty log of that generation (a log of an
  older generation is from a compaction cut short and is ignored), after 1,000 entries or 16 MiB
  of log, when everyone leaves (the file is then closed) and when the server stops. Snapshots and
  logs carry CRC-32 checksums; writes go to a temporary file that is flushed and renamed.
  Damaged files are skipped and reported at startup, never deleted; a damaged log end is dropped.
- **Restarts.** A stopping server closes connections with code 1012 (service restart), which
  clients take as a dropped connection: they reconnect with their usual backoff and resume as the
  same clients (the session id, client ids and log come back with the file), sending what they
  made meanwhile. The app's session ending (code 1001) stays final.

*Built* (team libraries on the server; using them: [`server.md`](server.md#team-libraries)):

- **A library connection.** A connection that opens with `OpenLibrary {file, token}` (checked like a
  hello's token, so any share link of the file opens it with that link's access) sends `Library`
  requests: fetch the file's library unless the client has that version (`have`), publish a new
  version (edit links only), or read the usage reports. Requests are one-shot: the app opens a
  connection, asks and closes it.
- **What is kept.** The published library a library file holds (manifest and snapshot with
  per-asset versions) travels as a small `.figcraft` archive holding only it. The server reads it
  in full with the limits a library file is read with, requires the file's library id once one is
  kept and a newer version, then writes it beside the file in a file of its own
  (`library-<version>.bin`, atomically) and only then records id, name and version in the file's
  description, so a failed write or a crash in between leaves the previous version served whole;
  the previous version's file is deleted after. Publishing from the app first fetches the
  server's version and publishes the next one from it, so per-asset versions continue whoever
  published last; a race is refused and the next publish follows.
- **Using it.** A file enables the library with the link in place of a library file's path
  (`LibraryLink::path`), so placing, styles, variables and updates work as for library files. The
  engine never opens a socket: commands ask the app's network link and wait (a few seconds at most
  when the server can't be reached); the Assets panel asks in the background (`have` set, so an
  unchanged library costs a few bytes) when it opens and every 30 seconds, and the answers arrive
  like other session events. The last library fetched stays in use while the server can't be
  reached.
- **Update notices.** When a publish succeeds, the server looks at every open file whose document
  enables a library whose link names the published file, and sends
  `LibraryPublished {library, version}` (`library`: the id the document gives it) to the clients in
  it whose hello announced `library-notices`. Such an app fetches that library at once in the
  background, when it is one you added or checked and is older than `version`. Older clients are
  sent nothing new, and against older servers the 30-second check finds the update as before.
- **Usage.** Each fetch carries the asking file's name and its instances of each library component;
  the server keeps the latest report per file name (`usage.json`, rewritten only when it changes,
  capped) and answers `usage` with them. `library.usage` adds them up with the components' names.
  After the fetch, a file that has detached instances of the library's components sends
  `reportDetached` with its counts; the server keeps them beside the file's usage report (in the
  same `usage.json` entry, capped the same way) and answers `detached` with them. It sends
  `reportInserted` the same way with the instances it has inserted (placed, pasted or duplicated,
  not those nested in another instance; an instance swapped to a component, or one added to an
  instance's slot, which counts the added component and not the one holding the slot). What either total grows past that file's highest counts
  in the current week, a Monday at 00:00 UTC, over all files (`actions.json`, a year of weeks,
  capped), and `actions` answers with those weeks. A file that holds copies of the library's
  styles or variables sends `reportAssets` with how many of its layers use each (at most 250 of
  each kind, the most used first; none is a report too, so a file that stops using them stops
  counting); the server keeps the latest in the same `usage.json` entry and answers `assets` with
  them. It sends `reportAssetActions` with its totals of inserted and detached styles and variables,
  counted over the weeks as for components (`asset-actions.json`), and `assetActions` answers with
  those weeks (`component` is the style's or variable's id). A variable mode the file sets on
  its layers is counted among the variables in both reports, under `mode:` and the first 24 hex
  digits of the SHA-256 of its collection's id and its own, joined by a newline (the library's
  snapshot names it); servers keep it as they keep a variable. The variants are appended to the enums, so the older messages keep their bytes; an older server refuses the new
  requests, and the app ignores that.

*Built* (the plugin directory; operating it: [`server.md`](server.md#plugin-directory), publishing and
installing: [`plugins.md`](plugins.md#plugin-directories)):

- **A plugin directory connection.** A connection that opens with `OpenPlugins {key}` lists and
  fetches plugins with no credential at all, and publishes or unpublishes them when `key` is the
  server's (a wrong key is refused like a managing connection's). Requests are one-shot, like a
  library connection's. A server older than the directory can't read `OpenPlugins` and refuses the
  connection; the app says the server has no plugin directory.
- **What travels.** A plugin bundle: a magic number, then length-prefixed parts (the manifest's
  JSON, the module, up to 32 named assets), uncompressed, so nothing expands beyond the bytes sent.
  Its SHA-256 names it on the server (`plugins/<sha256>.bin`) and in every entry; the app checks a
  download against it before decoding anything.
- **Checks.** The server decodes a published bundle within its size cap, parses the manifest
  (refusing a plugin API it doesn't run), requires a version of 1 to 4 numbers that is newer than
  the one kept, compiles the module without running it (only the sandbox's imports allowed) and
  checks the asset names; the app checks the same again after the hash. Fetches share a budget of
  bytes per second on the server, so many downloads at once are turned away instead of queued.

*Built* (open hosting: a server open to the public; running one: [`server.md`](server.md#running-a-public-server)):

- **Who the client is.** The hub knows each connection by its client's address: the socket's peer,
  or behind the configured reverse proxy (`trusted_proxy`) the last address of its
  `X-Forwarded-For`; an IPv6 address counts by its /64. The transport caps connections per address
  (counted once the WebSocket handshake names the client, and a direct client's connections still
  in their handshakes, with the same cap); the server's backend refuses blocked
  addresses and limits new connections, messages and publishes per address with token buckets in a
  table of at most 10,000 addresses. A connection opened with the server key is exempt.
- **Publishing without the key.** `OpenHosting` then `Admin publish`: the server checks the
  per-address and global caps, keeps the file with a new owner token (128 bits; only its SHA-256 is
  stored, beside the address it came from) and answers `hosted` with the links, the token and the
  expiry. The app publishes this way when the address has no key and joins the file with its edit
  link as for a keyed publish (`collab.publish`); `collab.serverInfo` asks first and
  `collab.manageFile` uses the token later.
- **Expiry.** A file published without the key expires once nobody opened it for the idle time:
  its description records when it was last opened (on open and when everyone leaves), the server
  deletes expired files at startup and every ten minutes (never one that is open), and `Hosting`
  tells everyone in a file its date.
- **Reports and blocks.** `Report` from anyone in a file is kept in `reports.json` (the last 1,000)
  with the file, the link the reporter joined with and their address; blocking an address
  disconnects its connections and is kept in `blocked.json`. Both are the operator's to read with
  the server's command line.
- **Resources.** Open to the public, a message is at most a file's size (checked while it is read),
  a batch a file has no room for is answered with a `Reject` carrying the reason (no fixes: the
  client rolls it back), the bytes queued for a client and for all of them and the bytes waiting
  for the hub thread are capped (past them a connection is dropped), one-shot request connections
  leave an eighth of the connections to sessions, and when a file's log can't be written nothing
  of it is confirmed: everyone in it reconnects with close code 1012 and sends again what wasn't
  confirmed. Revoking a link or removing a file also cuts library connections that used it.
- **Uptime checks.** A plain `GET` of a path ending in `/healthz` on the session port is answered
  `200 ok` (the request line is peeked at before the WebSocket handshake, which goes on untouched
  otherwise).

*Built* (opening invite links):

- The desktop app takes an invite link on its command line (`figcraft "figcraft://join?…"`): once
  the window is up the Join dialog opens with the link filled in, and the app joins
  (`collab.join`) only when the person confirms with Join or Enter, since a page or a message can
  also open such a link. Other arguments are files, as paths or `file://` URLs.
- **Windows**: the app registers itself per user as the opener of `figcraft://` under
  `HKEY_CURRENT_USER\Software\Classes\figcraft` (no administrator rights): the scheme, its icon
  and `"<figcraft.exe>" "%1"`. Preferences ▸ Collaboration ▸ **Open invite links in FigCraft** (and
  `collab.registerLinks {on?}`) turns it on or off; it defaults to on for installed builds, which
  register on first run, and off for builds from source (inside a Cargo build directory, or debug
  builds), which leave any registration alone. Turning it off removes only this copy's
  registration. The registry sits behind a trait, so tests use a fake.
- **macOS**: the bundle declares the scheme (`CFBundleURLTypes`), so links open FigCraft. The
  link arrives as a GetURL ('GURL') Apple event rather than on the command line, both at launch
  and to the app already running; `fmv-macos-events` (0.2) hands it over and the link goes where
  a link on the command line goes (#960).
- **Linux and FreeBSD**: the desktop entry declares `x-scheme-handler/figcraft` and passes URLs
  (`%U`); the app takes the link from its command line.
- On Windows and Linux an app that is already running doesn't receive the link: a second window
  starts and shows the Join dialog. On macOS the running app receives it and shows the dialog.

## Offline and reconnect

*Built* (`Client::{disconnect, reconnect}`, the server's log, the guest's connection in
`crates/collab-net`, the engine's live session). On a dropped connection the client keeps
editing locally, queues batches, and on reconnect sends `Hello` with its last confirmed `seq`; the
server replies with the missed changes, then the queued batches are sent (they may be partly
rejected if their objects were deleted meanwhile).

Decisions, as built:

- **Same identity.** `Hello.resume` carries `session`, `client_id`, `seq` and the nonzero `secret`
  from `Welcome`. `seq` is the last sequence number the client applied. The session id must match.
  The server must still recognize the client id as one it issued. If the server has a live secret
  for that id, the secret must match. A successful resume can replace a stale connection.
  After a restart, a disconnected id with a saved verifier requires the matching secret.
  For a disconnected id without a verifier, the first eligible resume sets its secret.
  A journal entry that issued an id carries the digest of its secret, so journal replay restores a
  verifier for it too; an entry written before that carries none, and its id keeps the first-comer
  rule. A failed resume does not claim the old id.
  If the join succeeds as a new client, the client starts from the snapshot and is told how many
  unsent changes it could not keep.
- **Catch-up.** The server keeps a log of accepted batches (`Limits::max_log_batches`, default
  10 000, `max_log_changes`, default 1 000 000, and `max_log_bytes`, default 64 MiB, which a
  desktop host uses as they are and `figcraft-server` takes from its `max_log_mb`). If every batch
  after the client's sequence number is still in it, the welcome carries them (`CatchUp::Delta`);
  otherwise the whole document: `CatchUp::DeltaSnapshot` for clients whose hello announced
  `delta-snapshot` and `design-review` (Kahn `(parent, source)` topological order, exact
  value-checked mirror deltas, deduplicated `VectorNetwork` table, cached per `seq` on the server
  up to 16 MiB compressed; breaking `FieldDelta` additions bump the version/capability word),
  `CatchUp::Packed` (`message::pack` / `unpack`: deflate at its fastest level on the hub's thread)
  for older clients that announced `packed`, and uncompressed `CatchUp::Snapshot` for the oldest
  clients; for clients that announced `image-cache`, any of these without the bytes of its
  content-addressed images, inside `CatchUp::Lean` (see *The image cache*).
- **What happened to the batches in flight.** The server remembers per client the last batch id it
  processed and the latest refused ids (at most 1 024). Batches up to that id that the catch-up
  doesn't confirm were refused (the user is told); the others are sent again, in order, keeping
  the sequence number they were made on. Batches the server confirmed but whose echo was lost are
  confirmed by the catch-up and never sent twice.
- **Undo across a gap.** With a delta, the missed batches mark the steps they conflict with exactly
  as they would have live. With a snapshot, which batches came from others isn't known: a step
  keeps a value only if it is still the one the step wrote (someone else setting exactly the same
  value can't be told apart). An undo or redo lost in flight is made again from the caught-up
  state, treating what others wrote meanwhile as later than the step.
- **Over the network.** The guest's connection keeps what it needs to resume from the messages it
  reads (the session id, client id and secret from `Welcome`, and the last sequence number applied) and sends it in the next
  `Hello`; the engine takes the connection's "reconnecting" status as the client going offline and
  the next welcome as its catch-up, in order with the batches before it. What the engine sent for
  a dropped connection is not carried over (the client sends again what the server didn't get),
  the server ignores a batch id it already processed (a copy sent twice around a reconnect), and
  the host's hub hands a resumed client id from its stale connection to the new one.
- **Session state.** `Server::state` returns what a server needs to carry on after a restart
  (`SessionState`: snapshot, sequence number, session id, client-id counter, the clients that can
  reconnect and what was done with their batches, deleted ids, the log), as one serde value; the
  standalone server stores it as each file's snapshot, with a journal of the changes since
  (`Server::journaling`, `Server::replay`).
  The snapshot stores a server-only verifier for each issued id that has one. It does not store
  the resume secret. With no verifiers, the writer uses format 1 if both stroke fields are empty.
  It uses format 2 if either stroke field has entries and there are no verifiers. Format 2 stores
  the main stroke records first, then the branch records in `(base, head)` order. With a verifier,
  the writer uses format 3. The verifier map follows both stroke fields. Older servers that read
  only formats 1 and 2 cannot open format 3. The journal still uses format 1.

Tests: random sessions where clients drop and come back mid-session converge, with the default log
and with logs short enough that long absences fall back to snapshots; targeted tests cover a lost
echo, a batch refused while offline, a long absence, an unknown client and a restart from the
saved state.

## Agents, MCP and the CLI

Everything stays a command: `collab.share`, `collab.host`, `collab.join`, `collab.publish`,
`collab.leave`, `collab.peers`, `collab.follow`, `collab.files`, `collab.openFile`,
`collab.forgetFile` and `collab.manageFile` are ordinary commands, so the CLI, the control channel and MCP can
host, publish and join sessions and manage the files they put online; an agent can be a participant with its own cursor.

*Built*: the desktop app (control channel) and the MCP server's headless session (`figcraft-cli
mcp`) both have the network link installed; `collab.join` returns at once with status
`"connecting"` and `collab.peers` tells when it is live (or why it failed) and who is typing in
which text layer. Sessions are per document there too: the commands are about the active
document's session (`doc.switch` changes it) and `sessions` in `collab.peers` lists them all. An agent's pointer is `collab.cursor {x, y}`; it can chat next to it
(`collab.cursorChat {text}`) and spotlight (`collab.spotlight`). The one-shot CLI (`figcraft-cli run`) has no link: there the commands say
live sessions aren't available.

## Security

The server validates every change (types, ranges, the same caps the engine applies to commands,
tree rules, message size limits) and never trusts client-computed data. The server and client
parsers are fuzzed like the file importers. Sessions bind to all interfaces only when the user
chooses to share on the network; the default is the invite link with a random token.

*Built* (transport and host), and the threat model it assumes:

- **Who can connect.** By default the host listens on 127.0.0.1: only programs on the same
  machine can reach it. With "Share on the local network" it listens on the LAN interface's address
  (not on all interfaces), and anyone who can reach that address and port can open a connection;
  joining then needs the token. Untrusted networks (public Wi-Fi) are where not to turn it on; the
  popover says who can join.
- **The token.** 128 bits from the operating system's random number generator, URL-safe base64,
  new for every session (stopping and starting again invalidates old links). It is compared in
  constant time (the hub's backend). It is in the invite link by design, so whoever holds the link
  can join until the session stops: share it like a password. It never travels in the WebSocket
  request (the path is `/`), so proxies don't log it; FigCraft never logs it (logs name addresses
  and ports only), and errors about links never echo the link. A host reachable from other
  machines serves pinned TLS (above), and so does a private session, whose invites alone let nobody
  in: the person hosting does. A share with a join code, and a host on this machine only,
  are not encrypted (`ws://`): on a shared network, others on the path could read a code share's
  presence and token, so use a trusted LAN or a VPN for those; TLS for a `figcraft-server` comes
  from a reverse proxy in front of it.
- **Limits.** At most 64 open sockets (joined or not) and the core's 256 people; a connection must
  finish the WebSocket handshake and say hello within 10 s, and one silent for 45 s is dropped
  (clients ping every 15 s; the desktop app doesn't count the host's silence while it is still
  sending a change, which on a slow link can take longer, nor for up to 45 s after, #1382);
  client messages are at most 16 MiB (what the host sends keeps the core's 64 MiB cap: a welcome carries the whole document); a client sending more than 100
  messages a second on average (bursts of 400) is disconnected, and so is one whose 1,024-message
  outgoing queue fills (it can't keep up); names are cut to 64 characters without control
  characters; presence numbers must be finite and selections are cut to 10,000 ids; signals are
  at most 1 KiB, chat 100 characters without control characters, 20 a second (bursts of 40,
  the rest dropped), and only known kinds are passed on.
- **A hostile host or server.** A client keeps track of at most 4,096 other people (their presence
  waiting for the UI, the people a connection has seen, the session's list of who is here); past
  that, someone new is left out with a logged warning, and someone leaving makes room. Events
  waiting for the UI are capped at 10,000 (document batches excepted: dropping one would end the
  session). The session core remembers at most 262,144 deleted layer ids for undo, forgetting the
  lowest first; undoing the delete of a forgotten layer outside your own id space is refused.
- **Malformed input.** Anything that isn't a binary message of the current wire version that
  decodes in full is answered with `Refused` and a close; the first message must be `Hello` (for
  this file) or, on a server, `Manage`. The invite parser and the host's reader are fuzzed
  (`crates/collab-net`), and so are the server's readers of its own files and its port
  (`apps/figcraft-server`).

*Built* (the standalone server), and what it adds to the threat model:

- **Who can connect.** Whoever can reach the server's port (127.0.0.1 by default; the operator
  chooses an interface or a reverse proxy). Joining a file needs one of its link tokens; managing
  files needs the server key. There are no accounts: a link is a bearer secret for one file and
  one access level, so share it like a password and revoke it when it leaks; the server key is
  the administrator's and should stay with trusted people.
- **Secrets at rest.** Link tokens are kept only as SHA-256 hashes, so a copy of the data
  directory can't be used to join (the documents themselves are in it, unencrypted). The server
  key is plain text in the data directory (owner-only on Unix): reading the directory already
  gives every file. A lost link can't be shown again; revoke it and make a new one.
- **View access is enforced by the server**, not by the app: a viewer's batches are refused
  whatever client sends them; the app's read-only state is for clarity.
- **Abuse limits.** On top of the transport's: at most `max_files` files, `max_file_mb` per file
  (a publish over it is refused), `max_links` links per file, `max_people` per file and
  `max_connections` sockets. Open to the public, per address too: connections at once and a
  minute, messages a second, publishes an hour, files and MiB kept, and `max_total_mb` for
  everyone; refusals say which. Spoofing `X-Forwarded-For` does nothing unless the connection comes
  from the trusted proxy.
- **Open hosting** gives anyone who reaches the server the right to publish (within those limits),
  to report a file they are in, and with an owner token to manage that one file and to ask what
  became of it (`Admin owned`: a wrong token and a missing file are answered alike, so the request
  tells nothing about files someone doesn't own; it counts against the address's message limit
  like any other). Everything else
  (listing files, other files' links, reports, blocks, the plugin directory's publishing) needs the
  server key. Files are not end-to-end encrypted: the server reads what it keeps, and so can its
  operator.
- **Join codes** are weaker secrets than links by design (45 bits online, 44 on the local
  network): online they stand on the server's limits on wrong codes, locally on how fast a host
  takes connections (see *Sharing with a join code*). A code is never stored, logged or sent back
  after it is handed out; it travels only in the first message of a connection, never in the
  WebSocket request. Anything that needs a stronger secret shares the link.
- **TLS.** None in the server: a reverse proxy terminates it (Caddy and nginx examples in
  `packaging/server/`, deployment in [`server.md`](server.md#deploy-on-a-linux-server)); clients
  speak `wss://` to the proxy. Tokens and keys are never in the
  WebSocket request (only in the first message), so proxies don't log them, and the server logs
  file and link ids, never secrets.
- **Not yet**: accounts and per-person permissions, audit logs, encryption at rest, end-to-end
  encryption.

## Implementation plan

1. **Core (no networking):** client-scoped ids, the object/property model over `Document`, diff
   after a command → `Changes`, apply `Changes`, fractional positions, server-side validation and
   ordering as a pure library (`crates/collab`, layer 2: it depends on the document model only;
   the engine depends on it for the recompute hook and `collab.diff`, which shows the batch an
   edit syncs as), and a randomized N-client convergence test with an in-memory transport.
   **Done.**
2. **Transport + embedded host:** WebSocket server/client (native), the binary encoding, the
   `collab.*` commands, Share / Join UI, live cursors, selections, avatars and follow.
   **Done** (`crates/collab-net`, layer 6 beside the UI: blocking `tungstenite` with a reader and
   a writer thread per connection, no async runtime; the engine holds the live state and the sync
   client and reaches the network only through the `LiveLink` the app installs).
3. **Per-user undo**, reconnect and offline queueing, rejection handling, presence for text
   editing. **Done** (the core's client and server, the engine's live session, the guest's
   resuming connection), followed by client-scoped ids for document-level objects and remote text
   carets on the canvas.
4. **Browser client** (WebSocket through `web-sys`). **Done** (the web build joins
   desktop-hosted sessions and publishes files to a server, #917; `figcraft://` links open the desktop app's Join dialog).
5. **Standalone `figcraft-server`** with persistence, compaction, share links and permissions.
   **Done** (`apps/figcraft-server` on the shared hub; edit and view links, the server key,
   publishing from the app; see [`server.md`](server.md)), followed by open hosting for a public
   server (owner tokens, limits per address, idle expiry, reports and blocks), by sharing with
   join codes (online through the server, or carrying the host's address on the local network)
   and by your online files (the app remembers what it owns and opens it again as its owner).
6. **Accounts**: people signing in, per-person permissions, teams and projects.
