//! The `data` of an `ok` envelope, per command (notation: see `super`): `<command> = <notation>;`.
//! An entry ends at `;` and a newline, so a literal may hold `;` or ` = `. A notation that is another command's name reuses that command's shape. Hooks print the hook
//! protocol, no envelope, so they have no entry.

pub const DATA: &str = concat!(
    include_str!("data/core.txt"),
    include_str!("data/approve.txt"),
    include_str!("data/views.txt")
);

#[cfg(test)]
mod tests {
    use super::DATA;

    #[test]
    fn split_entries_each_appear_once() {
        for name in ["approve", "risk-check", "status", "wait"] {
            let key = format!("\n{name} = ");
            assert_eq!(DATA.matches(&key).count(), 1, "{name}");
        }
    }
}
