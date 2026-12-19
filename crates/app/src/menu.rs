//! S10 Pass 16 btop-style in-TUI Settings & Control Menu state machine.
//! Pure UI state + inline Proceed? [y/n] confirmation (y/Y only; no long typed phrases).

use swarmhud_tui::{Key, MenuModal, MenuRow};

use crate::hud_cfg::{ChatRoute, LaunchMode};

/// Action requested by the Settings & Control Menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Start local MLX engine.
    StartLocalEngine,
    /// Stop local MLX engine.
    StopLocalEngine,
    /// Restart local MLX engine.
    RestartLocalEngine,
    /// Cycle the target fleet node for remote engine control.
    CycleFleetTarget,
    /// Start/Stop/Restart an enrolled fleet node via swarmhud-s10-net.
    FleetNodeEngine {
        /// Target node name.
        node: String,
        /// Operation (start, stop, or restart).
        op: &'static str,
    },
    /// Switch active HUD engine mode between MLX and Sim.
    SwitchMode(LaunchMode),
    /// Toggle auto-attach/start of local engine.
    ToggleAutoAttach,
    /// Toggle live S10 status polling.
    ToggleLivePoll,
    /// Assign S10 role (Doctor / Witness / Owner) to the selected fleet node.
    SetFleetRole {
        /// Target node name.
        node: String,
        /// Target role (Doctor, Witness, or Owner).
        role: &'static str,
    },
    /// Set remote-admin level (read / manage) for the selected fleet node.
    SetRemoteAdmin {
        /// Target node name.
        node: String,
        /// Target level (read or manage).
        level: &'static str,
    },
    /// View redacted remote logs for the selected fleet node.
    ViewRemoteLogs {
        /// Target node name.
        node: String,
    },
    /// View llmfit-style Model-Fit Advisor across enrolled Macs.
    ViewModelFit,
    /// Refresh live fleet status inspector now.
    RefreshFleet,
    /// Save defaults to ~/.config/swarmhud/hud-defaults.conf (0600).
    SaveDefaults,
    /// Cycle chat routing policy (`auto -> local -> <peer> -> auto`).
    CycleChatRoute,
    /// Cycle chat timestamp format off -> hhmm -> 24h -> 12h.
    CycleChatTimestamps,
    /// Pass 21: cycle F1:HUD view (local, all, or peer).
    CycleHudView,
}

/// Result of feeding one [Key] into [MenuState].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEvent {
    /// Modal consumed the key; redraw.
    Handled,
    /// Close the modal.
    Close,
    /// Execute a confirmed (or non-mutating) action.
    Execute(MenuAction),
}

/// State of the Settings & Control modal overlay.
#[derive(Clone, Debug, Default)]
pub struct MenuState {
    /// Whether the modal is currently open.
    pub open: bool,
    /// Highlighted row index.
    pub selected: usize,
    /// Pending mutating action awaiting inline Proceed? [y/n] confirmation.
    pub pending_confirm: Option<(MenuAction, String)>,
    /// Last action status feedback.
    pub status: Option<String>,
    /// Active lower detail pane title.
    pub detail_title: String,
    /// Live fleet inspector / remote logs / model-fit lines.
    pub fleet_rows: Vec<String>,
    /// Enrolled fleet node names.
    pub fleet_targets: Vec<String>,
    /// Active target index in fleet_targets.
    pub fleet_target_idx: usize,
    /// Selected role index for Role Assignment (0=Doctor, 1=Witness, 2=Owner).
    pub role_idx: usize,
    /// Selected remote-admin level toggle (false=read, true=manage).
    pub admin_manage: bool,
    /// Active chat routing policy shown in the F4 Settings & Control Menu.
    pub chat_route: ChatRoute,
    /// Pass 20: chat timestamp format shown in the F4 Settings & Control Menu.
    pub chat_ts: swarmhud_tui::TsFormat,
    /// Pass 21: active F1:HUD view shown in the F4 Settings & Control Menu.
    pub hud_view: swarmhud_tui::HudView,
}

const ITEM_COUNT: usize = 17;
const ROLES: [&str; 3] = ["Doctor", "Witness", "Owner"];

impl MenuState {
    /// Currently selected fleet node name for remote engine actions.
    pub fn current_target(&self) -> String {
        self.fleet_targets
            .get(self.fleet_target_idx)
            .cloned()
            .unwrap_or_else(|| "local".into())
    }

