//! S8d render helper: F2 or F3 cell dump (JSON, as --dump-json) of the golden view with the repair slot read
//! from a state file (no file = today's inactive view).
//! usage: cargo run -p swarmhud --example s8d_dump -- huddy|matrix|fault f2|f3 [STATE_FILE]
use swarmhud::{apply_slot, buffer_json, golden_fixture_path, golden_view, read_slot, render_buffer, Fixture, REF_COLS, REF_ROWS};
use swarmhud_tui::{ColorMode, GlyphSet, Tab, Theme, ThemeId};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let id = match a.get(1).map(String::as_str) { Some("huddy") => ThemeId::Huddy, Some("matrix") => ThemeId::Matrix, Some("fault") => ThemeId::Fault, _ => panic!("theme") };
    let fx = Fixture::parse(&std::fs::read_to_string(golden_fixture_path()).unwrap(), "BotMachine recording");
    let mut vm = golden_view(&fx, GlyphSet::Full);
    vm.tab = if a.get(2).map(String::as_str) == Some("f2") { Tab::Apps } else { Tab::App };
    apply_slot(&mut vm, a.get(3).and_then(|p| read_slot(std::path::Path::new(p))));
    let theme = Theme::new(id, ColorMode::TrueColor);
    print!("{}", buffer_json(&render_buffer(&vm, &theme, REF_COLS, REF_ROWS), &theme));
}
