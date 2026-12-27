//! The text side of UPnP: SSDP answers, device descriptions, SOAP bodies, and router URLs.
//!
//! Adapted from `veil-portmap` (Veil, MIT OR Apache-2.0, same author).
//!
//! Purpose: everything here reads text a device on the local network sent, so it is pure,
//! tested, and strict. Only the few elements FigCraft needs are read; this is not a general XML
//! parser, and it does not need to be: unknown elements and namespaces are skipped.
//!
//! Invariants:
//! - What a router sent goes through [`plain`] before anything is read from it: a tag in a comment
//!   or in CDATA is never taken for an element.
//! - Only what is complete counts: a value has its closing tag, and an answer is a whole envelope
//!   whose body holds one thing, the action's response or a fault ([`response`], [`error_code`]).
//!   What is nested anywhere else in it, or cut off, says nothing.
//! - A router URL is `http://IPV4[:PORT]/PATH` with a printable ASCII path ([`RouterUrl`]).
//!   No names (nothing to resolve or spoof), no `https`, no user info.
//! - A control URL must be on the same address and port as the description that named it.
//! - A service type is accepted only if it is exactly `urn:schemas-upnp-org:service:` then
//!   `WANIPConnection` or `WANPPPConnection`, `:` and a version digit. That makes it safe in
//!   the SOAPAction header and in the body's namespace attribute without escaping.

use std::fmt;
use std::net::Ipv4Addr;

/// A router's URL, checked (see the module's invariants).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RouterUrl {
    pub(super) host: Ipv4Addr,
    pub(super) port: u16,
    /// Starts with `/`.
    pub(super) path: String,
}

impl RouterUrl {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let rest = text.trim().strip_prefix("http://")?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (authority, 80),
        };
        let url = Self { host: host.parse().ok()?, port, path: path.to_string() };
        (port != 0 && printable(&url.path)).then_some(url)
    }

    /// Resolves a control URL found in this description, as RFC 3986 does: against `base` (the
    /// description's `URLBase`) when it has one, else against the description's own URL. Only one
    /// on the description's address and port is given back.
    pub(super) fn join(&self, base: Option<&str>, control: &str) -> Option<Self> {
        let control = control.trim();
        let url = if control.starts_with("http://") {
            Self::parse(control)?
        } else if control.starts_with("//") {
            Self::parse(&format!("http:{control}"))?
        } else {
            base.map_or_else(|| Some(self.clone()), Self::parse)?.resolve(control)?
        };
        (url.host == self.host && url.port == self.port).then_some(url)
    }

    /// A reference without a host, seen from this URL.
    fn resolve(&self, reference: &str) -> Option<Self> {
        if reference.contains("://") || reference.is_empty() {
            return None;
        }
        let here = self.path.split('?').next().unwrap_or("/");
        let (path, query) = reference.find('?').map_or((reference, ""), |i| reference.split_at(i));
        let path = if path.is_empty() {
            here.to_string()
        } else if path.starts_with('/') {
            without_dots(path)
        } else {
            let folder = here.rfind('/').map_or("/", |i| &here[..=i]);
            without_dots(&format!("{folder}{path}"))
        };
        let path = path + query;
        printable(&path).then_some(Self { host: self.host, port: self.port, path })
    }
}

/// `path` (it starts with `/`) with its `.` and `..` steps taken.
fn without_dots(path: &str) -> String {
    let mut steps: Vec<&str> = Vec::new();
    for step in path.split('/').skip(1) {
        match step {
            "." => {}
            ".." => drop(steps.pop()),
            _ => steps.push(step),
        }
    }
    // One that ends in such a step names a folder.
    if path.ends_with("/.") || path.ends_with("/..") {
        steps.push("");
    }
    format!("/{}", steps.join("/"))
}

impl fmt::Display for RouterUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "http://{}:{}{}", self.host, self.port, self.path)
    }
}

fn printable(path: &str) -> bool {
    path.starts_with('/') && path.len() <= 512 && path.bytes().all(|b| b.is_ascii_graphic())
}

