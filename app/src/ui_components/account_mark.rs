//! A small numbered disc on the corner of a session's agent icon, saying which account it uses.
//! See [`crate::terminal::cli_agent_sessions::account`] for where the number comes from.

use pathfinder_color::ColorU;
use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::Fill as WarpThemeFill;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, CornerRadius, Element, Empty, OffsetPositioning,
    ParentAnchor, ParentElement, ParentOffsetBounds, Radius, Stack, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::prelude::Align;

const DISC_SIZE: f32 = 10.5;
/// Gap in the row's own colour between the icon and the disc.
const RING_WIDTH: f32 = 1.5;
const DIGIT_SIZE: f32 = 8.5;
/// Disc's top left from the icon's: over the circle's bottom right edge, clear of the agent's logo.
const OFFSET: (f32, f32) = (9.6, 8.8);
/// The same with a status badge in that corner: over the top right edge instead, no higher than the
/// icon because rows clip there.
const OFFSET_ABOVE_BADGE: (f32, f32) = (10.5, 0.);

const DIGIT_COLOR: ColorU = ColorU {
    r: 0x0B,
    g: 0x0B,
    b: 0x0B,
    a: 0xFF,
};

/// Light fills that a near-black digit reads on, in the order accounts get them.
const DISC_COLORS: [ColorU; 5] = [
    // Blue, green, purple, yellow, pink.
    ColorU {
        r: 0x60,
        g: 0xA5,
        b: 0xFA,
        a: 0xFF,
    },
    ColorU {
        r: 0x4A,
        g: 0xDE,
        b: 0x80,
        a: 0xFF,
    },
    ColorU {
        r: 0xC0,
        g: 0x84,
        b: 0xFC,
        a: 0xFF,
    },
    ColorU {
        r: 0xFA,
        g: 0xCC,
        b: 0x15,
        a: 0xFF,
    },
    ColorU {
        r: 0xF4,
        g: 0x72,
        b: 0xB6,
        a: 0xFF,
    },
];

fn disc_color(account: u8) -> ColorU {
    DISC_COLORS[usize::from(account.saturating_sub(1)) % DISC_COLORS.len()]
}

/// The disc alone, in the account's color.
pub(crate) fn render_account_disc(
    account: u8,
    size: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let digit_size = size * DIGIT_SIZE / DISC_SIZE;
    let digit = Text::new_inline(account.to_string(), appearance.ui_font_family(), digit_size)
        .with_style(Properties::default().weight(Weight::Bold))
        .with_color(DIGIT_COLOR)
        .finish();
    Container::new(
        ConstrainedBox::new(Align::new(digit).finish())
            .with_width(size)
            .with_height(size)
            .finish(),
    )
    .with_background(WarpThemeFill::Solid(disc_color(account)))
    .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
    .finish()
}

/// Draws the disc over `icon`: bottom right, or top right when that corner holds a status badge.
/// The result is `total_size` wide and high.
pub(crate) fn render_with_account_mark(
    icon: Box<dyn Element>,
    account: u8,
    total_size: f32,
    has_status_badge: bool,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let disc_with_ring = Container::new(render_account_disc(account, DISC_SIZE, appearance))
        .with_uniform_padding(RING_WIDTH)
        .with_background(appearance.theme().background())
        .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
        .finish();
    // The icon's circle is painted at the top left whatever box surrounds it, so measure from there.
    let offset = if has_status_badge {
        OFFSET_ABOVE_BADGE
    } else {
        OFFSET
    };
    // An agent icon is only as wide as its circle: keep the disc clear of the row's text.
    let reserved_space = ConstrainedBox::new(Empty::new().finish())
        .with_width(total_size)
        .with_height(total_size)
        .finish();
    let mut stack = Stack::new().with_child(reserved_space).with_child(icon);
    stack.add_positioned_child(
        disc_with_ring,
        OffsetPositioning::offset_from_parent(
            vec2f(offset.0, offset.1),
            ParentOffsetBounds::Unbounded,
            ParentAnchor::TopLeft,
            ChildAnchor::TopLeft,
        ),
    );
    stack.finish()
}
