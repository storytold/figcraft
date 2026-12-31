//! What FigCraft asks a router, and what the router's answer says: SOAP 1.1 as UPnP uses it.
//!
//! Purpose: an answer decides whether a port counts as open or closed, so it is read by a real XML
//! parser and believed only when it is whole, well-formed and in the right namespaces. Anything else
//! says nothing, and the caller treats it as no word at all.
//!
//! Invariants:
//! - An answer is one envelope with one body, and the body holds one thing and no text beside it: the
//!   action's response ([`response`]) or a fault ([`error_code`]). What is nested anywhere else in it
//!   says nothing.
//! - Prefixes are the router's to choose, what they stand for isn't: the envelope, body and fault are
//!   in SOAP's namespace, a response in that of the service that was asked, an error in UPnP's.
//! - UPnP and SOAP leave what is inside those (`detail`, `errorCode`, the values) without a namespace,
//!   and many routers put it in that of the element around it. Either will do, a third won't.
//! - Two elements with the name asked for may say different things, whatever their namespaces: neither
//!   counts.
//! - No DTD, so no entities but XML's own, and at most [`MAX_NODES`] nodes.

use roxmltree::{Document, Node, ParsingOptions};

/// The namespace of a SOAP 1.1 envelope, its body and a fault.
const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
/// The namespace of a UPnP error in a fault.
const CONTROL: &str = "urn:schemas-upnp-org:control-1-0";
/// Far more than an answer has, and far fewer than fit in one of the longest that is read.
const MAX_NODES: u32 = 1000;

/// A SOAP request for `action` on `service` (checked by [`super::text::wan_service`]) with `args`,
/// which are our own numbers, addresses and words, never text from the network.
pub(super) fn request(service: &str, action: &str, args: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (name, value) in args {
        body.push_str(&format!("<{name}>{value}</{name}>"));
    }
    format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"{SOAP}\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{service}\">{body}</u:{action}></s:Body></s:Envelope>\r\n"
    )
}

/// The values in a router's response, by name.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Values(Vec<(String, Option<String>)>);

impl Values {
    /// The one called `name`. None when there is none that can be read, or more than one.
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        let mut named = self.0.iter().filter(|(n, _)| n == name);
        let (_, value) = named.next()?;
        value.as_deref().filter(|_| named.next().is_none())
    }
}

/// What an answer to `action` of `service` says, which may be nothing (`<actionResponse/>`). None
/// when the answer isn't one to `action`, is another service's, or isn't whole: a web page, an empty
/// body, a fault and half an envelope don't say that the router did it.
pub(super) fn response(answer: &str, service: &str, action: &str) -> Option<Values> {
    let answer = parse(answer)?;
    let said = entry(&answer)?;
    let tag = said.tag_name();
    if tag.namespace() != Some(service) || tag.name().strip_suffix("Response") != Some(action) {
        return None;
    }
    let values = said.children().filter(Node::is_element);
    Some(Values(values.map(|v| (v.tag_name().name().to_string(), text(v).filter(|_| within(v, service)))).collect()))
}

/// The UPnP error code when a whole SOAP answer is a fault, such as 718 for a port already mapped.
pub(super) fn error_code(answer: &str) -> Option<u16> {
    let answer = parse(answer)?;
    let fault = entry(&answer)?;
    if !fault.has_tag_name((SOAP, "Fault")) {
        return None;
    }
    let detail = child(fault, "detail").filter(|d| within(*d, SOAP))?;
    let error = child(detail, "UPnPError").filter(|e| e.tag_name().namespace() == Some(CONTROL))?;
    let code = child(error, "errorCode").filter(|c| within(*c, CONTROL))?;
    text(code)?.parse().ok()
}

fn parse(answer: &str) -> Option<Document<'_>> {
    let options = ParsingOptions { nodes_limit: MAX_NODES, ..ParsingOptions::default() };
    // (Some routers begin with an empty line, which XML doesn't allow before its declaration.)
    Document::parse_with_options(answer.trim_start(), options).ok()
}