/// The `LOCATION` header of an SSDP answer (an HTTP-style header block).
pub(super) fn ssdp_location(answer: &str) -> Option<&str> {
    let mut lines = answer.lines();
    if !lines.next()?.starts_with("HTTP/1.1 200") {
        return None;
    }
    lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim().eq_ignore_ascii_case("location").then(|| value.trim())
    })
}

/// The first WAN connection service in a device description: its type and control URL.
/// `WANIPConnection` is preferred over `WANPPPConnection`.
pub(super) fn wan_service(description: &str) -> Option<(String, String)> {
    let mut found: Vec<(String, String)> = blocks(description, "service")
        .filter_map(|block| {
            let service = element(block, "serviceType")?;
            let control = element(block, "controlURL")?;
            valid_service(&service).then_some((service, control))
        })
        .collect();
    found.sort_by_key(|(service, _)| !service.contains("WANIPConnection"));
    found.into_iter().next()
}

/// The base a device description names for its relative URLs, when it does.
pub(super) fn url_base(description: &str) -> Option<String> {
    element(description, "URLBase").filter(|base| !base.is_empty())
}

fn valid_service(service: &str) -> bool {
    let Some(rest) = service.strip_prefix("urn:schemas-upnp-org:service:") else {
        return false;
    };
    let Some((name, version)) = rest.split_once(':') else {
        return false;
    };
    matches!(name, "WANIPConnection" | "WANPPPConnection") && version.len() == 1 && version.bytes().all(|b| b.is_ascii_digit())
}

/// A SOAP request for `action` on `service` (checked by [`wan_service`]) with `args`, which
/// are our own numbers, addresses and words, never text from the network.
pub(super) fn soap(service: &str, action: &str, args: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (name, value) in args {
        body.push_str(&format!("<{name}>{value}</{name}>"));
    }
    format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{service}\">{body}</u:{action}></s:Body></s:Envelope>\r\n"
    )
}

/// The UPnP error code when a whole SOAP answer is a fault, such as 718 for a port already mapped.
pub(super) fn error_code(answer: &str) -> Option<u16> {
    let (name, fault) = entry(answer)?;
    let error = child(child(fault, "detail").filter(|_| name == "Fault")?, "UPnPError")?;
    value(error, "errorCode")?.parse().ok()
}

/// What a SOAP answer to `action` says: what is inside its `<actionResponse>`, which may be nothing
/// (`<actionResponse/>`). None when the answer isn't one to `action`, or was cut off anywhere: a web
/// page, an empty body, a fault and half an envelope don't say that the router did it.
pub(super) fn response<'a>(answer: &'a str, action: &str) -> Option<&'a str> {
    let (name, inside) = entry(answer)?;
    (name.strip_suffix("Response") == Some(action)).then_some(inside)
}

/// The one element in the body of a SOAP answer: its name and what is inside it.
fn entry(answer: &str) -> Option<(&str, &str)> {
    match children(child(child(answer, "Envelope")?, "Body")?)?[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// The text of the element called `name` directly inside `parent`, entities decoded.
pub(super) fn value(parent: &str, name: &str) -> Option<String> {
    child(parent, name).filter(|text| !text.contains('<')).map(|text| decode(text.trim()))
}

/// What is inside the element called `name` directly inside `parent`. None when there are two: they
/// may say different things.
fn child<'a>(parent: &'a str, name: &str) -> Option<&'a str> {
    let mut named = children(parent)?.into_iter().filter(|(n, _)| *n == name);
    let (_, inside) = named.next()?;
    named.next().is_none().then_some(inside)
}

/// The elements directly inside `parent`, without their namespace prefix, each with what is inside
/// it. None when any tag in it isn't closed in its turn.
fn children(parent: &str) -> Option<Vec<(&str, &str)>> {
    let mut found = Vec::new();
    // Those that are open now, and where what is inside the outermost one starts.
    let (mut open, mut from): (Vec<&str>, usize) = (Vec::new(), 0);
    let mut end = 0;
    for tag in tags(parent) {
        end = tag.after;
        match tag.kind {
            Kind::Opens => {
                if open.is_empty() {
                    from = tag.after;
                }
                open.push(tag.name);
            }
            Kind::Empty if open.is_empty() => found.push((tag.name, "")),
            Kind::Empty => {}
            Kind::Closes => {
                if open.pop() != Some(tag.name) {
                    return None;
                }
                if open.is_empty() {
                    found.push((tag.name, &parent[from..tag.start]));
                }
            }
        }
    }
    // (A `<` after the last tag is one that was cut off.)
    (open.is_empty() && !parent[end..].contains('<')).then_some(found)
}

