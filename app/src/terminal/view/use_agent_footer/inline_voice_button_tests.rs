use super::button_right_column;

const BUTTON_COLUMNS: usize = 3;

fn right_column(line: &str) -> usize {
    let occupied: Vec<bool> = line.chars().map(|c| c != ' ').collect();
    button_right_column(&occupied, BUTTON_COLUMNS)
}

#[test]
fn button_ends_two_columns_before_the_edge_of_an_empty_end() {
    let line = format!("{:<60}", "  >> bypass permissions on (shift+tab to cycle)");
    assert_eq!(right_column(&line), 58);
    assert_eq!(right_column(&" ".repeat(60)), 58);
}

#[test]
fn button_steps_left_of_text_at_the_right_edge() {
    let notice = "Context low";
    let line = format!("{:<49}{notice}", "  >> bypass permissions on");
    assert_eq!(right_column(&line), 47);
}

#[test]
fn button_ignores_gaps_too_narrow_for_it() {
    let line = format!("{:<43}{}", "  >> bypass on", "a      b      c");
    assert_eq!(right_column(&line), 41);
}

#[test]
fn button_stays_at_the_edge_of_a_full_or_missing_line() {
    assert_eq!(right_column(&"x".repeat(60)), 58);
    assert_eq!(right_column("x x"), 1);
    assert_eq!(right_column(""), 0);
}
