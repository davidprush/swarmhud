//! Themes. Token set = llm.asm os/theme.inc (24 colours) plus "ink" (strongest text).
//!
//! - HUDdy: David's HUDdy palette (davidprush/huddy-themes PALETTE.md, HUDdy Themes 1.1 /
//!   Soft Contrast Spec 1.0 = the VS Code theme davidprush.huddy-theme tokens). No invented colours.
//! - Matrix: llm.asm preset "matrix" (os/os_data.inc k_th_preset_matrix).
//! - Fault: llm.asm preset "doom", which the repo uses as its fault theme (k_th_preset_doom).

use ratatui::style::Color;

/// 24-bit colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    const fn hex(v: u32) -> Rgb { Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8) }
    /// "#rrggbb".
    pub fn to_hex(self) -> String { format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2) }
}

macro_rules! tokens {
    ($($(#[$m:meta])* $name:ident),+ $(,)?) => {
        /// Theme tokens (llm.asm order plus ink).
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Tokens { $($(#[$m])* pub $name: Rgb),+ }
        /// Tokens resolved to terminal colours.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Palette { $($(#[$m])* pub $name: Color),+ }
        impl Tokens {
            fn resolve(&self, mode: ColorMode) -> Palette { Palette { $($name: mode.color(self.$name)),+ } }
            /// (name, colour) pairs, for docs and tests.
            pub fn named(&self) -> Vec<(&'static str, Rgb)> { vec![$((stringify!($name), self.$name)),+] }
        }
    };
}
tokens!(
    /// Screen background.
    canvas,
    /// Card fill.
    panel,
    /// Chat pane fill.
    chat,
    /// Top and bottom bar fill.
    bar,
    /// Chart background.
    plot,
    /// Unfilled bar track.
    track,
    /// Card borders.
    border,
    /// Focused border, active tab outline.
    focus,
    /// Dividers.
    grid,
    /// Titles and highlights (cyan).
    accent,
    /// Charts (teal).
    teal,
    /// Values (green).
    green,
    /// Secondary green.
    lime,
    /// Accents (amber).
    amber,
    /// Errors (red).
    red,
    /// Memory (lavender).
    violet,
    /// Body text.
    text,
    /// Labels.
    muted,
    /// Faint text.
    dim,
    /// Swarm / node speaker colour.
    you_fg,
    /// Model speaker colour.
    ai_fg,
    /// Badge background.
    pill_bg,
    /// Dim chart start.
    spark,
    /// Dim throughput start.
    tps,
    /// Strongest text (chat body).
    ink,
);

/// The three themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeId {
    /// HUDdy (default).
    Huddy,
    /// Matrix.
    Matrix,
    /// Fault.
    Fault,
}

impl ThemeId {
    /// All themes in cycle order.
    pub const ALL: [ThemeId; 3] = [ThemeId::Huddy, ThemeId::Matrix, ThemeId::Fault];
    /// Lowercase name (file names, flags).
    pub fn name(self) -> &'static str { match self { ThemeId::Huddy => "huddy", ThemeId::Matrix => "matrix", ThemeId::Fault => "fault" } }
    /// Parse a name.
    pub fn parse(s: &str) -> Option<Self> { Self::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(s)) }
    /// Next theme in the cycle.
    pub fn next(self) -> Self { match self { ThemeId::Huddy => ThemeId::Matrix, ThemeId::Matrix => ThemeId::Fault, ThemeId::Fault => ThemeId::Huddy } }
    /// Token values.
    pub fn tokens(self) -> Tokens { match self { ThemeId::Huddy => HUDDY, ThemeId::Matrix => MATRIX, ThemeId::Fault => FAULT } }
}

const fn t(v: [u32; 25]) -> Tokens {
    Tokens {
        canvas: Rgb::hex(v[0]), panel: Rgb::hex(v[1]), chat: Rgb::hex(v[2]), bar: Rgb::hex(v[3]),
        plot: Rgb::hex(v[4]), track: Rgb::hex(v[5]), border: Rgb::hex(v[6]), focus: Rgb::hex(v[7]),
        grid: Rgb::hex(v[8]), accent: Rgb::hex(v[9]), teal: Rgb::hex(v[10]), green: Rgb::hex(v[11]),
        lime: Rgb::hex(v[12]), amber: Rgb::hex(v[13]), red: Rgb::hex(v[14]), violet: Rgb::hex(v[15]),
        text: Rgb::hex(v[16]), muted: Rgb::hex(v[17]), dim: Rgb::hex(v[18]), you_fg: Rgb::hex(v[19]),
        ai_fg: Rgb::hex(v[20]), pill_bg: Rgb::hex(v[21]), spark: Rgb::hex(v[22]), tps: Rgb::hex(v[23]),
        ink: Rgb::hex(v[24]),
    }
}

/// HUDdy 1.1 tokens mapped onto the llm.asm slots (see docs/THEMES.md for the mapping).
pub const HUDDY: Tokens = t([
    0x080e19, 0x0d192c, 0x080e19, 0x112138, // background, surface, background, panel-2
    0x080e19, 0x1b2e41, 0x47aac2, 0x3ef0ff, // background, hairline, corner bracket, neon cyan
    0x275e6d, 0x5ee1ff, 0x64d2ff, 0x3dffa8, // pane border, accent cyan, midnight blue, OK green
    0x77ffc2, 0xffb547, 0xff5470, 0xc792ff, // bright green, warn amber, danger red, magenta (derived)
    0xc2cfdc, 0x7d93ad, 0x5e7084, 0x3dffa8, // text, muted, faint, OK green
    0x5ee1ff, 0x142c3d, 0x2a586d, 0x684c23, // accent, selected tint, dim graph blue, dim graph amber
    0xd6e4f2,                               // ink-high
]);
/// llm.asm preset "matrix".
pub const MATRIX: Tokens = t([
    0x020a04, 0x061a0b, 0x041207, 0x08220f, 0x030e06, 0x0a2812, 0x14532d, 0x00ff88,
    0x0c3318, 0x00ff88, 0x22ff99, 0x00e676, 0x4ade80, 0xa3e635, 0xff4466, 0x34d399,
    0xd1fae5, 0x4ade80, 0x166534, 0x00ff88, 0x6ee7b7, 0x0b2d16, 0x065f36, 0x3f6212,
    0xd1fae5,
]);
/// llm.asm preset "doom" (the repo's fault theme).
pub const FAULT: Tokens = t([
    0x120608, 0x1d0b0e, 0x17080b, 0x260e12, 0x140709, 0x2e1217, 0x5c1c24, 0xff2a40,
    0x381218, 0xff2a40, 0xff6b35, 0xf97316, 0xfacc15, 0xfb923c, 0xff1744, 0xe879f9,
    0xfde8e8, 0xc08088, 0x6e353d, 0xfacc15, 0xff4d5e, 0x361117, 0x7f1d1d, 0x7c2d12,
    0xfde8e8,
]);

/// How colours are sent to the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    /// 24-bit (Ghostty, Terminal.app on macOS 26+).
    TrueColor,
    /// xterm 256-colour fallback.
    Ansi256,
}

impl ColorMode {
    /// Pick from $COLORTERM / $TERM_PROGRAM / $TERM.
    pub fn detect(colorterm: Option<&str>, term_program: Option<&str>, term: Option<&str>) -> Self {
        let ct = colorterm.unwrap_or("").to_ascii_lowercase();
        if ct.contains("truecolor") || ct.contains("24bit") { return ColorMode::TrueColor; }
        if matches!(term_program, Some("ghostty") | Some("iTerm.app") | Some("WezTerm")) { return ColorMode::TrueColor; }
        if term.unwrap_or("").contains("ghostty") { return ColorMode::TrueColor; }
        ColorMode::Ansi256
    }
    /// Map a colour for this mode.
    pub fn color(self, c: Rgb) -> Color {
        match self { ColorMode::TrueColor => Color::Rgb(c.0, c.1, c.2), ColorMode::Ansi256 => Color::Indexed(xterm256(c)) }
    }
}

/// Nearest xterm-256 index (6x6x6 cube or grey ramp).
pub fn xterm256(c: Rgb) -> u8 {
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| -> usize { (0..6).min_by_key(|&i| (STEPS[i] as i32 - v as i32).abs()).unwrap_or(0) };
    let (r, g, b) = (near(c.0), near(c.1), near(c.2));
    let cube = (STEPS[r], STEPS[g], STEPS[b]);
    let d = |a: (u8, u8, u8)| -> i32 {
        let (x, y, z) = (a.0 as i32 - c.0 as i32, a.1 as i32 - c.1 as i32, a.2 as i32 - c.2 as i32);
        x * x + y * y + z * z
    };
    let avg = (c.0 as u32 + c.1 as u32 + c.2 as u32) / 3;
    let gi = (((avg as i32 - 8).max(0)) / 10).min(23) as u8;
    let gv = 8 + 10 * gi;
    if d((gv, gv, gv)) < d(cube) { 232 + gi } else { 16 + 36 * r as u8 + 6 * g as u8 + b as u8 }
}

/// A theme ready to draw with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Which theme.
    pub id: ThemeId,
    /// Colour mode.
    pub mode: ColorMode,
    /// Resolved colours.
    pub p: Palette,
}

impl Theme {
    /// Build a theme.
    pub fn new(id: ThemeId, mode: ColorMode) -> Self { Theme { id, mode, p: id.tokens().resolve(mode) } }
    /// Default theme (HUDdy, truecolor).
    pub fn huddy() -> Self { Self::new(ThemeId::Huddy, ColorMode::TrueColor) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn huddy_matches_palette_md() {
        let h = ThemeId::Huddy.tokens();
        assert_eq!(h.canvas.to_hex(), "#080e19");
        assert_eq!(h.accent.to_hex(), "#5ee1ff");
        assert_eq!(h.green.to_hex(), "#3dffa8");
        assert_eq!(h.amber.to_hex(), "#ffb547");
        assert_eq!(h.red.to_hex(), "#ff5470");
        assert_eq!(h.violet.to_hex(), "#c792ff");
    }
    #[test]
    fn repo_presets() {
        assert_eq!(ThemeId::Matrix.tokens().canvas.to_hex(), "#020a04");
        assert_eq!(ThemeId::Fault.tokens().canvas.to_hex(), "#120608");
    }
    #[test]
    fn cycle_and_parse() {
        assert_eq!(ThemeId::Huddy.next().next().next(), ThemeId::Huddy);
        assert_eq!(ThemeId::parse("MATRIX"), Some(ThemeId::Matrix));
        assert_eq!(ThemeId::parse("doom"), None);
    }
    #[test]
    fn ansi_fallback() {
        assert_eq!(xterm256(Rgb(0, 0, 0)), 16);
        assert_eq!(xterm256(Rgb(255, 255, 255)), 231);
        assert_eq!(ColorMode::detect(None, Some("Apple_Terminal"), Some("xterm-256color")), ColorMode::Ansi256);
        assert_eq!(ColorMode::detect(Some("truecolor"), Some("Apple_Terminal"), None), ColorMode::TrueColor);
        assert_eq!(ColorMode::detect(None, Some("ghostty"), None), ColorMode::TrueColor);
    }
}
