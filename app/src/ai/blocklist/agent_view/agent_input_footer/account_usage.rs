//! The button beside the microphone that shows how much of each account's limits is used.
//!
//! A ring fills up as the session's own account is used. Pointing at it opens the numbers of all
//! accounts for as long as the pointer stays; a click keeps them open until the next click.
//! [`crate::terminal::cli_agent_sessions::usage`] says where the numbers come from.
//!
//! Where [`crate::terminal::cli_agent_sessions::account_switch`] finds its program, a click on
//! another account moves this session there.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use chrono::{DateTime, Local, TimeDelta, Utc};
use pathfinder_color::ColorU;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::Fill;
use warpui::assets::asset_cache::{AssetSource, AsyncAssetId, AsyncAssetType};
use warpui::r#async::{SpawnedFutureHandle, Timer};
use warpui::elements::{
    Align, Border, CacheOption, ChildAnchor, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, Dismiss, DispatchEventResult, DropShadow, Element, Empty, EventHandler,
    Flex, Hoverable, Image, MainAxisAlignment, MainAxisSize, MouseStateHandle, OffsetPositioning,
    ParentAnchor, ParentElement, ParentOffsetBounds, Radius, SavePosition, Stack, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::{AppContext, Entity, EntityId, SingletonEntity, TypedActionView, View, ViewContext};

use super::AgentInputButtonTheme;
use crate::terminal::cli_agent_sessions::CLIAgentSessionsModel;
use crate::terminal::cli_agent_sessions::account_switch::SwitchAnswer;
use crate::terminal::cli_agent_sessions::usage::{AccountUsage, SessionUsage};
use crate::ui_components::account_mark::render_account_disc;
use crate::view_components::action_button::{ActionButtonTheme as _, ButtonSize};

/// Space between this button and the microphone.
pub(crate) const BUTTON_GAP: f32 = 5.;

/// Long enough to cross the button on the way to the microphone without opening anything.
const OPEN_DELAY: Duration = Duration::from_millis(120);
/// How often an open popup checks that the pointer is still there.
const POINTER_CHECK_INTERVAL: Duration = Duration::from_millis(125);
/// The pointer is gone after this many checks in a row, which leaves time to move from the button
/// to the numbers.
const CHECKS_BEFORE_CLOSING: u8 = 2;

const RING_SIZE: f32 = 12.;
const POPUP_WIDTH: f32 = 320.;
const POPUP_PADDING: f32 = 13.;
const POPUP_GAP: f32 = 6.;
const LABEL_WIDTH: f32 = 42.;
const PERCENT_WIDTH: f32 = 34.;
const COLUMN_GAP: f32 = 8.;
const BAR_HEIGHT: f32 = 5.;
const BAR_WIDTH: f32 =
    POPUP_WIDTH - 2. * (POPUP_PADDING + 1.) - LABEL_WIDTH - PERCENT_WIDTH - 2. * COLUMN_GAP;
const DISC_SIZE: f32 = 14.;
const SMALL_TEXT: f32 = 10.5;

/// Numbers are asked for every few minutes; older ones than this say so.
const OLD_AFTER: TimeDelta = TimeDelta::minutes(30);

const NEARLY_USED_PERCENT: f32 = 80.;
const PLAIN_BAR: ColorU = color(0xC9C9C9);
const NEARLY_USED_BAR: ColorU = color(0xFBBF24);
const USED_UP_BAR: ColorU = color(0xF87171);
const USED_UP_TEXT: ColorU = color(0xFB8B8B);
const TRACK: ColorU = color(0x4A4A4A);
const OWN_TAG_TEXT: ColorU = color(0xDCC4FF);
const OWN_TAG_BACKGROUND: ColorU = color(0x33244A);

const fn color(rgb: u32) -> ColorU {
    ColorU {
        r: (rgb >> 16) as u8,
        g: (rgb >> 8) as u8,
        b: rgb as u8,
        a: 0xFF,
    }
}

pub fn button_position_id(terminal_view_id: EntityId) -> String {
    format!("account_usage_button_{terminal_view_id}")
}

/// An account in the popup, when a click on it does something.
pub fn account_position_id(terminal_view_id: EntityId, account: u8) -> String {
    format!("account_usage_account_{terminal_view_id}_{account}")
}

/// The whole popup, frame included.
pub fn popup_position_id(terminal_view_id: EntityId) -> String {
    format!("account_usage_popup_{terminal_view_id}")
}

pub struct AccountUsageButton {
    terminal_view_id: EntityId,
    button_mouse_state: MouseStateHandle,
    popup_mouse_state: MouseStateHandle,
    /// One for each account that was ever listed.
    account_mouse_states: HashMap<u8, MouseStateHandle>,
    is_kept_open: bool,
    /// Open only for as long as the pointer stays on the button or on the numbers.
    ///
    /// The delays are kept here and not in [`Hoverable`]: with a delay, it learns from a redraw
    /// that the pointer came or left, and of two such changes in a row it reports only the first.
    /// The popup would then stay open for good.
    is_open_for_pointer: bool,
    checks_without_pointer: u8,
    pointer_timer: Option<SpawnedFutureHandle>,
}

#[derive(Clone, Copy, Debug)]
pub enum AccountUsageAction {
    PointerEntered,
    Click,
    ClickOutside,
    UseAccount(u8),
}

impl AccountUsageButton {
    pub fn new(terminal_view_id: EntityId, ctx: &mut ViewContext<Self>) -> Self {
        let sessions = CLIAgentSessionsModel::handle(ctx);
        // New numbers, and a session that starts, ends or moves to another account.
        ctx.observe(&sessions, |me, _, ctx| me.on_sessions_changed(ctx));
        ctx.subscribe_to_model(&sessions, |me, _, event, ctx| {
            if event.terminal_view_id() == me.terminal_view_id {
                me.on_sessions_changed(ctx);
            }
        });
        let mut button = Self {
            terminal_view_id,
            button_mouse_state: Default::default(),
            popup_mouse_state: Default::default(),
            account_mouse_states: Default::default(),
            is_kept_open: false,
            is_open_for_pointer: false,
            checks_without_pointer: 0,
            pointer_timer: None,
        };
        button.on_sessions_changed(ctx);
        button
    }

    fn on_sessions_changed(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(usage) = CLIAgentSessionsModel::as_ref(ctx).session_usage(self.terminal_view_id)
        {
            for account in usage.accounts {
                self.account_mouse_states.entry(account.number).or_default();
            }
        }
        ctx.notify();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.is_kept_open || self.is_open_for_pointer
    }

    fn close(&mut self, ctx: &mut ViewContext<Self>) {
        self.is_kept_open = false;
        self.is_open_for_pointer = false;
        self.stop_pointer_timer();
        // The popup is gone before it can see the pointer leave.
        for state in self
            .account_mouse_states
            .values()
            .chain([&self.popup_mouse_state])
        {
            if let Ok(mut state) = state.lock() {
                state.reset_interaction_state();
            }
        }
        let terminal_view_id = self.terminal_view_id;
        CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
            sessions.dismiss_switch_answer(terminal_view_id, ctx);
        });
        ctx.notify();
    }

    fn stop_pointer_timer(&mut self) {
        if let Some(timer) = self.pointer_timer.take() {
            timer.abort();
        }
    }

    fn open_if_pointer_stays(&mut self, ctx: &mut ViewContext<Self>) {
        self.stop_pointer_timer();
        self.pointer_timer = Some(ctx.spawn(Timer::after(OPEN_DELAY), |me, _, ctx| {
            if is_pointer_over(&me.button_mouse_state) && !me.is_open() {
                me.is_open_for_pointer = true;
                me.checks_without_pointer = 0;
                me.on_opened(ctx);
                me.check_pointer_later(ctx);
            }
        }));
    }

    fn check_pointer_later(&mut self, ctx: &mut ViewContext<Self>) {
        self.pointer_timer = Some(
            ctx.spawn(Timer::after(POINTER_CHECK_INTERVAL), |me, _, ctx| {
                let is_there = is_pointer_over(&me.button_mouse_state)
                    || is_pointer_over(&me.popup_mouse_state);
                me.checks_without_pointer = if is_there {
                    0
                } else {
                    me.checks_without_pointer + 1
                };
                if me.checks_without_pointer < CHECKS_BEFORE_CLOSING {
                    me.check_pointer_later(ctx);
                } else {
                    me.close(ctx);
                }
            }),
        );
    }

    fn on_opened(&mut self, ctx: &mut ViewContext<Self>) {
        CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
            sessions.refresh_usage(ctx);
        });
        ctx.notify();
    }

    fn render_button(
        &self,
        usage: &SessionUsage,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let size = ButtonSize::AgentInputButton.button_height(appearance, app);
        let percent = usage
            .own()
            .and_then(|account| account.limits.first())
            .map_or(0., |limit| limit.used_percent);
        let is_open = self.is_open();
        Hoverable::new(self.button_mouse_state.clone(), |state| {
            let ring = ConstrainedBox::new(render_ring(percent))
                .with_width(RING_SIZE)
                .with_height(RING_SIZE)
                .finish();
            let mut button = Container::new(
                ConstrainedBox::new(Align::new(ring).finish())
                    // The border is drawn around the content.
                    .with_width(size - 2.)
                    .with_height(size - 2.)
                    .finish(),
            )
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            let is_lit = is_open || state.is_mouse_over_element();
            if let Some(background) = AgentInputButtonTheme.background(is_lit, appearance) {
                button = button.with_background(background);
            }
            if let Some(border) = AgentInputButtonTheme.border(appearance) {
                button = button.with_border(Border::all(1.).with_border_color(border));
            }
            button.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_hover(|is_hovered, ctx, _, _| {
            if is_hovered {
                ctx.dispatch_typed_action(AccountUsageAction::PointerEntered);
            }
        })
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(AccountUsageAction::Click))
        .finish()
    }

    fn render_popup(&self, usage: &SessionUsage, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let now = Utc::now();
        let mut column = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(render_header(usage.accounts, now, appearance));
        for (index, account) in usage.accounts.iter().enumerate() {
            let mut block =
                Container::new(self.render_account_row(usage, account, now, appearance))
                    .with_padding_top(if index == 0 { 9. } else { 8. });
            if index + 1 < usage.accounts.len() {
                block = block.with_padding_bottom(8.).with_border(
                    Border::bottom(1.).with_border_color(theme.outline().into_solid()),
                );
            }
            column.add_child(
                ConstrainedBox::new(block.finish())
                    .with_width(POPUP_WIDTH - 2. * (POPUP_PADDING + 1.))
                    .finish(),
            );
        }
        let popup = Container::new(column.finish())
            .with_background(theme.surface_2())
            .with_border(Border::all(1.).with_border_color(theme.outline().into_solid()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
            .with_drop_shadow(DropShadow::default())
            .with_horizontal_padding(POPUP_PADDING)
            .with_vertical_padding(11.)
            .finish();
        let popup = ConstrainedBox::new(popup).with_width(POPUP_WIDTH).finish();
        let popup = SavePosition::new(popup, &popup_position_id(self.terminal_view_id))
            .for_single_frame()
            .finish();
        // A press on the numbers is neither for the agent underneath nor a click outside.
        let popup = EventHandler::new(popup)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();
        let popup = Hoverable::new(self.popup_mouse_state.clone(), |_| popup).finish();
        Dismiss::new(popup)
            .on_dismiss(|ctx, _| ctx.dispatch_typed_action(AccountUsageAction::ClickOutside))
            .finish()
    }

    fn render_account_row(
        &self,
        usage: &SessionUsage,
        account: &AccountUsage,
        now: DateTime<Utc>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let number = account.number;
        let is_own = Some(number) == usage.own_account;
        let answer = usage
            .switch_answer
            .filter(|answer| answer.account == number)
            .map(|answer| answer.text.as_str());
        let row = |choice| render_account(account, is_own, choice, answer, now, appearance);
        let label = choice_label(usage, number);
        let Some((label, mouse_state)) = label.zip(self.account_mouse_states.get(&number)) else {
            return row(None);
        };
        let row = Hoverable::new(mouse_state.clone(), |state| {
            row(Some((label, state.is_mouse_over_element())))
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(AccountUsageAction::UseAccount(number));
        })
        .finish();
        SavePosition::new(row, &account_position_id(self.terminal_view_id, number))
            .for_single_frame()
            .finish()
    }
}

impl Entity for AccountUsageButton {
    type Event = ();
}

impl View for AccountUsageButton {
    fn ui_name() -> &'static str {
        "AccountUsageButton"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let Some(usage) = CLIAgentSessionsModel::as_ref(app).session_usage(self.terminal_view_id)
        else {
            return Empty::new().finish();
        };
        let appearance = Appearance::as_ref(app);
        let button = SavePosition::new(
            self.render_button(&usage, appearance, app),
            &button_position_id(self.terminal_view_id),
        )
        .for_single_frame();
        let mut stack = Stack::new().with_child(button.finish());
        if self.is_open() {
            // The popup ends where the microphone ends.
            let microphone_width = ButtonSize::AgentInputButton.button_height(appearance, app);
            stack.add_positioned_overlay_child(
                self.render_popup(&usage, appearance),
                OffsetPositioning::offset_from_parent(
                    vec2f(BUTTON_GAP + microphone_width, -POPUP_GAP),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::BottomRight,
                ),
            );
        }
        stack.finish()
    }
}

impl TypedActionView for AccountUsageButton {
    type Action = AccountUsageAction;

    fn handle_action(&mut self, action: &Self::Action, ctx: &mut ViewContext<Self>) {
        match action {
            AccountUsageAction::PointerEntered if self.is_open() => {}
            AccountUsageAction::PointerEntered => self.open_if_pointer_stays(ctx),
            AccountUsageAction::Click if self.is_kept_open => self.close(ctx),
            AccountUsageAction::Click => {
                let was_open = self.is_open();
                self.stop_pointer_timer();
                self.is_open_for_pointer = false;
                self.is_kept_open = true;
                if !was_open {
                    self.on_opened(ctx);
                }
            }
            // A press on the button itself is the start of a click, which decides.
            AccountUsageAction::ClickOutside if is_pointer_over(&self.button_mouse_state) => {}
            AccountUsageAction::ClickOutside => self.close(ctx),
            AccountUsageAction::UseAccount(account) => {
                let terminal_view_id = self.terminal_view_id;
                CLIAgentSessionsModel::handle(ctx).update(ctx, |sessions, ctx| {
                    sessions.switch_session_account(terminal_view_id, *account, ctx);
                });
            }
        }
    }
}

fn is_pointer_over(state: &MouseStateHandle) -> bool {
    state
        .lock()
        .is_ok_and(|state| state.is_mouse_over_element())
}

/// What a click on an account does, if anything.
fn choice_label(usage: &SessionUsage, account: u8) -> Option<&'static str> {
    if !usage.can_switch {
        return None;
    }
    let pending = usage
        .switch_answer
        .filter(|answer: &&SwitchAnswer| answer.is_pending)
        .map(|answer| answer.account);
    if usage.own_account == Some(account) {
        // Its own account is a choice only while the session is about to leave it.
        pending.is_some().then_some("Stay here")
    } else {
        (pending != Some(account)).then_some("Use here")
    }
}

