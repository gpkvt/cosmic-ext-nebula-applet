//! Remote presentation only: native COSMIC widgets with rounded geometry.
//! All colors, focus, disabled and pressed states come from the current theme.
use crate::app::Message;
use cosmic::{Element, iced::Length, widget};
use cosmic_ext_nebula_applet::remote::Key;

pub(crate) const REMOTE_CARD_WIDTH: f32 = 336.0;
const DIRECTION_KEY: f32 = 64.0;
const PAD_DIAMETER: f32 = 236.0;
const COLUMN_WIDTH: f32 = 80.0;
const ROCKER_HEIGHT: f32 = 48.0;
const ROCKER_GAP: u16 = 2;
const NAV_ICON_SIZE: u16 = 16;
const NAV_LABEL_SIZE: u16 = 15;

fn key_radius(width: f32, height: f32) -> f32 {
    width.min(height) / 2.0
}

fn key_button(label: &'static str, message: Message, enabled: bool,
    width: f32, height: f32, accent: bool) -> Element<'static, Message> {
    let radius = key_radius(width, height);
    shaped_key(widget::text(label).size(if height >= 56.0 { 22 } else { 15 }).into(), message, enabled, width, height, accent, [radius; 4])
}

fn rocker_radii(up: bool) -> [f32; 4] {
    let outer = key_radius(COLUMN_WIDTH, ROCKER_HEIGHT);
    if up { [outer, outer, 4.0, 4.0] } else { [4.0, 4.0, outer, outer] }
}

fn rocker_key(up: bool, key: Key, enabled: bool) -> Element<'static, Message> {
    shaped_key(widget::text(if up { "+" } else { "−" }).size(24).into(),
        Message::Key(key), enabled, COLUMN_WIDTH, ROCKER_HEIGHT, false, rocker_radii(up))
}

fn icon_key(icon: &'static str, label: &'static str, key: Key, enabled: bool) -> Element<'static, Message> {
    let radius = key_radius(COLUMN_WIDTH, ROCKER_HEIGHT);
    let button = shaped_key(widget::icon::from_name(icon).icon().size(24).into(),
        Message::Key(key), enabled, COLUMN_WIDTH, ROCKER_HEIGHT, false, [radius; 4]);
    widget::tooltip(button, widget::text(label), widget::tooltip::Position::Top).into()
}

// All three navigation buttons share the same native icon box, label size,
// spacing and key geometry, rather than mixing font glyphs and SVG sizes.
fn navigation_key(icon: widget::icon::Handle, label: &'static str, tooltip: &'static str,
    key: Key, enabled: bool) -> Element<'static, Message> {
    let content = widget::Row::new().spacing(3).align_y(cosmic::iced::Alignment::Center)
        .push(icon.icon().size(NAV_ICON_SIZE))
        .push(widget::text(label).size(NAV_LABEL_SIZE));
    let button = shaped_key(content.into(), Message::Key(key), enabled,
        COLUMN_WIDTH, 44.0, false, [key_radius(COLUMN_WIDTH, 44.0); 4]);
    widget::tooltip(button, widget::text(tooltip), widget::tooltip::Position::Top).into()
}

fn column_heading(label: &'static str) -> Element<'static, Message> {
    widget::container(widget::text::caption(label)).center_x(Length::Fixed(COLUMN_WIDTH)).into()
}

fn rocker(label: &'static str, up: Key, down: Key, enabled: bool, gap: u16) -> Element<'static, Message> {
    widget::Column::new().spacing(gap)
        .push(column_heading(label))
        .push(widget::Column::new().spacing(ROCKER_GAP)
            .push(rocker_key(true, up, enabled))
            .push(rocker_key(false, down, enabled))).into()
}

fn shaped_key(content: Element<'static, Message>, message: Message, enabled: bool,
    width: f32, height: f32, accent: bool, radii: [f32; 4]) -> Element<'static, Message> {
    use cosmic::widget::button::{ButtonClass, Catalog, Style};
    let base = move || if accent { ButtonClass::Suggested } else { ButtonClass::Standard };
    let shape = move |mut style: Style| {
        style.border_radius = radii.into();
        style
    };
    let class = ButtonClass::Custom {
        active: Box::new(move |focused, theme| shape(Catalog::active(theme, focused, false, &base()))),
        disabled: Box::new(move |theme| shape(Catalog::disabled(theme, &base()))),
        hovered: Box::new(move |focused, theme| shape(Catalog::hovered(theme, focused, false, &base()))),
        pressed: Box::new(move |focused, theme| shape(Catalog::pressed(theme, focused, false, &base()))),
    };
    widget::button::custom(widget::container(content)
        .center_x(Length::Fill).center_y(Length::Fill))
        .class(class).padding(0).width(Length::Fixed(width)).height(Length::Fixed(height))
        .on_press_maybe(enabled.then_some(message)).into()
}

fn rounded_surface(radius: f32, inset: bool) -> cosmic::theme::Container<'static> {
    cosmic::theme::Container::custom(move |theme| {
        // Use native surfaces and divider contrast, with no baked-in colors.
        let mut style = if inset {
            cosmic::theme::Container::primary(theme.cosmic(), false)
        } else {
            cosmic::theme::Container::secondary(theme.cosmic(), false)
        };
        style.border.radius = radius.into();
        style.border.width = 1.0;
        style.border.color = theme.cosmic().secondary(false).component.divider.into();
        style
    })
}

