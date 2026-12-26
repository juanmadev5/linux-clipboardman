use clipboardman::autostart::quote_exec;
use clipboardman::tray::menu_label;

#[test]
fn exec_paths_are_quoted_only_when_needed() {
    assert_eq!(quote_exec("/usr/bin/clipboardman"), "/usr/bin/clipboardman");
    assert_eq!(quote_exec("/my apps/100%"), "\"/my apps/100%%\"");
    assert_eq!(quote_exec("/a$b"), r#""/a\\$b""#);
}

#[test]
fn menu_labels_fit_one_line_and_escape_access_keys() {
    assert_eq!(menu_label("one\n  two_three"), "one two__three");
    let long = menu_label(&"é".repeat(80));
    assert_eq!(long.chars().count(), 51);
    assert!(long.ends_with('…'));
}