fn level_color(percent: f32, plain: ColorU, used_up: ColorU) -> ColorU {
    if percent >= 100. {
        used_up
    } else if percent >= NEARLY_USED_PERCENT {
        NEARLY_USED_BAR
    } else {
        plain
    }
}

struct RingAsset;

impl AsyncAssetType for RingAsset {}

fn render_ring(percent: f32) -> Box<dyn Element> {
    let percent = percent.round().clamp(0., 100.) as u8;
    let source = AssetSource::Async {
        id: AsyncAssetId::new::<RingAsset>(percent.to_string()),
        fetch: Arc::new(move || Box::pin(async move { Ok(Bytes::from(ring_svg(percent))) })),
    };
    Image::new(source, CacheOption::BySize).finish()
}

/// A ring that is filled clockwise from the top.
fn ring_svg(percent: u8) -> String {
    const CIRCUMFERENCE: f32 = std::f32::consts::TAU * 6.;
    let hex = |color: ColorU| format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b);
    let track = hex(TRACK);
    let circle = r#"<circle cx="8" cy="8" r="6" fill="none" stroke-width="2.5""#;
    let filled = CIRCUMFERENCE * f32::from(percent) / 100.;
    let arc = if percent == 0 {
        String::new()
    } else {
        let fill = hex(level_color(f32::from(percent), PLAIN_BAR, USED_UP_BAR));
        format!(
            r#"{circle} stroke="{fill}" stroke-dasharray="{filled:.2} {CIRCUMFERENCE:.2}" transform="rotate(-90 8 8)"/>"#
        )
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 16 16">{circle} stroke="{track}"/>{arc}</svg>"#
    )
}