    /// Currently selected role name for Role Assignment.
    pub fn current_role(&self) -> &'static str {
        ROLES[self.role_idx % ROLES.len()]
    }

    /// Cycle role choice (Doctor -> Witness -> Owner).
    pub fn next_role(&mut self) {
        self.role_idx = (self.role_idx + 1) % ROLES.len();
    }

    /// Currently selected remote-admin level string.
    pub fn current_admin_level(&self) -> &'static str {
        if self.admin_manage { "manage" } else { "read" }
    }

    /// Cycle to the next enrolled fleet node.
    pub fn next_target(&mut self) {
        if !self.fleet_targets.is_empty() {
            self.fleet_target_idx = (self.fleet_target_idx + 1) % self.fleet_targets.len();
        }
    }

    /// Handle a key while the modal is open.
    /// When a confirmation is active, ONLY y or Y proceeds; any other key cancels.
    pub fn handle_key(&mut self, k: Key, mode: LaunchMode) -> MenuEvent {
        if let Some((act, _)) = self.pending_confirm.clone() {
            self.pending_confirm = None;
            return match k {
                Key::Char('y') | Key::Char('Y') => MenuEvent::Execute(act),
                _ => {
                    self.status = Some("Cancelled (nothing changed)".into());
                    MenuEvent::Handled
                }
            };
        }
        match k {
            Key::Esc | Key::Char('q') | Key::F(4) => {
                self.open = false;
                self.pending_confirm = None;
                MenuEvent::Close
            }
            Key::Up | Key::Char('k') => {
                self.selected = if self.selected == 0 { ITEM_COUNT - 1 } else { self.selected - 1 };
                MenuEvent::Handled
            }
            Key::Down | Key::Char('j') => {
                self.selected = (self.selected + 1) % ITEM_COUNT;
                MenuEvent::Handled
            }
            Key::Enter => {
                let target = self.current_target();
                match self.selected {
                    0 => {
                        self.pending_confirm = Some((MenuAction::StartLocalEngine, "Start local MLX engine?".into()));
                        MenuEvent::Handled
                    }
                    1 => {
                        self.pending_confirm = Some((MenuAction::StopLocalEngine, "Stop local MLX engine?".into()));
                        MenuEvent::Handled
                    }
                    2 => {
                        self.pending_confirm = Some((MenuAction::RestartLocalEngine, "Restart local MLX engine?".into()));
                        MenuEvent::Handled
                    }
                    3 => {
                        self.next_target();
                        self.status = Some(format!("Fleet target: {}", self.current_target()));
                        MenuEvent::Handled
                    }
                    4 => {
                        self.pending_confirm = Some((
                            MenuAction::FleetNodeEngine { node: target.clone(), op: "restart" },
                            format!("Restart engine on {target}?"),
                        ));
                        MenuEvent::Handled
                    }
                    5 => MenuEvent::Execute(MenuAction::ViewRemoteLogs { node: target }),
                    6 => MenuEvent::Execute(MenuAction::ViewModelFit),
                    7 => {
                        let next = match mode { LaunchMode::Mlx => LaunchMode::Sim, LaunchMode::Sim => LaunchMode::Mlx };
                        self.pending_confirm = Some((
                            MenuAction::SwitchMode(next),
                            format!("Switch engine mode to {}?", next.label()),
                        ));
                        MenuEvent::Handled
                    }
                    8 => MenuEvent::Execute(MenuAction::ToggleAutoAttach),
                    9 => MenuEvent::Execute(MenuAction::ToggleLivePoll),
                    10 => {
                        self.pending_confirm = Some((MenuAction::SaveDefaults, "Save HUD defaults (0600)?".into()));
                        MenuEvent::Handled
                    }
                    11 => {
                        self.next_role();
                        self.status = Some(format!("Selected role: {} (press Enter on Apply)", self.current_role()));
                        MenuEvent::Handled
                    }
                    12 => {
                        let role = self.current_role();
                        self.pending_confirm = Some((
                            MenuAction::SetFleetRole { node: target.clone(), role },
                            format!("Assign role {role} to {target}?"),
                        ));
                        MenuEvent::Handled
                    }
                    13 => {
                        self.admin_manage = !self.admin_manage;
                        let level = self.current_admin_level();
                        self.pending_confirm = Some((
                            MenuAction::SetRemoteAdmin { node: target.clone(), level },
                            format!("Set {target} remote_admin={level}?"),
                        ));
                        MenuEvent::Handled
                    }
                    14 => MenuEvent::Execute(MenuAction::CycleChatRoute),
                    15 => MenuEvent::Execute(MenuAction::CycleChatTimestamps),
                    16 => MenuEvent::Execute(MenuAction::CycleHudView),
                    _ => MenuEvent::Handled,
                }
            }
            Key::Char('r') => MenuEvent::Execute(MenuAction::RefreshFleet),
            _ => MenuEvent::Handled,
        }
    }

    /// Build the pure [MenuModal] view for crates/tui.
    pub fn to_modal(&self, mode: LaunchMode, engine_up: bool, auto_attach: bool, live_poll: bool) -> MenuModal {
        let eng_state = if engine_up { "RUNNING" } else { "STOPPED" };
        let target = self.current_target();
        let items = vec![
            MenuRow { label: "Local Engine: Start".into(), value: eng_state.into() },
            MenuRow { label: "Local Engine: Stop".into(), value: eng_state.into() },
            MenuRow { label: "Local Engine: Restart".into(), value: eng_state.into() },
            MenuRow { label: "Fleet Target Node (Enter to cycle)".into(), value: target.clone() },
            MenuRow { label: format!("Fleet Engine: Restart {target}"), value: "via swarmhud-s10-net".into() },
            MenuRow { label: format!("Remote Logs: View {target}"), value: "redacted tail".into() },
            MenuRow { label: "Model-Fit Advisor (llmfit)".into(), value: "fleet fit matrix".into() },
            MenuRow { label: "Engine Mode (MLX / Sim)".into(), value: mode.label().into() },
            MenuRow { label: "Auto-Attach Local Engine".into(), value: if auto_attach { "ON".into() } else { "OFF".into() } },
            MenuRow { label: "Live Fleet Status Polling (r=refresh)".into(), value: if live_poll { "ON".into() } else { "OFF".into() } },
            MenuRow { label: "Save Defaults (hud-defaults.conf)".into(), value: "mode 0600".into() },
            MenuRow { label: "Role Assignment: Role (Enter cycles)".into(), value: self.current_role().into() },
            MenuRow { label: format!("Role Assignment: Apply to {target}"), value: format!("set {} [y/n]", self.current_role()) },
            MenuRow { label: format!("Remote-Admin Level: {target} (Enter toggles)"), value: format!("{} [y/n]", self.current_admin_level()) },
            MenuRow { label: "Chat Routing (Enter cycles)".into(), value: self.chat_route.label() },
            MenuRow { label: "Chat Timestamps (Enter cycles)".into(), value: self.chat_ts.label().into() },
            MenuRow { label: "HUD View (Enter cycles)".into(), value: self.hud_view.label() },
        ];
        MenuModal {
            title: "SWARMHUD SETTINGS & CONTROL (F4)".into(),
            items,
            selected: self.selected,
            detail_title: if self.detail_title.is_empty() { "FLEET STATUS INSPECTOR".into() } else { self.detail_title.clone() },
            fleet_rows: self.fleet_rows.clone(),
            confirm: self.pending_confirm.as_ref().map(|(_, s)| s.clone()),
            status: self.status.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_navigation_and_yn_confirm_accepts_only_y_or_capital_y() {
        let mut st = MenuState { open: true, ..Default::default() };
        assert_eq!(st.handle_key(Key::Down, LaunchMode::Mlx), MenuEvent::Handled);
        assert_eq!(st.selected, 1);
        assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
        assert!(st.pending_confirm.is_some());
        assert_eq!(st.handle_key(Key::Char('n'), LaunchMode::Mlx), MenuEvent::Handled);
        assert!(st.pending_confirm.is_none());
        assert!(st.status.as_deref().unwrap_or("").contains("Cancelled"));
        assert_eq!(st.handle_key(Key::Enter, LaunchMode::Mlx), MenuEvent::Handled);
        assert_eq!(st.handle_key(Key::Char('Y'), LaunchMode::Mlx), MenuEvent::Execute(MenuAction::StopLocalEngine));
        assert_eq!(st.handle_key(Key::Esc, LaunchMode::Mlx), MenuEvent::Close);
        assert!(!st.open);
    }
}
