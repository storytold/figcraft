//! Permission changes on managing and hosting connections. Only the server's reply
//! knows which links it actually granted or revoked, including indirect revocations.
use super::{AdminReply, Handled, Kind, message};

pub(super) fn links(kind: &Kind, conn: u64, handled: &Handled, mut emit: impl FnMut(std::fmt::Arguments<'_>)) {
    let actor = match kind {
        Kind::Managing { .. } => "operator",
        Kind::Hosting { .. } if matches!(handled.reply, AdminReply::Hosted { .. }) => "publisher",
        Kind::Hosting { owns: Some(_), .. } => "owner",
        _ => return,
    };
    // Never format the request, reply or link as a whole. Even a label or a file name
    // can contain private text. The server logger supplies the timestamp.
    let mut grant = |new: &message::NewLink| {
        let link = &new.link;
        emit(format_args!(
            "event=link_granted actor={actor} conn={conn} file={} link={} access={} expires={}",
            link.file,
            link.id,
            link.access.id(),
            link.expires.unwrap_or_default()
        ));
    };
    match &handled.reply {
        AdminReply::Link(link) | AdminReply::LinkWithExpiry(link) => grant(link),
        AdminReply::Published { edit, view, .. } | AdminReply::Hosted { edit, view, .. } => {
            grant(edit);
            grant(view);
        }
        _ => {}
    }
    for (file, link) in &handled.revoked {
        emit(format_args!("event=link_revoked actor={actor} conn={conn} file={file} link={link}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use message::{Access, FileInfo, LinkInfo, NewLink};

    fn link(id: &str, access: Access) -> NewLink {
        NewLink {
            link: LinkInfo { file: "board".into(), id: id.into(), access, created: 1, expires: Some(23), label: "private-label".into() },
            token: "private-token".into(),
        }
    }

    fn events(kind: &Kind, handled: &Handled) -> Vec<String> {
        let mut lines = Vec::new();
        links(kind, 17, handled, |line| lines.push(line.to_string()));
        assert!(lines.iter().all(|l| !l.contains("private") && l.contains("conn=17 ") && l.contains("file=board ")));
        lines
    }

    #[test]
    fn publication_and_later_grants_exclude_credentials_and_keep_the_actual_access() {
        let publication = AdminReply::Hosted {
            file: FileInfo { id: "board".into(), name: "private-file".into(), created: 1, updated: 1, seq: 0, bytes: 42, people: 0 },
            edit: link("a", Access::Edit),
            view: link("b", Access::View),
            owner: "private-owner".into(),
            expires: None,
        };
        let publisher = Kind::Hosting { owns: None, comments: true, expiry: true };
        let lines = events(&publisher, &publication.into());
        assert_eq!(lines.len(), 2);
        for grant in ["link=a access=edit", "link=b access=view"] {
            assert!(lines.iter().any(|l| l.contains(grant) && l.contains("actor=publisher")));
        }

        let operator = Kind::Managing { comments: false, expiry: false };
        let grant = AdminReply::Link(link("c", Access::Comment));
        let lines = events(&operator, &grant.into());
        assert!(lines.iter().any(|l| l.contains("event=link_granted actor=operator") && l.contains("link=c access=comment expires=23")));
        assert!(events(&operator, &AdminReply::Failed { reason: "private-error".into() }.into()).is_empty());
    }

    #[test]
    fn listing_links_grants_nothing_and_a_revoke_includes_the_team_links_it_removed() {
        let owner = Kind::Hosting { owns: Some("board".into()), comments: true, expiry: true };
        assert!(events(&owner, &AdminReply::Links(vec![link("x", Access::Edit).link]).into()).is_empty());
        let mut handled: Handled = AdminReply::Done.into();
        handled.revoked = vec![("board".into(), "direct".into()), ("board".into(), "team".into())];
        let lines = events(&owner, &handled);
        assert_eq!(lines.len(), 2);
        for target in ["link=direct", "link=team"] {
            assert!(lines.iter().any(|l| l.contains("event=link_revoked actor=owner") && l.contains(target)));
        }
    }
}