fn text(content: String, size: f32, color: ColorU, appearance: &Appearance) -> Text {
    Text::new_inline(content, appearance.ui_font_family(), size).with_color(color)
}

fn bold(text: Text) -> Box<dyn Element> {
    text.with_style(Properties::default().weight(Weight::Medium))
        .finish()
}

fn main_color(appearance: &Appearance) -> ColorU {
    let theme = appearance.theme();
    theme.main_text_color(theme.surface_2()).into_solid()
}

fn small_text(content: String, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let color = theme.sub_text_color(theme.surface_2()).into_solid();
    text(content, SMALL_TEXT, color, appearance).finish()
}

fn render_header(
    accounts: &[AccountUsage],
    now: DateTime<Utc>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(bold(text(
            "Claude usage".to_owned(),
            appearance.ui_font_size(),
            main_color(appearance),
            appearance,
        )));
    if let Some(measured_at) = accounts
        .iter()
        .filter_map(|account| account.measured_at)
        .max()
    {
        row.add_child(small_text(updated_text(measured_at, now), appearance));
    }
    row.finish()
}

fn render_account(
    account: &AccountUsage,
    is_own: bool,
    // What a click on it does, and whether the pointer is there.
    choice: Option<(&str, bool)>,
    answer: Option<&str>,
    now: DateTime<Utc>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let mut title = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.)
        .with_child(render_account_disc(account.number, DISC_SIZE, appearance))
        .with_child(bold(text(
            account.name.clone(),
            appearance.ui_font_size(),
            main_color(appearance),
            appearance,
        )));
    if is_own {
        title.add_child(
            Container::new(
                text("this tab".to_owned(), SMALL_TEXT, OWN_TAG_TEXT, appearance).finish(),
            )
            .with_background(Fill::Solid(OWN_TAG_BACKGROUND))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
            .with_horizontal_padding(5.)
            .with_vertical_padding(1.)
            .finish(),
        );
    }
    let mut first_line = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(title.finish());
    if let Some((label, is_lit)) = choice {
        first_line.add_child(render_choice(label, is_lit, appearance));
    }
    let mut column = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(4.)
        .with_child(first_line.finish());
    if let Some(answer) = answer {
        column.add_child(text(answer.to_owned(), SMALL_TEXT, OWN_TAG_TEXT, appearance).finish());
    }
    for limit in &account.limits {
        column.add_child(render_limit(&limit.name, limit.used_percent, appearance));
    }
    for note in account_notes(account, now) {
        column.add_child(small_text(note, appearance));
    }
    column.finish()
}

