//! An item written before `@` neutralising (raw `@name`) still dedupes against the neutralised text.
use bosun::core::followups::append;

#[test]
fn legacy_raw_at_item_is_not_added_twice() {
    let body = "header\n- [ ] #5 a.rs:1 [minor] ask @alice to look\n";
    let text = "#5 a.rs:1 [minor] ask @\u{200b}alice to look".to_string();
    let (out, fresh) = append(body, &[text]);
    assert!(fresh.is_empty(), "{fresh:?}");
    assert_eq!(out.matches("ask @").count(), 1);
}

#[test]
fn a_different_item_is_still_added() {
    let (_, fresh) = append(
        "h\n- [ ] #5 x [minor] one\n",
        &["#5 x [minor] two".to_string()],
    );
    assert_eq!(fresh.len(), 1);
}