/// `text` as sent by a device, without its comments and processing instructions, and with its CDATA
/// as ordinary escaped text. One that never ends takes the rest of the text with it.
pub(super) fn plain(text: &str) -> String {
    const CDATA: &str = "<![CDATA[";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let kinds = [("<!--", "-->"), (CDATA, "]]>"), ("<?", "?>")];
        let Some((open, close)) = kinds.into_iter().find(|(open, _)| rest.starts_with(open)) else {
            out.push('<');
            rest = &rest[1..];
            continue;
        };
        let inside = &rest[open.len()..];
        let Some(end) = inside.find(close) else { return out };
        if open == CDATA {
            out.push_str(&inside[..end].replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"));
        }
        rest = &inside[end + close.len()..];
    }
    out.push_str(rest);
    out
}

/// The text of the first element called `name` (any namespace prefix), entities decoded. None when
/// its closing tag doesn't follow: a value that was cut off is another value.
pub(super) fn element(text: &str, name: &str) -> Option<String> {
    let opening = tags(text).find(|t| t.name == name && t.kind == Kind::Opens)?;
    let closing = tags(&text[opening.after..]).next()?;
    let content = &text[opening.after..opening.after + closing.start];
    (closing.name == name && closing.kind == Kind::Closes).then(|| decode(content.trim()))
}

/// Each `<name>...</name>` block, by local name (any namespace prefix, attributes or none),
/// outermost only.
fn blocks<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let mut rest = text;
    std::iter::from_fn(move || {
        let (inside, after) = block(rest, name)?;
        rest = after;
        Some(inside)
    })
}

/// What is inside the first complete element called `name` (nothing for `<name/>`), and the text
/// after it.
fn block<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let opening = tags(text).find(|t| t.name == name && t.kind != Kind::Closes)?;
    let rest = &text[opening.after..];
    if opening.kind == Kind::Empty {
        return Some(("", rest));
    }
    let closing = tags(rest).find(|t| t.name == name && t.kind == Kind::Closes)?;
    Some((&rest[..closing.start], &rest[closing.after..]))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Opens,
    Closes,
    /// `<name/>`.
    Empty,
}

struct Tag<'a> {
    /// Without its namespace prefix.
    name: &'a str,
    kind: Kind,
    /// Where it starts, and where the text after it does. `<` and `>` are ASCII, so both are char
    /// boundaries.
    start: usize,
    after: usize,
}

/// The tags in `text` ([`plain`]), in order.
fn tags(text: &str) -> impl Iterator<Item = Tag<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text[at..].find('<')?;
        let end = start + text[start..].find('>')?;
        at = end + 1;
        let inner = &text[start + 1..end];
        let (inner, kind) = match (inner.strip_prefix('/'), inner.strip_suffix('/')) {
            (Some(inner), _) => (inner, Kind::Closes),
            (None, Some(inner)) => (inner, Kind::Empty),
            (None, None) => (inner, Kind::Opens),
        };
        let name = inner.split_whitespace().next().unwrap_or("");
        Some(Tag { name: name.rsplit(':').next().unwrap_or(name), kind, start, after: at })
    })
}

