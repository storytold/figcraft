//! `#present=<file>&start=<frame>`: which file the page presents, and from which sites.

use crate::query::{file_name, present_entry, same_site};

#[test]
fn the_entry_names_a_file_and_maybe_a_frame() {
    assert_eq!(present_entry("#present=protos/app.figcraft"), Some(("protos/app.figcraft", None)));
    assert_eq!(present_entry("present=a.figcraft&start=12"), Some(("a.figcraft", Some("12"))), "no leading #");
    assert_eq!(present_entry("#start=12&present=a%26b.figcraft"), Some(("a%26b.figcraft", Some("12"))), "in any order, still escaped");
}

#[test]
fn no_entry_without_a_file() {
    for fragment in ["", "#", "#present=", "#start=12", "#represent=a.figcraft", "#join=K7M-2QX-9TD"] {
        assert_eq!(present_entry(fragment), None, "{fragment}");
    }
    assert_eq!(present_entry(&format!("#present={}", "a".repeat(10_000))), None, "overlong");
    assert_eq!(present_entry("#present=a.figcraft&start="), Some(("a.figcraft", None)), "an empty frame is none");
}

#[test]
fn only_files_on_the_pages_own_site() {
    let page = "https://team.example";
    assert!(same_site("https:", "https://team.example", page));
    assert!(!same_site("https:", "https://other.example", page), "another site");
    assert!(!same_site("http:", "http://team.example", page), "another scheme is another origin");
    assert!(!same_site("data:", "null", "null"), "no data: or blob: files");
    assert!(!same_site("file:", "null", "null"));
}

#[test]
fn the_file_name_is_the_last_segment() {
    assert_eq!(file_name("/protos/App flow.figcraft"), "App flow.figcraft");
    assert!(!file_name("/protos/").is_empty(), "a name even without one in the path");
}
