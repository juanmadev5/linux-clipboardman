use clipboardman::sensitive::is_sensitive;

#[test]
fn credentials_are_recognized() {
    let jwt = format!(
        "eyJhbGciOiJIUzI1NiJ9.{}.{}",
        "a1".repeat(20),
        "b2".repeat(20)
    );
    for text in [
        "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----",
        &format!(" ghp_{}\n", "a1".repeat(18)),
        &format!("AKIA{}", "A1".repeat(8)),
        &jwt,
        "4111 1111 1111 1111",
        "3782-822463-10005",
    ] {
        assert!(is_sensitive(text), "{text}");
    }
}

#[test]
fn ordinary_text_is_not_sensitive() {
    for text in [
        "",
        "hello",
        "sk-learn",
        "sk-this-is-just-a-long-css-class-name-for-a-button",
        "-----BEGIN PUBLIC KEY-----",
        "4111 1111 1111 1112",
        "+54 9 11 5555 5555",
        "490154203237518",
        "https://example.com/?q=4111111111111111",
    ] {
        assert!(!is_sensitive(text), "{text}");
    }
}