fn decode(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESCRIPTION: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
 <device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>
  <deviceList><device><deviceType>urn:schemas-upnp-org:device:WANDevice:1</deviceType>
   <deviceList><device><serviceList>
    <service>
     <serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType>
     <controlURL>/upnp/control/WANPPPConn1</controlURL>
    </service>
    <service>
     <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
     <serviceId>urn:upnp-org:serviceId:WANIPConn1</serviceId>
     <controlURL>upnp/control/WANIPConn1?a=1&amp;b=2</controlURL>
    </service>
   </serviceList></device></deviceList>
  </device></deviceList>
 </device>
</root>"#;

    #[test]
    fn finds_the_wan_ip_service() {
        let (service, control) = wan_service(DESCRIPTION).unwrap_or_default();
        assert_eq!(service, "urn:schemas-upnp-org:service:WANIPConnection:1");
        assert_eq!(control, "upnp/control/WANIPConn1?a=1&b=2");
        assert_eq!(wan_service("<root></root>"), None);
        let evil = DESCRIPTION.replace("WANIPConnection:1</serviceType>", "WANIPConnection:1\"><x>\r\n</serviceType>");
        let (service, _) = wan_service(&evil).unwrap_or_default();
        assert!(service.contains("WANPPPConnection"), "the odd one is skipped");
    }

    /// A router may write its description with a namespace prefix on every element, or put
    /// attributes on `<service>`: the service is the same one.
    #[test]
    fn finds_the_service_behind_a_namespace_prefix() {
        let plain = wan_service(DESCRIPTION);
        let prefixed = DESCRIPTION.replace("</", "</d:").replace("<s", "<d:s").replace("<c", "<d:c");
        assert!(prefixed.contains("<d:service>") && prefixed.contains("</d:service>"));
        assert_eq!(wan_service(&prefixed), plain);
        assert_eq!(wan_service(&DESCRIPTION.replace("<service>", "<service id=\"a\">")), plain);
        // Elements that only start with the name are not it, and an unclosed block ends the list.
        assert_eq!(wan_service("<serviceList><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType></serviceList>"), None);
        assert_eq!(wan_service(&DESCRIPTION.replace("</service>", "")), None);
    }

    #[test]
    fn router_urls() {
        let base = RouterUrl::parse("http://192.168.1.1:5000/rootDesc.xml").unwrap();
        assert_eq!(base.to_string(), "http://192.168.1.1:5000/rootDesc.xml");
        assert!(base.join(None, "http://192.168.1.1:5000/x").is_some());
        assert!(base.join(None, "http://192.168.1.66:5000/x").is_none(), "another host");
        assert!(base.join(None, "//192.168.1.66:5000/x").is_none(), "another host");
        assert!(base.join(None, "http://192.168.1.1:80/x").is_none(), "another port");
        assert!(base.join(None, "https://192.168.1.1:5000/x").is_none());
        assert!(base.join(None, "/a b").is_none());
        assert_eq!(RouterUrl::parse("http://192.168.1.1/").map(|u| u.port), Some(80));
        for bad in ["https://192.168.1.1/", "http://router.lan/", "http://user@192.168.1.1/", "http://192.168.1.1:0/", "ftp://192.168.1.1/"] {
            assert!(RouterUrl::parse(bad).is_none(), "{bad}");
        }
    }

    /// A control URL that isn't absolute is seen from the folder the description is in, or from the
    /// `URLBase` it names, and stays on the router all the same.
    #[test]
    fn relative_control_urls() {
        let description = RouterUrl::parse("http://192.168.1.1:5000/upnp/desc.xml?v=1").unwrap();
        let path = |base: Option<&str>, control: &str| description.join(base, control).map(|u| u.path);
        for (base, control, expected) in [
            (None, "ctl", "/upnp/ctl"),
            (None, "ctl/IPConn?a=/b/../c", "/upnp/ctl/IPConn?a=/b/../c"),
            (None, "/ctl", "/ctl"),
            (None, "../ctl", "/ctl"),
            (None, "./a/../../../ctl", "/ctl"),
            (None, "?a=1", "/upnp/desc.xml?a=1"),
            (Some("http://192.168.1.1:5000"), "ctl", "/ctl"),
            (Some("http://192.168.1.1:5000/igd/"), "ctl", "/igd/ctl"),
            (Some("http://192.168.1.1:5000/igd/"), "/ctl", "/ctl"),
        ] {
            assert_eq!(path(base, control).as_deref(), Some(expected), "{base:?} {control}");
        }
        for elsewhere in ["http://192.168.1.66:5000/", "http://192.168.1.1/", "http://router.lan:5000/"] {
            assert_eq!(path(Some(elsewhere), "ctl"), None, "{elsewhere}");
        }
        assert_eq!(url_base("<root><URLBase>http://192.168.1.1/</URLBase></root>").as_deref(), Some("http://192.168.1.1/"));
        assert_eq!(url_base("<root><URLBase></URLBase></root>"), None);
    }

    /// Tags in a comment or in CDATA are no elements, and a comment inside a value doesn't end it.
    #[test]
    fn comments_and_cdata_hold_no_elements() {
        let real = "<c>192.168.1.<!-- <c>1</c> -->77</c>";
        for before in ["<!-- <c>192.168.1.20</c> -->", "<d><![CDATA[<c>192.168.1.20</c>]]></d>", "<?x <c>192.168.1.20</c> ?>"] {
            assert_eq!(element(&plain(&format!("{before}{real}")), "c").as_deref(), Some("192.168.1.77"), "{before}");
        }
        assert_eq!(element(&plain("<c><![CDATA[a<b&amp;]]></c>"), "c").as_deref(), Some("a<b&amp;"));
        assert_eq!(element(&plain("<!-- <c>1</c>"), "c"), None);
        let service = "<service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl</controlURL></service>";
        assert_eq!(wan_service(&plain(&format!("<!-- {service} -->"))), None);
    }

    /// Only a whole answer to the action asked for says what the router did.
    #[test]
    fn only_a_whole_answer_to_the_action_counts() {
        let said = |inside: &str| format!("<s:Envelope xmlns:s=\"x\"><s:Body>{inside}</s:Body></s:Envelope>");
        for empty in ["<u:AResponse xmlns:u=\"y\"/>", "<AResponse />", "<u:AResponse></u:AResponse>"] {
            assert_eq!(response(&said(empty), "A"), Some(""), "{empty}");
        }
        let whole = said("<u:AResponse><b>1</b></u:AResponse>");
        assert_eq!(response(&whole, "A"), Some("<b>1</b>"));
        let headed = whole.replace("<s:Body>", "<s:Header><h/></s:Header><s:Body>");
        assert_eq!(response(&headed, "A"), Some("<b>1</b>"), "a header is allowed");
        for end in 0..whole.len() {
            assert_eq!(response(&whole[..end], "A"), None, "cut off at {end}");
        }
        let nested = said("<s:Fault><detail><u:AResponse/></detail></s:Fault>");
        let both = said("<u:AResponse/><s:Fault/>");
        let bodies = said("<u:AResponse/></s:Body><s:Body><s:Fault/>");
        let envelopes = said("<u:AResponse/>") + &said("<s:Fault/>");
        let page = "<html><body>Sign in</body></html>";
        for other in ["", page, &said(""), &said("<u:BResponse/>"), &said("<s:Fault/>"), "<u:AResponse/>", &nested, &both, &bodies, &envelopes] {
            assert_eq!(response(other, "A"), None, "{other}");
        }
        assert_eq!(element("<port>479", "port"), None, "a value cut off");
    }

    #[test]
    fn soap_bodies_and_answers() {
        let body = soap("urn:schemas-upnp-org:service:WANIPConnection:1", "GetExternalIPAddress", &[]);
        assert!(body.contains("<u:GetExternalIPAddress xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:1\">"));
        let answer = "<s:Envelope><s:Body><u:GetExternalIPAddressResponse>\
                      <NewExternalIPAddress>81.2.69.160</NewExternalIPAddress>\
                      </u:GetExternalIPAddressResponse></s:Body></s:Envelope>";
        let said = response(answer, "GetExternalIPAddress").unwrap();
        assert_eq!(value(said, "NewExternalIPAddress").as_deref(), Some("81.2.69.160"));
        let fault = "<s:Envelope><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring>\
                     <detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\">\
                     <errorCode>714</errorCode><errorDescription>NoSuchEntryInArray\
                     </errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>";
        assert_eq!(error_code(fault), Some(714));
        for end in 0..fault.len() {
            assert_eq!(error_code(&fault[..end]), None, "cut off at {end}");
        }
        for other in ["<a/>", "<errorCode>714</errorCode>", &answer.replace("81.2.69.160", "<errorCode>714</errorCode>")] {
            assert_eq!(error_code(other), None, "{other}");
        }
    }
}