/// The one thing in the body of a SOAP answer.
fn entry<'a, 'i>(answer: &'a Document<'i>) -> Option<Node<'a, 'i>> {
    let envelope = answer.root_element();
    let body = child(envelope, "Body")?;
    if !envelope.has_tag_name((SOAP, "Envelope")) || !body.has_tag_name((SOAP, "Body")) {
        return None;
    }
    let mut inside = body.children().filter(|n| !n.is_comment() && !n.is_pi() && !(n.is_text() && blank(*n)));
    inside.next().filter(|said| said.is_element() && inside.next().is_none())
}

fn blank(text: Node) -> bool {
    text.text().is_none_or(|t| t.trim().is_empty())
}

/// The element called `name` directly inside `parent`, in any namespace. None when there are two.
fn child<'a, 'i>(parent: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    let mut named = parent.children().filter(|n| n.is_element() && n.tag_name().name() == name);
    named.next().filter(|_| named.next().is_none())
}

/// `node` is in no namespace, or in `around`'s.
fn within(node: Node, around: &str) -> bool {
    node.tag_name().namespace().is_none_or(|own| own == around)
}

/// The text of an element that holds nothing else (a comment in it is none of it).
fn text(node: Node) -> Option<String> {
    let whole: String = node.children().filter(Node::is_text).filter_map(|t| t.text()).collect();
    (!node.children().any(|n| n.is_element())).then(|| whole.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";

    /// An envelope that declares `u` for [`SERVICE`], with `inside` in its body.
    fn said(inside: &str) -> String {
        format!("<s:Envelope xmlns:s=\"{SOAP}\" xmlns:u=\"{SERVICE}\"><s:Body>{inside}</s:Body></s:Envelope>")
    }

    fn refused(inside: &str) -> String {
        said(&format!("<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring>{inside}</s:Fault>"))
    }

    fn done(answer: &str) -> bool {
        response(answer, SERVICE, "A").is_some()
    }

    /// Only a whole answer to the action asked for says what the router did.
    #[test]
    fn only_a_whole_answer_to_the_action_counts() {
        for empty in [&format!("<v:AResponse xmlns:v=\"{SERVICE}\"/>"), &format!("<AResponse xmlns='{SERVICE}' />"), "<u:AResponse></u:AResponse>"] {
            assert_eq!(response(&said(empty), SERVICE, "A"), Some(Values(Vec::new())), "{empty}");
        }
        let whole = said("<u:AResponse><b>1</b></u:AResponse>");
        let b = |answer: &str| response(answer, SERVICE, "A").and_then(|v| v.get("b").map(str::to_string));
        assert_eq!(b(&whole).as_deref(), Some("1"));
        let headed = whole.replace("<s:Body>", "<s:Header><h/></s:Header><s:Body>");
        assert_eq!(b(&headed).as_deref(), Some("1"), "a header is allowed");
        for end in 0..whole.len() {
            assert!(!done(&whole[..end]), "cut off at {end}");
        }
        let nested = said("<s:Fault><detail><u:AResponse/></detail></s:Fault>");
        let both = said("<u:AResponse/><s:Fault/>");
        let bodies = said("<u:AResponse/></s:Body><s:Body><s:Fault/>");
        let envelopes = said("<u:AResponse/>") + &said("<s:Fault/>");
        let beside = said("<u:AResponse/>") + "<Fault/>";
        let page = "<html><body>Sign in</body></html>";
        for other in
            ["", page, &said(""), &said("<u:BResponse/>"), &said("<s:Fault/>"), "<u:AResponse/>", &nested, &both, &bodies, &envelopes, &beside]
        {
            assert!(!done(other), "{other}");
        }
    }

    /// Something that isn't well-formed is no answer, whatever it seems to say.
    #[test]
    fn a_malformed_answer_says_nothing() {
        let answer = said("<u:AResponse/>");
        assert!(done(&answer) && done(&format!("\u{feff}{answer}")) && done(&format!("\r\n{answer}\r\n<!-- end -->")));
        for broken in [
            format!("error {answer}"),
            format!("{answer} error"),
            answer.replace("</s:Body>", "</u:Body>"),
            answer.replace("</s:Envelope>", "</Envelope>"),
            answer.replace("<u:AResponse/>", "failed <u:AResponse/>"),
            answer.replace("<s:Body>", "<s:Body a=1>"),
            format!("<!DOCTYPE a [<!ENTITY b \"c\">]>{answer}"),
        ] {
            assert!(!done(&broken), "{broken}");
        }
    }

    /// The prefixes are the router's to choose. What they stand for isn't: an envelope that isn't
    /// SOAP's, or an answer of another service, is no answer, and a fault that isn't SOAP's no refusal.
    #[test]
    fn an_answer_counts_only_in_its_own_namespaces() {
        let answer = said("<u:AResponse/>");
        for same in [
            format!("<E:Envelope xmlns:E='{SOAP}'><E:Body><n.0:AResponse xmlns:n.0='{SERVICE}'/></E:Body></E:Envelope>"),
            answer.replace("Connection:1", "Connection:&#49;"),
            answer.replace("<s:Envelope", "<s:Envelope note='a > b'"),
        ] {
            assert!(done(&same), "{same}");
        }
        let fault = refused(&format!("<detail><e:UPnPError xmlns:e='{CONTROL}'><errorCode>714</errorCode></e:UPnPError></detail>"));
        assert_eq!(error_code(&fault), Some(714));
        let own_body = |s: &str| s.replace("<s:Body>", "<s:Body xmlns:s=\"x\">");
        for foreign in [
            answer.replace(SOAP, "x"),
            own_body(&answer),
            answer.replace(SERVICE, "x"),
            answer.replace("IPConn", "PPPConn"),
            answer.replace("xmlns:u", "xmlns:v"),
        ] {
            assert!(!done(&foreign), "{foreign}");
        }
        for foreign in [
            fault.replace(SOAP, "x"),
            own_body(&fault),
            fault.replace(CONTROL, "x"),
            fault.replace("s:Fault", "u:Fault"),
            fault.replace("<errorCode>", "<errorCode xmlns='x'>"),
            fault.replace("<detail>", "<detail xmlns='x'>"),
        ] {
            assert_eq!(error_code(&foreign), None, "{foreign}");
        }
    }

    /// Two that share a name may say different things, also when one is in another namespace.
    #[test]
    fn a_value_said_twice_is_no_value() {
        let values = |inside: &str| response(&said(&format!("<u:AResponse>{inside}</u:AResponse>")), SERVICE, "A").unwrap();
        assert_eq!(values("<b> 192.168.1.<!-- <b>1</b> -->77 </b>").get("b"), Some("192.168.1.77"));
        assert_eq!(values("<u:b>1</u:b>").get("b"), Some("1"));
        for odd in ["", "<b>1</b><b>1</b>", "<b>1</b><b xmlns='x'>2</b>", "<b xmlns='x'>1</b>", "<b><c>1</c></b>", "<c><b>1</b></c>"] {
            assert_eq!(values(odd).get("b"), None, "{odd}");
        }
        let error = |inside: &str| error_code(&refused(&format!("<detail><UPnPError xmlns='{CONTROL}'>{inside}</UPnPError></detail>")));
        assert_eq!(error("<errorCode>714</errorCode>"), Some(714));
        assert_eq!(error("<errorCode>714</errorCode><errorCode>501</errorCode>"), None);
    }

    #[test]
    fn a_fault_counts_only_when_it_is_whole() {
        let request = request(SERVICE, "GetExternalIPAddress", &[("a", "1")]);
        let sent = Document::parse(&request).unwrap();
        assert!(entry(&sent).unwrap().has_tag_name((SERVICE, "GetExternalIPAddress")));
        let fault = refused(&format!(
            "<detail><UPnPError xmlns=\"{CONTROL}\"><errorCode>714</errorCode><errorDescription>NoSuchEntryInArray\
             </errorDescription></UPnPError></detail>"
        ));
        assert_eq!(error_code(&fault), Some(714));
        for end in 0..fault.len() {
            assert_eq!(error_code(&fault[..end]), None, "cut off at {end}");
        }
        for other in ["<a/>", "<errorCode>714</errorCode>", &said("<u:AResponse><errorCode>714</errorCode></u:AResponse>")] {
            assert_eq!(error_code(other), None, "{other}");
        }
    }
}
