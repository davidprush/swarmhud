//! SwarmHUD terminal renderer.
//!
//! Depends only on ratatui. It draws a [ViewModel] (plain strings and numbers) with a [Theme];
//! it never reads telemetry, the network or a model itself. The app crate builds the ViewModel.
//! Layout reference: David's Node 01 screenshot and llm.asm ui/tui_hud.inc, os/wm_split.inc (MIT).
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod keys;
pub mod render;
pub mod theme;
pub mod view;

pub use keys::{map_key, Action, Key};
pub use render::{window_title, NodeScreen, MIN_HEIGHT, MIN_WIDTH};
pub use theme::{ColorMode, Rgb, Theme, ThemeId, Tokens};
pub use view::{TsFormat, ChatLine, FleetNodeHud, Focus, GlyphSet, HudFlow, HudView, LiveSlot, MenuModal, MenuRow, RtView, S10Net, S9Net, SimFlags, Tab, Tag, ViewModel};
