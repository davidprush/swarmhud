//! Key map (pure; the app translates terminal events into [Key]).

/// A key, independent of the terminal library.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Function key N.
    F(u8),
    /// Tab.
    Tab,
    /// Escape.
    Esc,
    /// Enter.
    Enter,
    /// Backspace.
    Backspace,
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Up arrow with Shift.
    ShiftUp,
    /// Down arrow with Shift.
    ShiftDown,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Home.
    Home,
    /// End.
    End,
    /// Printable character.
    Char(char),
    /// Ctrl + character.
    Ctrl(char),
    /// Anything else.
    Other,
}

/// What a key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing.
    None,
    /// Quit.
    Quit,
    /// Show the HUD (F1).
    ShowHud,
    /// Show apps (F2).
    ShowApps,
    /// Show the open app (F3).
    ShowApp,
    /// Open or close the Settings & Control menu (F4).
    ToggleMenu,
    /// Toggle focus (TAB, Ctrl+W).
    ToggleFocus,
    /// Focus the chat (ESC).
    FocusChat,
    /// Next theme (Ctrl+T).
    NextTheme,
    /// Theme by index: F5 HUDdy, F6 Matrix, F7 Fault.
    Theme(u8),
    /// Type a character into the chat input.
    Input(char),
    /// Delete the last input character.
    Backspace,
    /// Submit the input line.
    Submit,
    /// Recall previous chat input history entry (Up arrow in FOCUS:CHAT).
    HistoryPrev,
    /// Recall next chat input history entry (Down arrow in FOCUS:CHAT).
    HistoryNext,
    /// Scroll the chat transcript up by one page.
    ScrollPageUp,
    /// Scroll the chat transcript down by one page.
    ScrollPageDown,
    /// Scroll the chat transcript up by one row.
    ScrollLineUp,
    /// Scroll the chat transcript down by one row.
    ScrollLineDown,
    /// Scroll the chat transcript to the oldest rows.
    ScrollTop,
    /// Return the chat transcript to the live bottom.
    ScrollBottom,
    /// Force a full redraw (Ctrl+L).
    Redraw,
    /// Switch F1:HUD view backward (Left or [ when FOCUS:HUD).
    HudViewPrev,
    /// Switch F1:HUD view forward (Right or ] when FOCUS:HUD).
    HudViewNext,
}

/// Map a key. Keys are the llm.asm ones (TAB/Ctrl+W, F1, F2, F3, ESC) plus theme keys and quit.
pub fn map_key(k: Key) -> Action {
    match k {
        Key::F(1) => Action::ShowHud,
        Key::F(2) => Action::ShowApps,
        Key::F(3) => Action::ShowApp,
        Key::F(4) => Action::ToggleMenu,
        Key::F(5) => Action::Theme(0),
        Key::F(6) => Action::Theme(1),
        Key::F(7) => Action::Theme(2),
        Key::Tab | Key::Ctrl('w') => Action::ToggleFocus,
        Key::Esc => Action::FocusChat,
        Key::Ctrl('t') => Action::NextTheme,
        Key::Ctrl('c') | Key::Ctrl('q') => Action::Quit,
        Key::Ctrl('l') => Action::Redraw,
        Key::Enter => Action::Submit,
        Key::Backspace => Action::Backspace,
        Key::PageUp => Action::ScrollPageUp,
        Key::PageDown => Action::ScrollPageDown,
        Key::ShiftUp => Action::ScrollLineUp,
        Key::ShiftDown => Action::ScrollLineDown,
        Key::Home => Action::ScrollTop,
        Key::End => Action::ScrollBottom,
        Key::Up => Action::HistoryPrev,
        Key::Down => Action::HistoryNext,
        Key::Left => Action::HudViewPrev,
        Key::Right => Action::HudViewNext,
        Key::Char(c) => Action::Input(c),
        _ => Action::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_keys() {
        assert_eq!(map_key(Key::F(1)), Action::ShowHud);
        assert_eq!(map_key(Key::F(2)), Action::ShowApps);
        assert_eq!(map_key(Key::F(3)), Action::ShowApp);
        assert_eq!(map_key(Key::Tab), Action::ToggleFocus);
        assert_eq!(map_key(Key::Esc), Action::FocusChat);
        assert_eq!(map_key(Key::Ctrl('t')), Action::NextTheme);
        assert_eq!(map_key(Key::Ctrl('c')), Action::Quit);
        assert_eq!(map_key(Key::Char('q')), Action::Input('q'));
    }
}
