use chrono::TimeZone as _;

use super::*;
use crate::terminal::cli_agent_sessions::usage::UsageLimit;

/// A moment given in this machine's time zone, as the button shows it.
fn local(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
    Local
        .with_ymd_and_hms(2027, 1, day, hour, minute, 0)
        .unwrap()
        .with_timezone(&Utc)
}

fn account(measured_at: DateTime<Utc>, limits: &[(&str, Option<DateTime<Utc>>)]) -> AccountUsage {
    AccountUsage {
        number: 1,
        name: "me@example.com".to_owned(),
        measured_at: Some(measured_at),
        limits: limits
            .iter()
            .map(|(name, resets_at)| UsageLimit {
                name: (*name).to_owned(),
                used_percent: 50.,
                resets_at: *resets_at,
            })
            .collect(),
    }
}

#[test]
fn limits_that_reset_together_share_a_line() {
    let now = local(1, 18, 38);
    let reset = local(1, 23, 0);
    let a_moment_earlier = reset - TimeDelta::milliseconds(400);
    assert_eq!(
        account_notes(
            &account(
                now,
                &[("Week", Some(reset)), ("Fable", Some(a_moment_earlier))]
            ),
            now
        ),
        ["Resets 01.01.2027 23:00, in 4 h 22 min"]
    );
}

#[test]
fn limits_that_reset_apart_are_named() {
    let now = local(1, 18, 38);
    let (week, session) = (local(6, 23, 0), local(1, 19, 0));
    assert_eq!(
        account_notes(
            &account(
                now,
                &[
                    ("Week", Some(week)),
                    ("Session", Some(session)),
                    ("Fable", Some(week))
                ]
            ),
            now
        ),
        [
            "Week and Fable reset 06.01.2027 23:00, in 5 days 4 h",
            "Session resets 01.01.2027 19:00, in 22 min",
        ]
    );
}

#[test]
fn missing_and_old_numbers_say_so() {
    let now = local(2, 9, 0);
    assert_eq!(
        account_notes(&account(now, &[]), now),
        ["No numbers for this account right now"]
    );
    assert!(account_notes(&account(now, &[("Session", None)]), now).is_empty());
    assert_eq!(
        account_notes(
            &account(local(1, 22, 15), &[("Week", Some(local(1, 23, 0)))]),
            now
        ),
        [
            "Was reset 01.01.2027 23:00, new numbers soon",
            "Numbers from 01.01.2027 22:15",
        ]
    );
}

#[test]
fn the_time_left_is_in_its_two_largest_units() {
    let now = local(1, 12, 0);
    for (minutes, expected) in [
        (0, None),
        (1, Some("in 1 min")),
        (59, Some("in 59 min")),
        (60, Some("in 1 h 0 min")),
        (1222, Some("in 20 h 22 min")),
        (24 * 60 + 61, Some("in 1 day 1 h")),
        (5 * 24 * 60 + 262, Some("in 5 days 4 h")),
    ] {
        assert_eq!(
            time_until(now + TimeDelta::minutes(minutes), now).as_deref(),
            expected,
            "{minutes}"
        );
    }
    assert_eq!(time_until(now - TimeDelta::minutes(3), now), None);
}

#[test]
fn the_header_gives_the_date_only_when_it_is_not_today() {
    let now = local(2, 0, 5);
    assert_eq!(updated_text(local(2, 0, 1), now), "Updated 00:01");
    assert_eq!(
        updated_text(local(1, 23, 59), now),
        "Updated 01.01.2027 23:59"
    );
}

#[test]
fn only_a_used_up_limit_reads_100_percent() {
    for (percent, expected) in [(0., 0), (79.5, 80), (99.6, 99), (100., 100), (104., 104)] {
        assert_eq!(shown_percent(percent), expected);
    }
}

#[test]
fn the_ring_is_a_picture_at_every_percentage() {
    use warpui::assets::asset_cache::Asset as _;
    use warpui::image_cache::ImageType;

    for percent in 0..=100 {
        let svg = ring_svg(percent);
        assert!(
            matches!(
                ImageType::try_from_bytes(svg.as_bytes()),
                Ok(ImageType::Svg { .. })
            ),
            "{svg}"
        );
    }
    assert!(!ring_svg(0).contains("dasharray"));
    assert!(ring_svg(79).contains("#C9C9C9"));
    assert!(ring_svg(80).contains("#FBBF24"));
    assert!(ring_svg(100).contains("#F87171"));
}

#[test]
fn accounts_are_choices_only_where_a_session_can_move() {
    let answer = |is_pending| SwitchAnswer {
        account: 2,
        text: "…".to_owned(),
        is_pending,
    };
    let labels = |can_switch, switch_answer: Option<&SwitchAnswer>| {
        let usage = SessionUsage {
            accounts: &[],
            own_account: Some(1),
            can_switch,
            switch_answer,
        };
        [1, 2, 3].map(|account| choice_label(&usage, account))
    };
    let (here, stay) = (Some("Use here"), Some("Stay here"));
    assert_eq!(labels(false, None), [None, None, None]);
    assert_eq!(labels(true, None), [None, here, here]);
    assert_eq!(labels(true, Some(&answer(true))), [stay, None, here]);
    assert_eq!(labels(true, Some(&answer(false))), [None, here, here]);
}