fn render_choice(label: &str, is_lit: bool, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let (text_color, border) = if is_lit {
        (OWN_TAG_TEXT, OWN_TAG_TEXT)
    } else {
        (main_color(appearance), theme.outline().into_solid())
    };
    let mut button =
        Container::new(text(label.to_owned(), SMALL_TEXT, text_color, appearance).finish())
            .with_border(Border::all(1.).with_border_color(border))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
            .with_horizontal_padding(6.)
            .with_vertical_padding(1.);
    if is_lit {
        button = button.with_background(Fill::Solid(OWN_TAG_BACKGROUND));
    }
    button.finish()
}

fn render_limit(name: &str, percent: f32, appearance: &Appearance) -> Box<dyn Element> {
    let size = appearance.ui_font_size() - 0.5;
    let main = main_color(appearance);
    let bar = |width: f32, color: ColorU| {
        Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(width)
                .with_height(BAR_HEIGHT)
                .finish(),
        )
        .with_background(Fill::Solid(color))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(BAR_HEIGHT / 2.)))
        .finish()
    };
    // A sliver narrower than its own round ends would be drawn as a dot of the wrong shape.
    let used_width = match percent.clamp(0., 100.) {
        0. => 0.,
        percent => (BAR_WIDTH * percent / 100.).max(BAR_HEIGHT),
    };
    let bars = Stack::new()
        .with_child(bar(BAR_WIDTH, TRACK))
        .with_child(bar(
            used_width,
            level_color(percent, PLAIN_BAR, USED_UP_BAR),
        ))
        .finish();
    let percent_text = text(
        format!("{}%", shown_percent(percent)),
        size,
        level_color(percent, main, USED_UP_TEXT),
        appearance,
    );
    Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(COLUMN_GAP)
        .with_child(
            ConstrainedBox::new(text(name.to_owned(), size, main, appearance).finish())
                .with_width(LABEL_WIDTH)
                .finish(),
        )
        .with_child(bars)
        .with_child(
            ConstrainedBox::new(Align::new(percent_text.finish()).right().finish())
                .with_width(PERCENT_WIDTH)
                .with_height(size * 1.3)
                .finish(),
        )
        .finish()
}

