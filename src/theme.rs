use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// Family name of the bundled ZCOOL/仓耳渔阳体 font (`assets/zcool-cryyt.ttf`).
/// Matches the original repo's `@font-face { font-family: 'ZCOOLCuiYuan' }`.
pub const FONT_FAMILY: &str = "TsangerYuYangT W03";

/// Load the original app font into the GPUI text system.
pub fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![Cow::Borrowed(include_bytes!("../assets/zcool-cryyt.ttf"))];
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("failed to load app font: {error:#}");
    }
}

/// Resolve a stored `color_mode` value ("system" | "light" | "dark") to a theme mode.
pub fn resolve_mode(cx: &App, color_mode: &str) -> ThemeMode {
    match color_mode {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        _ => {
            let appearance: ThemeMode = cx.window_appearance().into();
            appearance
        }
    }
}

/// Apply the GPUI Kit theme and then overlay the original repo's palette.
pub fn apply_theme(cx: &mut App, mode: ThemeMode) {
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| {
        let dark = mode.is_dark();

        let bg = if dark { 0x191b2c } else { 0xf5f7fa };
        let card = if dark { 0x1f2437 } else { 0xffffff };
        let border = if dark { 0x34364a } else { 0xe2e8f0 };
        let fg = if dark { 0xe2e8f0 } else { 0x1a202c };
        let elevated = if dark { 0x252a3e } else { 0xf1f5f9 };
        let accented = if dark { 0x2d3350 } else { 0xe2e8f0 };
        let hover = if dark { 0x2d3350 } else { 0xe8edf5 };
        let disabled = if dark { 0x629181 } else { 0xa0aec0 };

        let primary = rgb(0x009966);
        let primary_hover = rgb(0x00aa77);
        let primary_active = rgb(0x008a5c);
        let white = rgb(0xffffff);

        let danger = rgb(0xef4444);
        let danger_hover = rgb(0xdc2626);
        let success = rgb(0x22c55e);
        let warning = rgb(0xf59e0b);
        let info = rgb(0x3b82f6);

        theme.font_family = FONT_FAMILY.into();
        theme.font_size = px(14.);

        let c = &mut theme.colors;

        c.background = rgb(bg).into();
        c.foreground = rgb(fg).into();
        c.border = rgb(border).into();
        c.input = rgb(border).into();
        c.caret = primary.into();
        c.ring = primary.into();

        c.primary = primary.into();
        c.primary_hover = primary_hover.into();
        c.primary_active = primary_active.into();
        c.primary_foreground = white.into();

        c.secondary = rgb(card).into();
        c.secondary_hover = rgb(elevated).into();
        c.secondary_active = rgb(accented).into();
        c.secondary_foreground = rgb(fg).into();

        c.muted = rgb(elevated).into();
        c.muted_foreground = if dark {
            hsla(0., 0., 1., 0.5)
        } else {
            hsla(0., 0., 0., 0.5)
        };

        c.accent = rgb(accented).into();
        c.accent_foreground = rgb(fg).into();
        c.popover = rgb(card).into();
        c.popover_foreground = rgb(fg).into();

        c.title_bar = rgb(card).into();
        c.title_bar_border = rgb(border).into();

        c.button = rgb(card).into();
        c.button_hover = rgb(hover).into();
        c.button_active = rgb(accented).into();
        c.button_foreground = rgb(fg).into();

        c.button_primary = primary.into();
        c.button_primary_hover = primary_hover.into();
        c.button_primary_active = primary_active.into();
        c.button_primary_foreground = white.into();

        c.button_danger = danger.into();
        c.button_danger_hover = danger_hover.into();
        c.button_danger_active = danger_hover.into();
        c.button_danger_foreground = white.into();

        c.button_success = success.into();
        c.button_success_hover = rgb(0x16a34a).into();
        c.button_success_active = rgb(0x16a34a).into();
        c.button_success_foreground = white.into();

        c.button_warning = warning.into();
        c.button_warning_hover = rgb(0xd97706).into();
        c.button_warning_active = rgb(0xd97706).into();
        c.button_warning_foreground = white.into();

        c.button_info = info.into();
        c.button_info_hover = rgb(0x2563eb).into();
        c.button_info_active = rgb(0x2563eb).into();
        c.button_info_foreground = white.into();

        c.button_secondary = rgb(card).into();
        c.button_secondary_hover = rgb(hover).into();
        c.button_secondary_active = rgb(accented).into();
        c.button_secondary_foreground = rgb(fg).into();

        c.danger = danger.into();
        c.danger_hover = danger_hover.into();
        c.danger_active = danger_hover.into();
        c.danger_foreground = white.into();

        c.success = success.into();
        c.success_hover = rgb(0x16a34a).into();
        c.success_active = rgb(0x16a34a).into();
        c.success_foreground = white.into();

        c.warning = warning.into();
        c.warning_hover = rgb(0xd97706).into();
        c.warning_active = rgb(0xd97706).into();
        c.warning_foreground = white.into();

        c.info = info.into();
        c.info_hover = rgb(0x2563eb).into();
        c.info_active = rgb(0x2563eb).into();
        c.info_foreground = white.into();

        c.link = primary.into();
        c.link_hover = primary_hover.into();
        c.link_active = primary_active.into();

        c.selection = hsla(0.444, 1.0, 0.3, 0.35);
        c.switch = rgb(border).into();
        c.switch_thumb = white.into();
        c.scrollbar = hsla(0., 0., 0., 0.);
        c.scrollbar_thumb = rgb(border).into();
        c.scrollbar_thumb_hover = rgb(disabled).into();
    });
}