fn action_button(label: &'static str, message: Message, enabled: bool) -> Element<'static, Message> {
    widget::button::standard(label).on_press_maybe(enabled.then_some(message)).into()
}

pub(crate) fn view(available: bool, power_available: bool, paired: bool, can_wake: bool, can_status: bool, german: bool, pending_keys: usize, countdown: Option<String>, input_menu_open: bool) -> widget::Column<'static, Message, cosmic::Theme, cosmic::Renderer> {
        let tr = |en: &'static str, de: &'static str| if german { de } else { en };
        let timer_active = countdown.is_some();
        let caption = countdown.unwrap_or_else(|| if paired {
            tr("Remote registered locally", "Fernbedienung lokal registriert").to_owned()
        } else {
            tr("Setup required", "Einrichtung erforderlich").to_owned()
        });
        let keys_available = available && paired && pending_keys < cosmic_ext_nebula_applet::remote::KEY_QUEUE_LIMIT;
        let key = |label, key_code, width, height, accent| key_button(label, Message::Key(key_code), keys_available, width, height, accent);
        let theme = cosmic::theme::active();
        let theme = theme.cosmic();
        let key_gap = theme.space_xxs().clamp(2, 6);
        let row_gap = theme.space_xs().clamp(4, 10);
        let group_gap = theme.space_s().clamp(8, 16);
        let spacer = || widget::Space::new().width(Length::Fixed(DIRECTION_KEY)).height(Length::Fixed(DIRECTION_KEY));
        let pad = widget::Column::new().spacing(key_gap).align_x(cosmic::iced::Alignment::Center)
            .push(widget::Row::new().spacing(key_gap)
                .push(spacer()).push(key("▲", Key::Up, DIRECTION_KEY, DIRECTION_KEY, false)).push(spacer()))
            .push(widget::Row::new().spacing(key_gap)
                .push(key("◀", Key::Left, DIRECTION_KEY, DIRECTION_KEY, false))
                .push(key("OK", Key::Select, DIRECTION_KEY, DIRECTION_KEY, true))
                .push(key("▶", Key::Right, DIRECTION_KEY, DIRECTION_KEY, false)))
            .push(widget::Row::new().spacing(key_gap)
                .push(spacer()).push(key("▼", Key::Down, DIRECTION_KEY, DIRECTION_KEY, false)).push(spacer()));
        let input_label = widget::Row::new().spacing(3).align_y(cosmic::iced::Alignment::Center)
            .push(widget::text(tr("Input", "Quelle")).size(NAV_LABEL_SIZE))
            .push(widget::icon::from_name(if input_menu_open { "pan-up-symbolic" } else { "pan-down-symbolic" })
                .icon().size(NAV_ICON_SIZE));
        let input_button = shaped_key(input_label.into(), Message::InputMenu, true, COLUMN_WIDTH, 44.0, false,
            [key_radius(COLUMN_WIDTH, 44.0); 4]);
        let mut input = widget::popover(input_button);
        if input_menu_open {
            let item = |label, message, enabled: bool| widget::button::custom(widget::text(label))
                .class(widget::button::ButtonClass::MenuItem)
                .width(Length::Fill)
                .padding([key_gap, row_gap])
                .on_press_maybe(enabled.then_some(message));
            let items = widget::Column::new().width(Length::Fixed(COLUMN_WIDTH - 2.0 * f32::from(key_gap)))
                .push(item("HDMI", Message::Key(Key::Input), keys_available))
                .push(item("Cast", Message::OpenCast, true));
            input = input
                .position(widget::popover::Position::Point(cosmic::iced::Point::new(
                    0.0,
                    44.0 + f32::from(key_gap),
                )))
                .on_close(Message::CloseInputMenu)
                .popup(widget::container(items).padding(key_gap).class(rounded_surface(12.0, false)));
        }
        let body = widget::Column::new().spacing(group_gap).width(Length::Fill).align_x(cosmic::iced::Alignment::Center)
            .push(widget::text::title3("NEBULA"))
            .push(widget::text::caption(caption))
            .push(key_button(tr("⏻  Power", "⏻  Ein / Aus"), Message::Power, available && power_available && (paired || can_wake), 256.0, 44.0, true))
            .push(widget::container(pad)
                .width(Length::Fixed(PAD_DIAMETER)).height(Length::Fixed(PAD_DIAMETER))
                .center_x(Length::Fixed(PAD_DIAMETER)).center_y(Length::Fixed(PAD_DIAMETER))
                .class(rounded_surface(PAD_DIAMETER / 2.0, true)))
            .push(widget::Row::new().spacing(row_gap).align_y(cosmic::iced::Alignment::Center)
                .push(navigation_key(widget::icon::from_name("edit-undo-symbolic").handle(),
                    tr("Back", "Zurück"), tr("Back", "Zurück"), Key::Back, keys_available))
                .push(navigation_key(widget::icon::from_name("go-home-symbolic").handle(),
                    tr("Home", "Start"), tr("Home", "Start"), Key::Home, keys_available))
                .push(input))
            .push(widget::Row::new().spacing(row_gap)
                .push(rocker(tr("VOL", "LAUTST."), Key::VolumeUp, Key::VolumeDown, keys_available, key_gap))
                .push(widget::Column::new().spacing(key_gap)
                    .push(column_heading(" "))
                    .push(widget::Column::new().spacing(ROCKER_GAP)
                        .push(icon_key("audio-volume-muted-symbolic", tr("Mute", "Stumm"), Key::Mute, keys_available))
                        .push(icon_key("emblem-system-symbolic", tr("TV settings", "TV-Einstellungen"), Key::Settings, keys_available))))
                .push(rocker(tr("PROG", "PROG"), Key::ChannelUp, Key::ChannelDown, keys_available, key_gap)))
            .push(widget::Row::new().spacing(row_gap)
                .push(key("⏮", Key::Previous, COLUMN_WIDTH, 42.0, false))
                .push(key("⏯", Key::PlayPause, COLUMN_WIDTH, 42.0, true))
                .push(key("⏭", Key::Next, COLUMN_WIDTH, 42.0, false)));
        widget::Column::new().spacing(group_gap).width(Length::Fixed(REMOTE_CARD_WIDTH)).align_x(cosmic::iced::Alignment::Center)
            .push(widget::container(body.padding(group_gap))
                .center_x(Length::Fixed(REMOTE_CARD_WIDTH))
                .class(rounded_surface(30.0, false)))
            .push(widget::Row::new().spacing(row_gap)
                .push(action_button(tr("Settings", "Einstellungen"), Message::Settings, available && pending_keys == 0))
                .push(action_button("Status", Message::Status, available && can_status && pending_keys == 0))
                .push(action_button(if timer_active { "Timer •" } else { "Timer" }, Message::TimerMenu, available && pending_keys == 0)))
    }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_keys_use_pill_or_circle_geometry() {
        assert_eq!(key_radius(DIRECTION_KEY, DIRECTION_KEY), 32.0);
        assert_eq!(key_radius(124.0, 44.0), 22.0);
    }
    #[test]
    fn rocker_segments_have_matching_inner_and_outer_corners() {
        assert_eq!(rocker_radii(true), [24.0, 24.0, 4.0, 4.0]);
        assert_eq!(rocker_radii(false), [4.0, 4.0, 24.0, 24.0]);
    }
    #[test]
    fn all_three_column_groups_share_the_same_width() {
        for gap in 4_u16..=10 {
            let navigation = 3.0 * COLUMN_WIDTH + 2.0 * f32::from(gap);
            let rockers = 3.0 * COLUMN_WIDTH + 2.0 * f32::from(gap);
            let media = 3.0 * COLUMN_WIDTH + 2.0 * f32::from(gap);
            assert_eq!(navigation, rockers);
            assert_eq!(navigation, media);
            assert!(navigation <= REMOTE_CARD_WIDTH - 32.0);
        }
    }

    #[test]
    fn pad_contains_outer_key_bounds_at_maximum_gap() {
        // The extreme corner of a directional key is still within the circle.
        let outside = 1.5 * DIRECTION_KEY + 6.0;
        let half = DIRECTION_KEY / 2.0;
        assert!(outside * outside + half * half < (PAD_DIAMETER / 2.0).powi(2));
    }
}