/// 99.6% is not used up, so it must not read 100%.
fn shown_percent(percent: f32) -> u32 {
    if percent < 100. {
        percent.round().clamp(0., 99.) as u32
    } else {
        percent.round() as u32
    }
}

fn date_and_time(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local)
        .format("%d.%m.%Y %H:%M")
        .to_string()
}

fn updated_text(measured_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = measured_at.with_timezone(&Local);
    if local.date_naive() == now.with_timezone(&Local).date_naive() {
        format!("Updated {}", local.format("%H:%M"))
    } else {
        format!("Updated {}", date_and_time(measured_at))
    }
}

/// The lines below an account's bars: when its limits reset, and whether its numbers are old.
fn account_notes(account: &AccountUsage, now: DateTime<Utc>) -> Vec<String> {
    if account.limits.is_empty() {
        return vec!["No numbers for this account right now".to_owned()];
    }
    // Limits that reset together, which is the usual case, share a line.
    let mut resets: Vec<(DateTime<Utc>, Vec<&str>)> = Vec::new();
    for limit in &account.limits {
        let Some(at) = limit.resets_at.map(to_minute) else {
            continue;
        };
        match resets.iter_mut().find(|(other, _)| *other == at) {
            Some((_, names)) => names.push(&limit.name),
            None => resets.push((at, vec![&limit.name])),
        }
    }
    let name_them = resets.len() > 1;
    let mut notes: Vec<String> = resets
        .into_iter()
        .map(|(at, names)| {
            let when = date_and_time(at);
            let (verb, rest) = match (time_until(at, now), name_them && names.len() > 1) {
                (Some(left), true) => ("reset", left),
                (Some(left), false) => ("resets", left),
                (None, true) => ("were reset", "new numbers soon".to_owned()),
                (None, false) => ("was reset", "new numbers soon".to_owned()),
            };
            if name_them {
                format!("{} {verb} {when}, {rest}", names.join(" and "))
            } else {
                let (first, letters) = verb.split_at(1);
                format!("{}{letters} {when}, {rest}", first.to_uppercase())
            }
        })
        .collect();
    if let Some(measured_at) = account.measured_at
        && now - measured_at > OLD_AFTER
    {
        notes.push(format!("Numbers from {}", date_and_time(measured_at)));
    }
    notes
}

/// Services report the same reset a fraction of a second apart.
fn to_minute(at: DateTime<Utc>) -> DateTime<Utc> {
    let seconds = (at.timestamp() + 30).div_euclid(60) * 60;
    DateTime::from_timestamp(seconds, 0).unwrap_or(at)
}

/// How long until `at`, or `None` once it has passed.
fn time_until(at: DateTime<Utc>, now: DateTime<Utc>) -> Option<String> {
    let left = at - now;
    if left <= TimeDelta::zero() {
        return None;
    }
    let minutes = left.num_minutes().max(1);
    let (days, hours) = (minutes / (24 * 60), minutes / 60 % 24);
    Some(match (days, hours) {
        (0, 0) => format!("in {minutes} min"),
        (0, hours) => format!("in {hours} h {} min", minutes % 60),
        (1, hours) => format!("in 1 day {hours} h"),
        (days, hours) => format!("in {days} days {hours} h"),
    })
}

#[cfg(test)]
#[path = "account_usage_tests.rs"]
mod tests;
