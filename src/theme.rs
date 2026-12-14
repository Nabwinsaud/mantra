//! Color themes. The UI reads every color from the current theme; `Mantra` keeps the terminal's
//! own background and ANSI colors, the others paint their own palette.

use std::sync::atomic::{AtomicUsize, Ordering};

use ratatui::style::Color;

/// One palette. Slots are named after the roles the UI gives them (`yellow` is the highlight,
/// `black` is text drawn on it, `white` is strong text), so light themes map them accordingly.
#[derive(Debug)]
pub struct Theme {
    pub name: &'static str,
    pub description: &'static str,
    /// Painted behind everything; None keeps the terminal's background.
    pub bg: Option<Color>,
    pub fg: Color,
    pub cyan: Color,
    pub dim: Color,
    pub rule: Color,
    pub selected_bg: Color,
    pub surface: Color,
    pub raised: Color,
    pub highlight: Color,
    pub black: Color,
    pub dark_gray: Color,
    pub gray: Color,
    pub white: Color,
    pub red: Color,
    pub green: Color,
    pub yellow: Color,
    pub blue: Color,
    pub magenta: Color,
    pub light_blue: Color,
}

const fn hex(value: u32) -> Color {
    Color::Rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "Mantra",
        description: "default · your terminal's own colors",
        bg: None,
        fg: Color::Reset,
        cyan: Color::Cyan,
        dim: Color::Rgb(120, 126, 150),
        rule: Color::Rgb(60, 64, 82),
        selected_bg: Color::Rgb(42, 46, 62),
        surface: Color::Rgb(31, 34, 46),
        raised: Color::Rgb(35, 38, 52),
        highlight: Color::Rgb(45, 48, 60),
        black: Color::Black,
        dark_gray: Color::DarkGray,
        gray: Color::Gray,
        white: Color::White,
        red: Color::Red,
        green: Color::Green,
        yellow: Color::Yellow,
        blue: Color::Blue,
        magenta: Color::Magenta,
        light_blue: Color::LightBlue,
    },
    Theme {
        name: "Tokyo Night",
        description: "dark · deep blue night",
        bg: Some(hex(0x1a1b26)),
        fg: hex(0xc0caf5),
        cyan: hex(0x7dcfff),
        dim: hex(0x565f89),
        rule: hex(0x3b4261),
        selected_bg: hex(0x283457),
        surface: hex(0x16161e),
        raised: hex(0x1f2335),
        highlight: hex(0x292e42),
        black: hex(0x15161e),
        dark_gray: hex(0x545c7e),
        gray: hex(0xa9b1d6),
        white: hex(0xc0caf5),
        red: hex(0xf7768e),
        green: hex(0x9ece6a),
        yellow: hex(0xe0af68),
        blue: hex(0x3d59a1),
        magenta: hex(0xbb9af7),
        light_blue: hex(0x7aa2f7),
    },
    Theme {
        name: "Tokyo Night Storm",
        description: "dark · stormy slate blue",
        bg: Some(hex(0x24283b)),
        fg: hex(0xc0caf5),
        cyan: hex(0x7dcfff),
        dim: hex(0x565f89),
        rule: hex(0x3b4261),
        selected_bg: hex(0x2e3c64),
        surface: hex(0x1f2335),
        raised: hex(0x292e42),
        highlight: hex(0x343a55),
        black: hex(0x1d202f),
        dark_gray: hex(0x545c7e),
        gray: hex(0xa9b1d6),
        white: hex(0xc0caf5),
        red: hex(0xf7768e),
        green: hex(0x9ece6a),
        yellow: hex(0xe0af68),
        blue: hex(0x3d59a1),
        magenta: hex(0xbb9af7),
        light_blue: hex(0x7aa2f7),
    },
    Theme {
        name: "Catppuccin Mocha",
        description: "dark · soft pastel",
        bg: Some(hex(0x1e1e2e)),
        fg: hex(0xcdd6f4),
        cyan: hex(0x89dceb),
        dim: hex(0x7f849c),
        rule: hex(0x45475a),
        selected_bg: hex(0x313244),
        surface: hex(0x181825),
        raised: hex(0x232334),
        highlight: hex(0x313244),
        black: hex(0x11111b),
        dark_gray: hex(0x6c7086),
        gray: hex(0xa6adc8),
        white: hex(0xcdd6f4),
        red: hex(0xf38ba8),
        green: hex(0xa6e3a1),
        yellow: hex(0xf9e2af),
        blue: hex(0x89b4fa),
        magenta: hex(0xcba6f7),
        light_blue: hex(0x74c7ec),
    },
    Theme {
        name: "Catppuccin Latte",
        description: "light · soft pastel",
        bg: Some(hex(0xeff1f5)),
        fg: hex(0x4c4f69),
        cyan: hex(0x04a5e5),
        dim: hex(0x8c8fa1),
        rule: hex(0xbcc0cc),
        selected_bg: hex(0xccd0da),
        surface: hex(0xe6e9ef),
        raised: hex(0xdce0e8),
        highlight: hex(0xccd0da),
        black: hex(0xeff1f5),
        dark_gray: hex(0x9ca0b0),
        gray: hex(0x6c6f85),
        white: hex(0x4c4f69),
        red: hex(0xd20f39),
        green: hex(0x40a02b),
        yellow: hex(0xdf8e1d),
        blue: hex(0x1e66f5),
        magenta: hex(0x8839ef),
        light_blue: hex(0x209fb5),
    },
    Theme {
        name: "Gruvbox Dark",
        description: "dark · warm retro",
        bg: Some(hex(0x282828)),
        fg: hex(0xebdbb2),
        cyan: hex(0x8ec07c),
        dim: hex(0x928374),
        rule: hex(0x504945),
        selected_bg: hex(0x3c3836),
        surface: hex(0x1d2021),
        raised: hex(0x32302f),
        highlight: hex(0x3c3836),
        black: hex(0x1d2021),
        dark_gray: hex(0x7c6f64),
        gray: hex(0xa89984),
        white: hex(0xfbf1c7),
        red: hex(0xfb4934),
        green: hex(0xb8bb26),
        yellow: hex(0xfabd2f),
        blue: hex(0x458588),
        magenta: hex(0xd3869b),
        light_blue: hex(0x83a598),
    },
    Theme {
        name: "Nord",
        description: "dark · arctic blue",
        bg: Some(hex(0x2e3440)),
        fg: hex(0xd8dee9),
        cyan: hex(0x88c0d0),
        dim: hex(0x7b88a1),
        rule: hex(0x4c566a),
        selected_bg: hex(0x434c5e),
        surface: hex(0x2a303c),
        raised: hex(0x3b4252),
        highlight: hex(0x434c5e),
        black: hex(0x2e3440),
        dark_gray: hex(0x616e88),
        gray: hex(0xb9bfca),
        white: hex(0xeceff4),
        red: hex(0xbf616a),
        green: hex(0xa3be8c),
        yellow: hex(0xebcb8b),
        blue: hex(0x5e81ac),
        magenta: hex(0xb48ead),
        light_blue: hex(0x81a1c1),
    },
    Theme {
        name: "Dracula",
        description: "dark · vivid purple and pink",
        bg: Some(hex(0x282a36)),
        fg: hex(0xf8f8f2),
        cyan: hex(0x8be9fd),
        dim: hex(0x6272a4),
        rule: hex(0x44475a),
        selected_bg: hex(0x44475a),
        surface: hex(0x21222c),
        raised: hex(0x2c2e3a),
        highlight: hex(0x343746),
        black: hex(0x21222c),
        dark_gray: hex(0x6272a4),
        gray: hex(0xbfbfbf),
        white: hex(0xffffff),
        red: hex(0xff5555),
        green: hex(0x50fa7b),
        yellow: hex(0xf1fa8c),
        blue: hex(0x6272a4),
        magenta: hex(0xff79c6),
        light_blue: hex(0xbd93f9),
    },
    Theme {
        name: "Rosé Pine",
        description: "dark · muted rose and pine",
        bg: Some(hex(0x191724)),
        fg: hex(0xe0def4),
        cyan: hex(0xebbcba),
        dim: hex(0x6e6a86),
        rule: hex(0x403d52),
        selected_bg: hex(0x26233a),
        surface: hex(0x1f1d2e),
        raised: hex(0x21202e),
        highlight: hex(0x26233a),
        black: hex(0x191724),
        dark_gray: hex(0x524f67),
        gray: hex(0x908caa),
        white: hex(0xe0def4),
        red: hex(0xeb6f92),
        green: hex(0x9ccfd8),
        yellow: hex(0xf6c177),
        blue: hex(0x31748f),
        magenta: hex(0xc4a7e7),
        light_blue: hex(0x9ccfd8),
    },
    Theme {
        name: "One Dark",
        description: "dark · Atom's classic",
        bg: Some(hex(0x282c34)),
        fg: hex(0xabb2bf),
        cyan: hex(0x56b6c2),
        dim: hex(0x5c6370),
        rule: hex(0x3e4451),
        selected_bg: hex(0x2c313c),
        surface: hex(0x21252b),
        raised: hex(0x2c313a),
        highlight: hex(0x3e4451),
        black: hex(0x21252b),
        dark_gray: hex(0x4b5263),
        gray: hex(0x9da5b4),
        white: hex(0xdcdfe4),
        red: hex(0xe06c75),
        green: hex(0x98c379),
        yellow: hex(0xe5c07b),
        blue: hex(0x3b5070),
        magenta: hex(0xc678dd),
        light_blue: hex(0x61afef),
    },
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The theme the UI draws with.
pub fn current() -> &'static Theme {
    &THEMES[index()]
}

pub fn index() -> usize {
    CURRENT.load(Ordering::Relaxed).min(THEMES.len() - 1)
}

pub fn set(index: usize) {
    CURRENT.store(index.min(THEMES.len() - 1), Ordering::Relaxed);
}

/// The theme's index by its name, as stored in settings (case-insensitive).
pub fn find(name: &str) -> Option<usize> {
    THEMES
        .iter()
        .position(|theme| theme.name.eq_ignore_ascii_case(name.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_found_by_name_and_mantra_is_first() {
        assert_eq!(THEMES[0].name, "Mantra");
        assert_eq!(find("tokyo night"), Some(1));
        assert_eq!(find("nope"), None);
        assert_eq!(hex(0x1a1b26), Color::Rgb(0x1a, 0x1b, 0x26));
    }
}
