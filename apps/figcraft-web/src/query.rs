//! The page's URL: the invite link or the prototype file its fragment names, and the flags its query
//! sets; and the server the page names for itself.

/// The invite link in `#join=<link>` (`fragment` is `location.hash`, with or without its `#`), still
/// escaped. The fragment, unlike the query, never leaves the browser, so the link's secret stays out
/// of the web host's logs and `Referer` headers. `join` takes the rest of the fragment, so a pasted
/// `figcraft://join?host=…&file=…&token=…` keeps its own `&`s. Anything longer than an escaped invite
/// link can be is ignored; what is left is checked by `collab.join` like a link the desktop app is
/// opened with.
pub fn join_link(fragment: &str) -> Option<&str> {
    // An invite link is at most 2 KiB; every byte of it escaped is three.
    const MAX: usize = 3 * 2048;
    let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
    let start = if fragment.starts_with("join=") { 0 } else { fragment.find("&join=")? + 1 };
    fragment.get(start + "join=".len()..).filter(|link| !link.is_empty() && link.len() <= MAX)
}

/// The invitation to a team in `#team=<the app's invitation link, escaped>` (`fragment` is
/// `location.hash`, with or without its `#`), still escaped: the Join a team dialog opens with it
/// filled in, so joining stays the person's choice. Like a join link, it never leaves the browser.
/// Anything longer than an escaped invitation can be is ignored.
pub fn team_link(fragment: &str) -> Option<&str> {
    const MAX: usize = 3 * 2048;
    let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
    let value = fragment.split('&').find_map(|entry| entry.strip_prefix("team="))?;
    Some(value).filter(|link| !link.is_empty() && link.len() <= MAX)
}

/// The prototype file `#present=<file>&start=<frame>` names (`fragment` is `location.hash`, with or
/// without its `#`): the file's address, still escaped (escape a `&` in it as `%26`), and the frame
/// to start at, if given. The page then only presents that file ([`same_site`] says which files it
/// may fetch). `None` without a `present=` entry, or with an empty or overlong one.
pub fn present_entry(fragment: &str) -> Option<(&str, Option<&str>)> {
    // An address of at most 2 KiB, every byte of it escaped.
    const MAX: usize = 3 * 2048;
    let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
    let value = |key: &str| fragment.split('&').find_map(|entry| entry.strip_prefix(key)?.strip_prefix('='));
    let file = value("present").filter(|f| !f.is_empty() && f.len() <= MAX)?;
    Some((file, value("start").filter(|s| !s.is_empty() && s.len() <= 64)))
}

/// Whether the page is an embed: its path (`location.pathname`) ends in `/embed`, the one address
/// a server's site lets other pages frame. Such a page is only ever an embed, whatever its query
/// or fragment says: never the editor, a host's page or a workspace.
pub fn embed_page(pathname: &str) -> bool {
    pathname.trim_end_matches('/').ends_with("/embed")
}

/// What an embed page shows (`#join=<view link>`, or `#play[=<frame>]&join=…` for the
/// prototype): the view link (still escaped), and with `play` the frame to start at, if given
/// (`Some(None)`: where Present starts). `None` without a link.
pub fn embed(fragment: &str) -> Option<(&str, Option<Option<&str>>)> {
    let link = join_link(fragment)?;
    let fragment = fragment.strip_prefix('#').unwrap_or(fragment);
    // What comes before the link (the link takes the rest of the fragment).
    let head = fragment.get(..fragment.len() - link.len() - "join=".len()).unwrap_or_default();
    let play = head.split('&').find_map(|entry| match entry.split_once('=') {
        None if entry == "play" => Some(None),
        Some(("play", start)) => Some(Some(start).filter(|s| !s.is_empty() && s.len() <= 64)),
        _ => None,
    });
    Some((link, play))
}

/// Whether a prototype file at a resolved address (its `protocol` and `origin`, as `URL` gives
/// them) may be fetched by the page at `page_origin`: only from the page's own site, over HTTP(S).
pub fn same_site(protocol: &str, origin: &str, page_origin: &str) -> bool {
    matches!(protocol, "http:" | "https:") && origin == page_origin && origin != "null"
}

/// The file name for the prototype at the (unescaped) URL path `path`: its last segment, or
/// [`crate::hostmode::DEFAULT_OPEN_NAME`] when it has none.
pub fn file_name(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or_default().trim();
    if name.is_empty() { crate::hostmode::DEFAULT_OPEN_NAME.to_string() } else { name.chars().take(255).collect() }
}

/// The server a page names for itself in `<meta name="figcraft-server" content="wss://…/">` (a
/// host serving the browser build beside its own `figcraft-server`): the page's default for online
/// sharing, join codes and the team list. Only a `ws://` or `wss://` address without a query (no
/// key can ride in it), at most 512 characters; anything else is ignored.
pub fn page_server(content: &str) -> Option<String> {
    let c = content.trim();
    let scheme = c.starts_with("wss://") || c.starts_with("ws://");
    // Invalid metadata must not replace a usable default with an endpoint sharing cannot reach.
    (scheme
        && c.len() <= 512
        && !c.contains(|ch: char| ch.is_whitespace() || ch.is_control() || ch == '?' || ch == '#')
        // Endpoint parsing strips pasted-link delimiters; metadata must retain its spelling.
        && !c.ends_with(['<', '>', '"', '\''])
        && figcraft_collab_net::Endpoint::parse(c).is_ok())
    .then(|| c.to_string())
}

/// Whether the page's control channel, `window.figcraft`, is asked for (it is installed only then):
/// `search` (`location.search`, with or without its `?`) has a `control` entry (`?control`, or
/// `?control=…` with any value), or the canvas has `data-control` (a page running FigCraft in its
/// own document cannot always choose its URL).
pub fn control(search: &str, data_control: bool) -> bool {
    data_control || search.strip_prefix('?').unwrap_or(search).split('&').any(|entry| entry.split('=').next() == Some("control"))
}

/// Whether the host confirms saves ([`crate::host_saves`]): `search` (`location.search`, with or
/// without its `?`) has exactly `save=managed`, or the canvas has `data-save="managed"` (a page
/// running FigCraft in its own document). Without either, a file counts as saved once it is
/// handed to the host, as before.
pub fn confirms_saves(search: &str, data_save: Option<&str>) -> bool {
    search.strip_prefix('?').unwrap_or(search).split('&').any(|entry| entry == "save=managed") || data_save == Some("managed")
}
