use clipboardman::clip::{Clip, ClipEvent, Kind, ReadPlan};
use clipboardman::mime;

#[test]
fn password_manager_content_is_secret() {
    let is_secret = |offer: &[&str]| ReadPlan::for_offer(offer).unwrap().is_secret;
    assert!(is_secret(&[mime::TEXT, mime::PASSWORD_HINT]));
    assert!(!is_secret(&[mime::TEXT]));
    let clip = Clip::new(Some(b"password".to_vec()), vec![]);
    assert!(matches!(
        ClipEvent::from_read(clip, true),
        ClipEvent::Secret(_)
    ));
}

#[test]
fn reduced_copies_are_recognized() {
    let html = vec![(mime::HTML.to_string(), b"<b>a</b>".to_vec())];
    let rich = Clip::new(Some(b"a".to_vec()), html).unwrap();
    let plain = Clip::new(Some(b"a".to_vec()), vec![]).unwrap();
    let other = Clip::new(Some(b"b".to_vec()), vec![]).unwrap();
    assert!(plain.is_reduced_from(&rich));
    assert!(!rich.is_reduced_from(&plain));
    assert!(!plain.is_reduced_from(&plain));
    assert!(!other.is_reduced_from(&rich));
}

#[test]
fn text_wins_over_image() {
    let plan = ReadPlan::for_offer(&[mime::PNG, mime::HTML, "UTF8_STRING", "TARGETS"]).unwrap();
    assert_eq!(plan.text.as_deref(), Some("UTF8_STRING"));
    assert_eq!(plan.others, [mime::HTML]);
}

#[test]
fn png_is_the_preferred_image() {
    let plan = ReadPlan::for_offer(&["image/bmp", mime::PNG, mime::HTML]).unwrap();
    assert_eq!(plan.others, [mime::HTML, mime::PNG]);
}

#[test]
fn unsupported_offers_are_ignored() {
    assert_eq!(
        ReadPlan::for_offer(&["application/x-odd", mime::HTML]),
        None
    );
    assert_eq!(ReadPlan::for_offer::<&str>(&[]), None);
}

#[test]
fn blank_content_is_discarded() {
    assert_eq!(Clip::new(Some(b" \n\t".to_vec()), vec![]), None);
    let html_only = vec![(mime::HTML.to_string(), b"<b>".to_vec())];
    assert_eq!(Clip::new(None, html_only), None);
}

#[test]
fn nul_and_invalid_utf8_are_sanitized() {
    let clip = Clip::new(Some(b"a\0b\xff".to_vec()), vec![]).unwrap();
    assert_eq!(clip.text(), Some("ab\u{fffd}"));
}

#[test]
fn cut_files_become_copied_files() {
    let files = vec![(mime::GNOME_FILES.to_string(), b"cut\nfile:///a".to_vec())];
    let clip = Clip::new(Some(b"/a".to_vec()), files).unwrap();
    assert_eq!(clip.get(mime::GNOME_FILES), Some(&b"copy\nfile:///a"[..]));
    assert_eq!(clip.kind(), Kind::Files);
}

#[test]
fn preview_skips_blank_lines_and_control_characters() {
    let clip = Clip::new(Some("\n\n  one\tñ \n \nb\nc\nd".into()), vec![]).unwrap();
    assert_eq!(clip.text_preview(), "  one ñ\nb\nc");
}
