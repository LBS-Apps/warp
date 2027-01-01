use std::fs;

use super::{FILE_NAME, PREVIOUS_FILE_NAME, TabPlace, write_tab_order};

fn place(terminal: &str, parked: bool) -> TabPlace {
    TabPlace {
        terminals: vec![terminal.to_owned()],
        parked,
    }
}

#[test]
fn each_run_writes_its_own_order_and_keeps_the_last_one() {
    let dir = tempfile::tempdir().expect("a folder");
    let read = |name: &str| fs::read_to_string(dir.path().join(name)).ok();

    let mut first_run = None;
    write_tab_order(dir.path(), vec![place("a", false)], &mut first_run).expect("writes");
    write_tab_order(
        dir.path(),
        vec![place("b", false), place("a", true)],
        &mut first_run,
    )
    .expect("writes");
    let last_of_first_run =
        r#"{"tabs":[{"terminals":["b"],"parked":false},{"terminals":["a"],"parked":true}]}"#;
    assert_eq!(read(FILE_NAME).as_deref(), Some(last_of_first_run));
    assert_eq!(read(PREVIOUS_FILE_NAME), None, "nothing ran before");

    // Its last window closes.
    write_tab_order(dir.path(), vec![], &mut first_run).expect("skips");
    assert_eq!(read(FILE_NAME).as_deref(), Some(last_of_first_run));

    let mut second_run = None;
    for terminal in ["c", "d"] {
        write_tab_order(dir.path(), vec![place(terminal, false)], &mut second_run).expect("writes");
        assert_eq!(read(PREVIOUS_FILE_NAME).as_deref(), Some(last_of_first_run));
    }
    assert_eq!(
        read(FILE_NAME).as_deref(),
        Some(r#"{"tabs":[{"terminals":["d"],"parked":false}]}"#)
    );
}

#[test]
fn an_unchanged_order_is_not_written_again() {
    let dir = tempfile::tempdir().expect("a folder");
    let mut written = None;
    write_tab_order(dir.path(), vec![place("a", false)], &mut written).expect("writes");
    fs::remove_file(dir.path().join(FILE_NAME)).expect("removes");

    write_tab_order(dir.path(), vec![place("a", false)], &mut written).expect("skips");
    assert!(!dir.path().join(FILE_NAME).exists());
}
