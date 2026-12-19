//! Node screen layout.
//!
//! Grid (at the reference 128x40): top bar rows 0-2, footer row 39, chat pane cols 0-79,
//! GPU HUD stack cols 80-127 (header + 5 framed cards). Other sizes scale the split; below
//! [MIN_WIDTH]x[MIN_HEIGHT] a size notice is shown instead.

use crate::theme::Theme;
use crate::view::{ChatLine, Focus, Tab, Tag, ViewModel};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Widget};

/// Smallest usable terminal width.
pub const MIN_WIDTH: u16 = 100;
/// Smallest usable terminal height.
pub const MIN_HEIGHT: u16 = 30;

/// Footer key hints (llm.asm os_data.inc k_wm_foot_l).
/// Footer key list. F3 is named after the open app, as on the top bar tab (S3-POLISH-3).
pub fn foot_left(app_name: &str) -> String { format!("TAB:Switch Focus  F1:HUD  F2:Apps  F3:{app_name}  ESC:Chat") }

/// Live provisioned S10 footer key list with F4:Menu indicator (keeps S2/S9 foot_left byte-identical).
pub fn foot_left_live(app_name: &str) -> String { format!("TAB:Switch Focus  F1:HUD  F2:Apps  F3:{app_name}  F4:Menu  ESC:Chat") }

/// F2 title: the real range of app numbers (S3-POLISH-4): "[1 / Enter]" for one app, "[1-N / Enter]" for N.
pub fn apps_title(count: usize) -> String {
    match count {
        0 => "APPS :: RAM-FS [no apps]".to_string(),
        1 => "APPS :: RAM-FS [1 / Enter]".to_string(),
        n => format!("APPS :: RAM-FS [1-{n} / Enter]"),
    }
}
/// Footer slash commands (llm.asm os_data.inc k_wm_foot_r).
pub const FOOT_RIGHT: &str = "/reset /clear /effort /tools /apps /net /help";

/// Window title, set by the app with OSC 2.
pub fn window_title(vm: &ViewModel) -> String {
    let chip = vm.chip.strip_prefix("Apple ").unwrap_or(&vm.chip);
    format!("NODE {:02} · {} · SwarmHUD ({} · {})", vm.node, vm.role, chip, vm.ip)
}

/// The whole Node screen as a ratatui widget.
pub struct NodeScreen<'a> {
    /// Data.
    pub vm: &'a ViewModel,
    /// Colours.
    pub theme: &'a Theme,
}

impl Widget for NodeScreen<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let p = &self.theme.p;
        fill(buf, area, p.canvas);
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            let msg = format!("SwarmHUD needs {MIN_WIDTH}x{MIN_HEIGHT} or more (now {}x{})", area.width, area.height);
            put(buf, area.x + 1, area.y + area.height / 2, &msg, Style::new().fg(p.amber).bg(p.canvas), area.width.saturating_sub(2));
            return;
        }
        let [top, mid, foot] = Layout::vertical([Constraint::Length(3), Constraint::Min(0), Constraint::Length(1)]).areas(area);
        let right_w = (area.width * 3 / 8).clamp(46, 64);
        let [left, right] = Layout::horizontal([Constraint::Min(0), Constraint::Length(right_w)]).areas(mid);
        let r = R { vm: self.vm, t: self.theme };
        r.top_bar(top, buf);
        r.chat(left, buf);
        match self.vm.tab {
            Tab::Hud => r.hud(right, buf),
            Tab::Apps => r.apps(right, buf),
            Tab::App => r.app(right, buf),
        }
        r.footer(foot, buf);
        if let Some(m) = &self.vm.menu {
            r.menu_modal(area, buf, m);
        }
    }
}

struct R<'a> {
    vm: &'a ViewModel,
    t: &'a Theme,
}

fn fill(buf: &mut Buffer, area: Rect, bg: Color) {
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.reset();
                c.set_symbol(" ").set_bg(bg);
            }
        }
    }
}

/// Write text; returns the x after the last char.
fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, st: Style, max_w: u16) -> u16 {
    if y >= buf.area.bottom() { return x; }
    buf.set_stringn(x, y, s, max_w as usize, st).0
}

fn w(s: &str) -> u16 { s.chars().count() as u16 }
fn w_(s: &str) -> u16 { w(s) }

/// Pass 21.1: pick the first (richest) candidate string that fits in WIDTH columns; if none fits,
/// return the last (most compact) one. Width is counted in chars, like the w() helper.
fn fit_pick(cands: &[String], width: u16) -> &str {
    for c in cands {
        if w(c) <= width { return c; }
    }
    cands.last().map(String::as_str).unwrap_or("")
}

/// Pass 21.1: compact role label for narrow panes ("Doctor,Owner" -> "Doc,Own").
fn compact_roles(r: &str) -> String {
    r.split(',').map(|p| match p.trim() {
        "Doctor" => "Doc",
        "Owner" => "Own",
        "Witness" => "Wit",
        "Worker" => "Wrk",
        other => other,
    }).collect::<Vec<_>>().join(",")
}

/// Pass 21.1: chip label without the redundant "Apple " prefix ("Apple M4" -> "M4").
fn short_chip(c: &str) -> &str { c.strip_prefix("Apple ").unwrap_or(c) }

impl R<'_> {
    fn st(&self, fg: Color, bg: Color) -> Style { Style::new().fg(fg).bg(bg) }

    fn tag(&self, t: Tag) -> Color {
        let p = &self.t.p;
        match t {
            Tag::Text => p.text, Tag::You => p.you_fg, Tag::Ai => p.ai_fg, Tag::Amber => p.amber, Tag::Teal => p.teal,
            Tag::Muted => p.muted, Tag::Lime => p.lime, Tag::Red => p.red, Tag::Accent => p.accent, Tag::Ink => p.ink,
        }
    }

    /// Framed card with a title in the top border; returns the inner area.
    fn card(&self, buf: &mut Buffer, area: Rect, title: &str, focused: bool) -> Rect { self.card_tag(buf, area, title, None, focused) }

    /// Card whose title carries an amber source tag (" SIM ") after the title. The title is written
    /// by hand on the top border: "┌─" then " title " (exactly one space each side), then the tag
    /// " SIM " after one more border dash, so no border glyph touches or crosses any text.
    fn card_tag(&self, buf: &mut Buffer, area: Rect, title: &str, tag: Option<&str>, focused: bool) -> Rect {
        let p = &self.t.p;
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Plain)
            .border_style(Style::new().fg(if focused { p.focus } else { p.border }).bg(p.panel))
            .style(Style::new().bg(p.panel));
        let inner = block.inner(area);
        fill(buf, area, p.panel);
        block.render(area, buf);
        let room = area.width.saturating_sub(4) as usize;
        let mut x = area.x + 2;
        let t: String = format!(" {title} ").chars().take(room).collect();
        x = put(buf, x, area.y, &t, Style::new().fg(p.accent).bg(p.panel).add_modifier(Modifier::BOLD), room as u16);
        if let Some(tg) = tag {
            let used = t.chars().count();
            let s: String = format!("─ {tg} ").chars().take(room.saturating_sub(used)).collect();
            if s.chars().count() > 3 {
                x = put(buf, x + 1, area.y, &s[3..], Style::new().fg(p.canvas).bg(p.amber).add_modifier(Modifier::BOLD), room as u16);
                let _ = x;
            }
        }
        inner
    }

    fn seg_bar(&self, buf: &mut Buffer, (x, y, width): (u16, u16, u16), frac: f32, on: Color, bg: Color) {
        let n = (frac.clamp(0.0, 1.0) * width as f32).round() as u16;
        for i in 0..width {
            let fg = if i < n { on } else { self.t.p.track };
            put(buf, x + i, y, "■", self.st(fg, bg), 1);
        }
    }

    fn top_bar(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.t.p;
        let vm = self.vm;
        let bar = p.bar;
        fill(buf, area, bar);
        // Logo and model / swarm role.
        let mut x = area.x + 1;
        x = put(buf, x, area.y, " SwarmHUD ", Style::new().fg(p.canvas).bg(p.accent).add_modifier(Modifier::BOLD), 12);
        x = put(buf, x + 2, area.y, &vm.model_short, self.st(p.ink, bar).add_modifier(Modifier::BOLD), 30);
        x = put(buf, x, area.y, " / ", self.st(p.muted, bar), 3);
        let x = put(buf, x, area.y, &format!("SWARM #{} {}", vm.swarm, vm.role), self.st(p.accent, bar).add_modifier(Modifier::BOLD), 30);
        // Source legend: which parts are simulated (S2 rule: simulation must be labelled).
        let mut sims = Vec::new();
        if vm.sim.runtime { sims.push("runtime"); }
        if vm.sim.swarm { sims.push("swarm"); }
        if !sims.is_empty() {
            put(buf, x + 2, area.y, &format!(" SIM: {} ", sims.join(", ")), Style::new().fg(p.canvas).bg(p.amber).add_modifier(Modifier::BOLD), 24);
        }
        // Status line.
        let temp = vm.gpu_temp_c.map(|t| format!("{t:.0}C")).unwrap_or_else(|| "--C".into());
        let therm = vm.thermal.as_ref().map(|t| t.0.as_str()).unwrap_or("--");
        let mem = match (vm.mem_used_mib, vm.mem_total_mib) {
            (Some(u), Some(t)) => format!("{}/{}G", (u as f32 / 1024.0).round() as u64, t / 1024),
            (None, Some(t)) => format!("--/{}G", t / 1024),
            _ => "--/--G".into(),
        };
        let tps = vm.rt.as_ref().map(|r| format!("{:.1}", r.tps)).unwrap_or_else(|| "--".into());
        let y = area.y + 1;
        // The "idle" tag is shown on the GPU 0 TEMP row only: the top bar has no spare columns before the tabs.
        let x = put(buf, area.x + 1, y, &format!("GPU {temp} {therm} | {mem} | {tps} t/s"), self.st(p.green, bar).add_modifier(Modifier::BOLD), 60);
        // Status text stops before the right-aligned tabs (which start with the F1 box corner).
        let inferring = vm.inferring();
        let badge = if inferring { " ■ INFERRING " } else { " ■ IDLE " };
        let focus = match vm.focus { Focus::Chat => "FOCUS:CHAT", Focus::App => "FOCUS:APP " };
        let tabs = [("F1:HUD".to_string(), Tab::Hud), ("F2:APPS".to_string(), Tab::Apps), (format!("F3:{}", vm.app_name), Tab::App)];
        let show_f4 = vm.s10_net.is_some();
        let f4_label = "F4:Menu";
        let f4_w: u16 = if show_f4 { w(f4_label) + 3 } else { 0 };
        let tabs_w: u16 = tabs.iter().map(|(s, _)| w(s) + 4).sum::<u16>() + f4_w;
        let tabs_left = area.right().saturating_sub(tabs_w + 1 + w(focus) + 2 + w(badge) + 1);
        let ep = format!("  {}:{} | CTX {}/{}", vm.ip, vm.port, opt(vm.rt.as_ref().map(|r| r.ctx_pos)), ctx_k(vm.ctx_max));
        put(buf, x, y, &ep, self.st(p.text, bar), tabs_left.saturating_sub(x + 2));
        // Tabs, right-aligned: [F1:HUD] F2:APPS F3:sysmon [F4:Menu]  FOCUS:CHAT  ■ INFERRING
        let total = tabs_w + 1 + w(focus) + 2 + w(badge) + 1;
        let mut x = area.right().saturating_sub(total);
        for (label, tab) in &tabs {
            let bw = w(label) + 4;
            let r = Rect::new(x, area.y, bw, 3);
            if vm.tab == *tab {
                Block::new().borders(Borders::ALL).border_type(BorderType::Plain)
                    .border_style(self.st(p.focus, bar)).render(r, buf);
                put(buf, x + 2, y, label, self.st(p.ink, bar).add_modifier(Modifier::BOLD), bw);
            } else {
                put(buf, x + 2, y, label, self.st(p.muted, bar), bw);
            }
            x += bw;
        }
        if show_f4 {
            let st = if vm.menu.is_some() { self.st(p.accent, bar).add_modifier(Modifier::BOLD) } else { self.st(p.text, bar) };
            put(buf, x + 1, y, f4_label, st, f4_w);
            x += f4_w;
        }
        x = put(buf, x + 1, y, focus, self.st(p.accent, bar).add_modifier(Modifier::BOLD), 12);
        let badge_st = if inferring { Style::new().fg(p.canvas).bg(p.amber) } else { self.st(p.muted, p.pill_bg) };
        put(buf, x + 2, y, badge, badge_st.add_modifier(Modifier::BOLD), 14);
    }


    /// S10 Pass 16: btop-style centered Settings & Control modal overlay (Option C palette & borders).
    fn menu_modal(&self, area: Rect, buf: &mut Buffer, m: &crate::view::MenuModal) {
        let p = &self.t.p;
        let bg = p.panel;
        let mw = area.width.saturating_sub(8).clamp(58, 94).min(area.width.saturating_sub(2));
        let fleet_h = if m.fleet_rows.is_empty() { 4 } else { (m.fleet_rows.len() as u16 + 2).min(9) };
        let mh = (m.items.len() as u16 + fleet_h + 7).min(area.height.saturating_sub(2)).max(14);
        let mx = area.x + (area.width.saturating_sub(mw)) / 2;
        let my = area.y + (area.height.saturating_sub(mh)) / 2;
        let rect = Rect { x: mx, y: my, width: mw, height: mh };
        fill(buf, rect, bg);
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Plain)
            .border_style(self.st(p.focus, bg))
            .title(Line::from(Span::styled(
                format!(" {} ", m.title),
                self.st(p.accent, bg).add_modifier(Modifier::BOLD),
            )));
        let inner = block.inner(rect);
        block.render(rect, buf);
        if inner.width < 10 || inner.height < 6 { return; }

        let mut y = inner.y;
        let x0 = inner.x + 1;
        let wmax = inner.width.saturating_sub(2);
        let max_items = inner.height.saturating_sub(fleet_h + 4) as usize;
        let scroll = if max_items > 0 && m.selected >= max_items { m.selected + 1 - max_items } else { 0 };
        for (idx, item) in m.items.iter().enumerate().skip(scroll).take(max_items) {
            let sel = idx == m.selected;
            let row_bg = if sel { p.bar } else { bg };
            fill(buf, Rect { x: inner.x, y, width: inner.width, height: 1 }, row_bg);
            let prefix = if sel { "> " } else { "  " };
            let lbl_st = if sel { self.st(p.accent, row_bg).add_modifier(Modifier::BOLD) } else { self.st(p.ink, row_bg) };
            let val_st = if sel { self.st(p.text, row_bg).add_modifier(Modifier::BOLD) } else { self.st(p.muted, row_bg) };
            let xx = put(buf, x0, y, prefix, lbl_st, 2);
            let vw = w(&item.value).min(wmax / 2);
            let lw = wmax.saturating_sub(vw + 3);
            put(buf, xx, y, &item.label, lbl_st, lw);
            if !item.value.is_empty() {
                let vx = inner.right().saturating_sub(vw + 1);
                put(buf, vx, y, &item.value, val_st, vw);
            }
            y += 1;
        }

        if y + 2 < inner.bottom() {
            let sep = "─".repeat(inner.width as usize);
            put(buf, inner.x, y, &sep, self.st(p.border, bg), inner.width);
            y += 1;
            let dt = if m.detail_title.is_empty() { "FLEET STATUS INSPECTOR" } else { m.detail_title.as_str() };
            put(buf, x0, y, dt, self.st(p.accent, bg).add_modifier(Modifier::BOLD), wmax);
            y += 1;
            let avail = inner.bottom().saturating_sub(y + 3) as usize;
            if m.fleet_rows.is_empty() {
                if avail > 0 {
                    put(buf, x0, y, "  (not provisioned or polling paused)", self.st(p.muted, bg), wmax);
                }
            } else {
                for (k, fl) in m.fleet_rows.iter().take(avail).enumerate() {
                    let st = if fl.contains("ONLINE") || fl.contains("verified") { self.st(p.green, bg) }
                             else if fl.contains("OFFLINE") || fl.contains("BAD") { self.st(p.red, bg) }
                             else { self.st(p.text, bg) };
                    put(buf, x0, y + k as u16, fl, st, wmax);
                }
            }
        }

        let hint_y = inner.bottom().saturating_sub(1);
        let msg_y = hint_y.saturating_sub(1);
        if let Some(cf) = &m.confirm {
            fill(buf, Rect { x: inner.x, y: msg_y, width: inner.width, height: 1 }, p.bar);
            let prompt = format!("{cf}  Proceed? [y/n] ");
            put(buf, x0, msg_y, &prompt, self.st(p.amber, p.bar).add_modifier(Modifier::BOLD), wmax);
            put(buf, x0, hint_y, "Press y/Y to confirm, or n/Esc to cancel (nothing changed)", self.st(p.muted, bg), wmax);
        } else {
            if let Some(st) = &m.status {
                put(buf, x0, msg_y, st, self.st(p.teal, bg).add_modifier(Modifier::BOLD), wmax);
            }
            put(buf, x0, hint_y, "Up/Down or j/k: Move   Enter: Select   Esc/q/F4: Close", self.st(p.muted, bg), wmax);
        }
    }

    fn footer(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.t.p;
        fill(buf, area, p.bar);
        let mut x = area.x + 1;
        let left = if self.vm.s10_net.is_some() { foot_left_live(&self.vm.app_name) } else { foot_left(&self.vm.app_name) };
        for (i, item) in left.split("  ").enumerate() {
            if i > 0 { x = put(buf, x, area.y, "  ", self.st(p.muted, p.bar), 2); }
            let (k, rest) = item.split_once(':').unwrap_or((item, ""));
            x = put(buf, x, area.y, k, self.st(p.accent, p.bar).add_modifier(Modifier::BOLD), 20);
            x = put(buf, x, area.y, &format!(":{rest}"), self.st(p.muted, p.bar), 30);
        }
        let rx = area.right().saturating_sub(w(FOOT_RIGHT) + 1);
        if rx > x + 2 {
            put(buf, rx, area.y, FOOT_RIGHT, self.st(p.text, p.bar), w(FOOT_RIGHT));
        }
    }

    fn chat(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.t.p;
        let vm = self.vm;
        let focused = vm.focus == Focus::Chat;
        let right = format!(" {} | EFF:{} | TOOLS:{} ", ctx_k(vm.ctx_max), vm.effort, if vm.tools { "ON" } else { "OFF" });
        let block = Block::new()
            .borders(Borders::ALL)
            .border_type(BorderType::Plain)
            .border_style(self.st(if focused { p.focus } else { p.border }, p.chat))
            .style(Style::new().bg(p.chat))
            .title(Line::from(Span::styled(format!(" CHAT :: {} ", vm.model_full), self.st(p.accent, p.canvas).add_modifier(Modifier::BOLD))))
            .title(Line::from(Span::styled(right, self.st(p.muted, p.canvas))).right_aligned());
        let block = if vm.sim.swarm {
            block.title_bottom(Line::from(Span::styled(" TRANSCRIPT SIM ", Style::new().fg(p.canvas).bg(p.amber).add_modifier(Modifier::BOLD))).right_aligned())
        } else { block };
        // Pass 20: subtle scroll indicator only while scrolled up (scroll_offset > 0); bottom-follow is unchanged.
        let block = if vm.chat_scroll > 0 && back_rows_hint(vm) {
            block.title_bottom(Line::from(Span::styled(format!(" [SCROLLED +{} / End] ", vm.chat_scroll.min(99_999)), self.st(p.muted, p.canvas))))
        } else { block };
        let inner = block.inner(area);
        fill(buf, area, p.chat);
        block.render(area, buf);
        if inner.height < 2 { return; }
        let inner = Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner };
        // Wrap all lines, then show the tail.
        let body_h = inner.height - 2;
        // Pass 20: optional muted timestamp prefix (only when enabled) and scroll offset (only when scrolled up).
        let ts_on = vm.chat_ts != crate::view::TsFormat::Off;
        let ts_w = if ts_on { vm.chat.iter().filter_map(|l| l.hm).map(|hm| vm.chat_ts.format(hm).chars().count() + 1).max().unwrap_or(0) } else { 0 };
        let mut rows: Vec<(&ChatLine, bool, String)> = Vec::new();
        for line in &vm.chat {
            let lts = if ts_on && line.hm.is_some() { ts_w } else { 0 };
            let pw = w(&line.prefix) as usize + lts;
            let avail = (inner.width as usize).saturating_sub(pw).max(8);
            for (i, seg) in wrap(&line.text, avail).into_iter().enumerate() {
                let s = if i == 0 { seg } else { format!("{}{}", " ".repeat(pw), seg) };
                rows.push((line, i == 0, s));
            }
        }
        let max_skip = rows.len().saturating_sub(body_h as usize);
        let back = vm.chat_scroll.min(max_skip);
        let skip = max_skip - back;
        for (i, (line, first, s)) in rows.iter().skip(skip).take(body_h as usize).enumerate() {
            let y = inner.y + i as u16;
            let mut x = inner.x;
            if *first && ts_on {
                if let Some(hm) = line.hm {
                    let f = vm.chat_ts.format(hm);
                    let t = format!("{}{}", f, " ".repeat(ts_w.saturating_sub(f.chars().count())));
                    x = put(buf, x, y, &t, self.st(p.muted, p.chat), inner.width);
                } else if ts_w > 0 {
                    x = put(buf, x, y, &" ".repeat(ts_w), self.st(p.muted, p.chat), inner.width);
                }
            }
            if *first && !line.prefix.is_empty() {
                x = put(buf, x, y, &line.prefix, self.st(self.tag(line.prefix_tag), p.chat).add_modifier(Modifier::BOLD), inner.width);
            }
            put(buf, x, y, s, self.st(self.tag(line.text_tag), p.chat), inner.right().saturating_sub(x));
        }
        // Input line.
        let y = inner.bottom() - 1;
        for x in inner.left()..inner.right() { put(buf, x, y - 1, "─", self.st(p.grid, p.chat), 1); }
        let x = put(buf, inner.x, y, "> ", self.st(p.accent, p.chat).add_modifier(Modifier::BOLD), 2);
        let x = put(buf, x, y, &vm.input, self.st(p.ink, p.chat), inner.width.saturating_sub(3));
        if focused { put(buf, x, y, "█", self.st(p.accent, p.chat), 1); }
    }

    /// One section of the HUD stack: its own bordered box with its title inset in the top border.
    fn section(&self, buf: &mut Buffer, (x, y, w, h): (u16, u16, u16, u16), title: &str, tag: Option<&str>) -> Rect {
        self.card_tag(buf, Rect::new(x, y, w, h + 2), title, tag, self.vm.focus == Focus::App)
    }

    /// Column plot with a y axis: labels (top, middle, 0) right-aligned against a ┤/│ axis, faint
    /// gridlines on the label rows, one solid column per sample with a one-column gap, newest at the
    /// The 0-label row is the baseline: a dotted line with ┬ ticks, drawn before the columns. Values are already scaled to 0..=1. Glyphs: " ▄█".
    fn plot(&self, buf: &mut Buffer, area: Rect, values: &[f32], labels: Option<[String; 3]>, fg: Color) {
        let p = &self.t.p;
        let bg = p.panel;
        if area.width < 6 || area.height == 0 { return; }
        let h = area.height;
        let axis = area.x + 3;
        for r in 0..h {
            let y = area.y + r;
            // Which label (0 = top, 1 = middle, 2 = bottom) this row carries; short plots drop the middle.
            let li: Option<usize> = if r == h - 1 { Some(2) } else if r == 0 { Some(0) } else if h >= 3 && r == h / 2 { Some(1) } else { None };
            if let (Some(i), Some(l)) = (li, labels.as_ref()) {
                put(buf, area.x, y, &format!("{:>3}", l[i]), self.st(p.muted, bg), 3);
            }
            put(buf, axis, y, if li.is_some() { "┤" } else { "│" }, self.st(p.border, bg), 1);
            if li.is_some() {
                for x in axis + 1..area.right() { put(buf, x, y, "·", self.st(p.grid, bg), 1); }
            }
        }
        // Baseline: the 0-label row carries a dotted line; columns are drawn over it, flush on it.
        if h >= 2 {
            for (k, x) in (axis + 1..area.right()).enumerate() {
                if k % 2 == 1 { put(buf, x, area.y + h - 1, "┬", self.st(p.border, bg), 1); }
            }
        }
        let px = axis + 1;
        let cols = area.right().saturating_sub(px);
        let n = cols.div_ceil(2) as usize;
        let vals = &values[values.len().saturating_sub(n)..];
        for (k, v) in vals.iter().rev().enumerate() {
            let x = area.right() - 1 - 2 * k as u16;
            if x < px { break; }
            let mut e = (v.clamp(0.0, 1.0) * (h * 8) as f32).round() as u16;
            for r in (0..h).rev() {
                let take = e.min(8);
                e -= take;
                let g = match take { 0..=1 => None, 2..=5 => Some("▄"), _ => Some("█") };
                if let Some(g) = g { put(buf, x, area.y + r, g, self.st(fg, bg), 1); }
            }
        }
    }

    fn hud(&self, area: Rect, buf: &mut Buffer) {
        match &self.vm.hud_view {
            crate::view::HudView::Local => {}
            crate::view::HudView::All => { self.hud_all(area, buf); return; }
            crate::view::HudView::Peer(host) => { self.hud_peer(area, buf, host); return; }
        }
        let p = &self.t.p;
        let vm = self.vm;
        let bg = p.panel;
        let lbl = |s: &R, b: &mut Buffer, x: u16, y: u16, t: &str| put(b, x, y, t, s.st(p.muted, bg), 20);
        // 1. Title bar in its own frame (3 rows).
        let tb = Rect { height: area.height.min(3), ..area };
        fill(buf, tb, p.canvas);
        Block::new().borders(Borders::ALL).border_type(BorderType::Plain).border_style(self.st(p.border, p.canvas)).render(tb, buf);
        put(buf, tb.x + 2, tb.y + 1, &format!("GPU HUD :: nvtop ({})", vm.chip), self.st(p.accent, p.canvas).add_modifier(Modifier::BOLD), tb.width.saturating_sub(4));
        // 2-6. Separate boxes, responsive. The five boxes need 30 rows plus the two plots (at least
        // 1 row each, 33 in all). At 128x40 the panel below the title bar has exactly 33 rows, so the
        // boxes touch. From 37 rows (a 44-row terminal) four 1-row gaps are added between the boxes,
        // and every row beyond that goes to the two plots (compute gets the odd row). A plot shows
        // its middle label from 3 rows (crates/app/tests/responsive.rs).
        let (x, w) = (area.x, area.width);
        let top = area.y + 3;
        let avail = area.bottom().saturating_sub(top);
        let gap = u16::from(avail >= 37);
        let plots = avail.saturating_sub(30 + 4 * gap).max(2);
        let (p1, p2) = (plots.div_ceil(2), plots / 2);
        let mut y = top;

        // GPU 0
        let i = self.section(buf, (x, y, w, 4), &format!("GPU 0 :: {}", vm.chip), None);
        y += 6 + gap;
        {
            let x0 = i.x + 1;
            let xx = lbl(self, buf, x0, i.y, "PCIe : ");
            put(buf, xx, i.y, "on-die (SoC)", self.st(p.text, bg), 20);
            let cores = vm.gpu_cores.map(|c| format!("CORES: {c} GPU")).unwrap_or_else(|| "CORES: --".into());
            put(buf, i.right() - 1 - w_(&cores), i.y, &cores, self.st(p.muted, bg), 16);
            let xx = lbl(self, buf, x0, i.y + 1, "ARCH : ");
            put(buf, xx, i.y + 1, &format!("{} | {} | unified memory", vm.chip, vm.arch), self.st(p.text, bg), i.right().saturating_sub(xx + 1));
            let xx = lbl(self, buf, x0, i.y + 2, "PSTAT: ");
            let th = vm.thermal.as_ref().map(|t| t.1.as_str()).unwrap_or("n/a");
            let xx = put(buf, xx, i.y + 2, th, self.st(p.green, bg), 12);
            put(buf, xx, i.y + 2, " (thermal; no P-states)", self.st(p.muted, bg), i.right().saturating_sub(xx + 1));
            let xx = lbl(self, buf, x0, i.y + 3, "TEMP : ");
            let tv = vm.gpu_temp_c.map(|t| format!("{t:.0}C")).unwrap_or_else(|| "--C".into());
            let mut xx = put(buf, xx, i.y + 3, &tv, self.st(p.green, bg).add_modifier(Modifier::BOLD), 5);
            if vm.gpu_temp_idle { xx = put(buf, xx, i.y + 3, " idle", self.st(p.muted, bg), 5); }
            let mx = format!("{:.0}C", vm.temp_max_c);
            let bar_x = xx.max(i.x + 1 + 7 + 4) + 1;
            let bar_w = (i.right() - 1).saturating_sub(bar_x + w_(&mx) + 1);
            let frac = vm.gpu_temp_c.map(|t| t / vm.temp_max_c).unwrap_or(0.0);
            self.seg_bar(buf, (bar_x, i.y + 3, bar_w), frac, p.green, bg);
            put(buf, i.right() - 1 - w_(&mx), i.y + 3, &mx, self.st(p.muted, bg), 4);
        }

        // GPU COMPUTE UTIL
        let i = self.section(buf, (x, y, w, p1 + 2), "GPU COMPUTE UTIL (NVTOP)", None);
        y += p1 + 4 + gap;
        {
            let x0 = i.x + 1;
            let xx = lbl(self, buf, x0, i.y, "CORE ");
            let pct = vm.gpu_busy_pct;
            let bar_w = i.right().saturating_sub(xx + 6);
            self.seg_bar(buf, (xx, i.y, bar_w), pct.unwrap_or(0.0) / 100.0, p.amber, bg);
            let pv = pct.map(|v| format!("{v:>4.0}%")).unwrap_or_else(|| "  --%".into());
            put(buf, xx + bar_w, i.y, &pv, self.st(p.amber, bg).add_modifier(Modifier::BOLD), 5);
            let m = vm.busy_axis_max;
            let labels = [format!("{m:.0}"), format!("{:.0}", m / 2.0), "0".to_string()];
            let vals: Vec<f32> = vm.busy_history.iter().map(|v| v / m.max(f32::MIN_POSITIVE)).collect();
            self.plot(buf, Rect::new(x0, i.y + 1, i.width.saturating_sub(2), p1), &vals, Some(labels), p.teal);
            let gy = i.y + 1 + p1;
            let (gr, gc) = match &vm.rt { Some(r) if r.inferring => ("GR: ACTIVE", p.green), Some(_) => ("GR: IDLE  ", p.muted), None => ("GR: --    ", p.muted) };
            let xx = put(buf, x0, gy, gr, self.st(gc, bg).add_modifier(Modifier::BOLD), 12);
            let xx = put(buf, xx, gy, "  ¦  QMD TENSOR GRAPH", self.st(p.muted, bg), 24);
            if vm.sim.runtime { put(buf, xx + 1, gy, "SIM", self.st(p.amber, bg).add_modifier(Modifier::BOLD), 3); }
        }

        // UNIFIED MEMORY
        let gb = vm.mem_total_mib.map(|m| format!("{}", m / 1024)).unwrap_or_else(|| "--".into());
        let i = self.section(buf, (x, y, w, 5), &format!("UNIFIED MEMORY ({gb} GB)"), None);
        y += 7 + gap;
        {
            let x0 = i.x + 1;
            let frac = match (vm.mem_used_mib, vm.mem_total_mib) { (Some(u), Some(t)) if t > 0 => Some(u as f32 / t as f32), _ => None };
            let xx = lbl(self, buf, x0, i.y, "VRAM ");
            let bar_w = i.right().saturating_sub(xx + 6);
            self.seg_bar(buf, (xx, i.y, bar_w), frac.unwrap_or(0.0), p.violet, bg);
            let pv = frac.map(|f| format!("{:>4.0}%", f * 100.0)).unwrap_or_else(|| "  --%".into());
            put(buf, xx + bar_w, i.y, &pv, self.st(p.violet, bg).add_modifier(Modifier::BOLD), 5);
            let used = vm.mem_used_mib.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
            let total = vm.mem_total_mib.map(|v| v.to_string()).unwrap_or_else(|| "--".into());
            let xx = lbl(self, buf, x0, i.y + 1, "USED : ");
            let xx = put(buf, xx, i.y + 1, &used, self.st(p.ink, bg).add_modifier(Modifier::BOLD), 8);
            put(buf, xx, i.y + 1, &format!(" / {total} MiB"), self.st(p.text, bg), 20);
            let free = match (vm.mem_used_mib, vm.mem_total_mib) { (Some(u), Some(t)) => t.saturating_sub(u).to_string(), _ => "--".into() };
            let xx = lbl(self, buf, x0, i.y + 2, "FREE : ");
            let xx = put(buf, xx, i.y + 2, &free, self.st(p.green, bg).add_modifier(Modifier::BOLD), 8);
            let pg = vm.page_kib.map(|k| format!(" MiB ({k}K PAGES)")).unwrap_or_else(|| " MiB".into());
            put(buf, xx, i.y + 2, &pg, self.st(p.muted, bg), 24);
            let bw = i.width.saturating_sub(2);
            let total = vm.mem_total_mib.unwrap_or(1).max(1) as f32;
            let (wts, kv, act) = vm.rt.as_ref().map(|r| r.mem_split_mib).unwrap_or((0, 0, 0));
            let n = |m: u64| ((m as f32 / total) * bw as f32).round() as u16;
            let (nw, nk, na) = (n(wts), n(kv).max(if kv > 0 { 1 } else { 0 }), n(act));
            for k in 0..bw {
                let (s, c) = if k < nw { ("█", p.accent) } else if k < nw + nk { ("█", p.amber) } else if k < nw + nk + na { ("█", p.violet) } else { ("░", p.track) };
                put(buf, x0 + k, i.y + 3, s, self.st(c, bg), 1);
            }
            let mut xx = x0;
            let wts_t = vm.rt.as_ref().filter(|_| wts > 0).map(|_| format!("WTS {:.1}G", wts as f32 / 1024.0)).unwrap_or_else(|| "WTS --G".into());
            for (c, t) in [(p.accent, wts_t), (p.amber, format!("KV {}", ctx_k(vm.ctx_max))), (p.violet, "IMMA+ACT+GSP".to_string())] {
                xx = put(buf, xx, i.y + 4, "■ ", self.st(c, bg), 2);
                xx = put(buf, xx, i.y + 4, &t, self.st(p.text, bg), 16);
                xx += 2;
            }
            if vm.sim.runtime { put(buf, xx.saturating_sub(1), i.y + 4, "SIM", self.st(p.amber, bg).add_modifier(Modifier::BOLD), 3); }
        }

        // INFERENCE & CONTEXT
        let tag = if vm.sim.runtime { Some("SIM") } else { vm.rt.as_ref().and_then(|r| r.engine.as_deref()) };
        let i = self.section(buf, (x, y, w, p2 + 4), "INFERENCE & CONTEXT", tag);
        y += p2 + 6 + gap;
        {
            let x0 = i.x + 1;
            let rt = vm.rt.as_ref();
            let tps = rt.map(|r| format!("{:.1}", r.tps)).unwrap_or_else(|| "--".into());
            put(buf, x0, i.y, &format!("{tps} tok/s"), self.st(p.green, bg).add_modifier(Modifier::BOLD), 16);
            let peak = rt.map(|r| format!("{:.1}", r.peak_tps)).unwrap_or_else(|| "--".into());
            let px = i.right() - 1 - w_(&peak) - 5;
            let xx = put(buf, px, i.y, "PEAK ", self.st(p.muted, bg), 5);
            put(buf, xx, i.y, &peak, self.st(p.amber, bg).add_modifier(Modifier::BOLD), 8);
            let (vals, labels) = match rt {
                Some(r) => {
                    let m = r.tps_axis_max.max(f32::MIN_POSITIVE);
                    (r.tps_history.iter().map(|v| v / m).collect::<Vec<f32>>(), Some([format!("{m:.0}"), format!("{:.0}", m / 2.0), "0".to_string()]))
                }
                None => (Vec::new(), None),
            };
            self.plot(buf, Rect::new(x0, i.y + 1, i.width.saturating_sub(2), p2), &vals, labels, p.amber);
            let yy = i.y + 1 + p2;
            let xx = lbl(self, buf, x0, yy, "CTX  ");
            let bar_w = i.right().saturating_sub(xx + 6);
            let frac = match (rt, vm.ctx_max) { (Some(r), Some(m)) if m > 0 => Some(r.ctx_pos as f32 / m as f32), _ => None };
            self.seg_bar(buf, (xx, yy, bar_w), frac.unwrap_or(0.0), p.accent, bg);
            put(buf, xx + bar_w, yy, &frac.map(|f| format!("{:>4.0}%", f * 100.0)).unwrap_or_else(|| "  --%".into()), self.st(p.accent, bg), 5);
            let xx = lbl(self, buf, x0, yy + 1, "TOKS : ");
            let xx = put(buf, xx, yy + 1, &format!("{} / {} ", opt(rt.map(|r| r.ctx_pos)), opt(vm.ctx_max)), self.st(p.text, bg), 24);
            if rt.is_some() {
                put(buf, xx, yy + 1, &format!("({} KV)", vm.kv_type.as_deref().unwrap_or("--")), self.st(p.muted, bg), 12);
            }
            let xx = lbl(self, buf, x0, yy + 2, "GEN  : ");
            let xx = put(buf, xx, yy + 2, &format!("{} ", opt(rt.map(|r| r.gen_tokens))), self.st(p.text, bg), 12);
            put(buf, xx, yy + 2, &format!("tok | TURNS: {}", opt(rt.map(|r| r.turns))), self.st(p.muted, bg), 20);
        }

        // RING-0 RUNTIME
        let i = self.section(buf, (x, y, w, 5), "RING-0 RUNTIME", vm.sim.swarm.then_some("NET SIM"));
        {
            let x0 = i.x + 1;
            let rows = [
                ("HOST : ", vm.host_desc.clone()),
                ("UPTM : ", format!("{} | {} NATIVE", vm.uptime_s.map(fmt_uptime).unwrap_or_else(|| "--:--:--".into()), ctx_k(vm.native_ctx))),
                ("KV   : ", vm.kv_desc.clone().unwrap_or_else(|| "--".into())),
                ("I/O  : ", vm.io_desc.clone()),
            ];
            for (k, (l, v)) in rows.iter().enumerate() {
                let xx = lbl(self, buf, x0, i.y + k as u16, l);
                put(buf, xx, i.y + k as u16, v, self.st(p.text, bg), i.right().saturating_sub(xx + 1));
            }
            let yy = i.y + 4;
            if let Some(s9) = &vm.s9_net {
                // S9-NET-LINE (approved by David 2026-12-17 07:49 ET): label muted, value accent, hold text amber, all
                // bold. Same right limit as today's NET health word (one padding cell before the border).
                let b = |c| self.st(c, bg).add_modifier(Modifier::BOLD);
                let r = i.right().saturating_sub(2);
                let xx = put(buf, x0, yy, "NET: ", b(p.muted), 5);
                match s9 {
                    crate::view::S9Net::Local => {
                        let xx = put(buf, xx, yy, "LOCAL", b(p.accent), r.saturating_sub(xx));
                        put(buf, xx, yy, "  SELF-HEAL UNAVAILABLE", b(p.amber), r.saturating_sub(xx));
                    }
                    crate::view::S9Net::Hold(roles) => {
                        let link = vm.link.as_deref().unwrap_or("OFFLINE");
                        let full = format!("{link} {}", vm.ip);
                        let hold_len = " HOLD: NO ".len() + roles.chars().count();
                        // S9-HOLD-IP-DROP (PROPOSAL, pending David's OK): when link + ip + hold text would truncate,
                        // the ip is dropped so the approved hold words stay whole (like S5-NET-CRC-DROP).
                        let v = if usize::from(xx) + full.chars().count() + hold_len <= usize::from(r) { full } else { link.to_string() };
                        let xx = put(buf, xx, yy, &v, b(p.accent), r.saturating_sub(xx));
                        put(buf, xx, yy, &format!(" HOLD: NO {roles}"), b(p.amber), r.saturating_sub(xx));
                    }
                }
            } else if let Some(s10) = &vm.s10_net {
                let b = |c| self.st(c, bg).add_modifier(Modifier::BOLD);
                let lim = i.right().saturating_sub(1);
                let xx = put(buf, x0, yy, "NET: ", self.st(p.muted, bg), 5);
                let sc = match s10.state.as_str() { "ONLINE" => p.green, "DEGRADED" => p.amber, _ => p.red };
                let xx = put(buf, xx, yy, &s10.state, b(sc), lim.saturating_sub(xx));
                let xx = put(buf, xx + 1, yy, &s10.ip, self.st(p.text, bg), lim.saturating_sub(xx + 1));
                let xx = put(buf, xx + 1, yy, &s10.link, b(p.accent), lim.saturating_sub(xx + 1));
                let peers_txt = format!("{}/{}", s10.peers_alive, s10.peers_total);
                let xx = put(buf, xx + 1, yy, &peers_txt, self.st(p.text, bg), lim.saturating_sub(xx + 1));
                if s10.verified && xx + 5 < lim {
                    put(buf, xx + 1, yy, "HMAC", b(p.teal), lim.saturating_sub(xx + 1));
                }
            } else {
            let xx = put(buf, x0, yy, "NET: ", self.st(p.muted, bg), 5);
            let (link, lc) = match &vm.link { Some(l) => (l.as_str(), p.accent), None => ("OFFLINE", p.red) };
            let xx = put(buf, xx, yy, link, self.st(lc, bg).add_modifier(Modifier::BOLD), 8);
            let xx = put(buf, xx + 1, yy, &vm.ip, self.st(p.text, bg), 16);
            let live = vm.link.is_some();
            let xx = put(buf, xx + 1, yy, if live { "LIVE" } else { "DOWN" }, self.st(if live { p.green } else { p.red }, bg).add_modifier(Modifier::BOLD), 4);
            let health = vm.health.as_deref().unwrap_or("--");
            // S5-NET-CRC-DROP (approved by David 2026-12-16 21:17 ET): on the ETH and WIFI rows only, drop the muted
            // "CRC " label when the full row would truncate the health word; the 8-hex CRC value stays. TB and OFFLINE
            // rows are unchanged. Full row: " CRC " + 8 hex + " " + health must fit before the panel's right padding.
            let fits = usize::from(xx) + 15 + health.chars().count() <= usize::from(i.right());
            let drop_label = matches!(vm.link.as_deref(), Some("ETH") | Some("WIFI")) && !fits;
            let xx = if drop_label { xx } else { put(buf, xx + 1, yy, "CRC ", self.st(p.muted, bg), 4) };
            let crc_x = if drop_label { xx + 1 } else { xx };
            let xx = put(buf, crc_x, yy, &vm.crc.map(|c| format!("{c:08x}")).unwrap_or_else(|| "--------".into()), self.st(p.text, bg), 8);
            let hc = match health { "HEALTHY" | "HEALED" => p.green, "--" => p.muted, _ => p.red };
            put(buf, xx + 1, yy, health, self.st(hc, bg).add_modifier(Modifier::BOLD), i.right().saturating_sub(xx + 2));
            }
        }
    }

    /// Pass 21: compact top view selector bar for [ALL] and [<host>] Multi-View GPU HUD.
    fn hud_selector_bar(&self, buf: &mut Buffer, area: Rect, active: &crate::view::HudView) -> u16 {
        let p = &self.t.p;
        let bg = p.panel;
        let mut x = area.x;
        let y = area.y;
        let max_x = area.x + area.width;
        let mut draw_chip = |label: &str, selected: bool| {
            if x + 2 >= max_x { return; }
            let st = if selected {
                self.st(p.panel, p.accent).add_modifier(Modifier::BOLD)
            } else {
                self.st(p.muted, bg)
            };
            let text = format!("[{label}]");
            let avail = max_x.saturating_sub(x);
            x = put(buf, x, y, &text, st, avail);
            if x < max_x { x += 1; }
        };
        draw_chip("ALL", *active == crate::view::HudView::All);
        draw_chip("LOCAL", *active == crate::view::HudView::Local);
        for n in &self.vm.fleet_nodes {
            if n.is_local { continue; }
            let sel = matches!(active, crate::view::HudView::Peer(h) if h.eq_ignore_ascii_case(&n.host));
            draw_chip(&n.host, sel);
        }
        let hint = "[/]";
        if max_x.saturating_sub(x) > w(hint) {
            put(buf, max_x - w(hint), y, hint, self.st(p.muted, bg), w(hint));
        }
        y + 1
    }

    /// Pass 21 View 1: [ALL] Fleet Overview (Dataflow Topology + Synchronized All-Node Critical Graphs).
    fn hud_all(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.t.p;
        let inner = self.card_tag(buf, area, "GPU HUD :: FLEET", Some("ALL"), self.vm.focus == Focus::App);
        if inner.width < 16 || inner.height < 8 { return; }
        let bg = p.panel;
        let y_after_bar = self.hud_selector_bar(buf, inner, &crate::view::HudView::All);
        let x = inner.x;
        let w = inner.width;
        let rem_h = (inner.y + inner.height).saturating_sub(y_after_bar);
        if rem_h < 6 { return; }

        let nodes = &self.vm.fleet_nodes;
        let online_n = nodes.iter().filter(|n| n.online).count();
        let active_reqs: u32 = nodes.iter().map(|n| n.active_requests).sum();
        let total_tps: f32 = nodes.iter().filter_map(|n| n.tok_per_s).sum();
        let mesh_link = nodes.iter()
            .find(|n| !n.is_local && n.online && !n.link.is_empty() && n.link != "OFFLINE")
            .map(|n| n.link.as_str())
            .or_else(|| self.vm.s10_net.as_ref().map(|s| s.link.as_str()))
            .unwrap_or("LOCAL");

        let topo_h = (nodes.len() as u16 + 4).clamp(5, rem_h / 2);
        let topo_title = format!("SWARM DATAFLOW TOPOLOGY ({mesh_link} MESH)");
        let ti = self.section(buf, (x, y_after_bar, w, topo_h), &topo_title, Some("HMAC"));
        let mut ty = ti.y;
        let tx = ti.x + 1;
        let tw = ti.width.saturating_sub(2);
        if nodes.is_empty() {
            put(buf, tx, ty, "No fleet telemetry yet (waiting for signed /swarm/status)...", self.st(p.muted, bg), tw);
        } else {
            // Pass 21.1: size the host column to the longest hostname (min 8) and pick the richest
            // role/chip/GPU/status detail that fits, so nothing clips at the right edge.
            let host_col = nodes.iter().map(|n| n.host.chars().count()).max().unwrap_or(8).max(8) as u16;
            for n in nodes {
                if ty >= ti.y + ti.height.saturating_sub(1) { break; }
                let dot_c = if !n.online { p.red } else if n.active_requests > 0 { p.green } else if n.verified { p.accent } else { p.amber };
                let gpu_s = n.gpu_util_pct.map(|g| format!("{g:.0}%")).unwrap_or_else(|| "--%".into());
                let role_s = if n.roles.is_empty() { "Node" } else { n.roles.as_str() };
                let chip_s = if n.chip.is_empty() { "Apple Silicon" } else { n.chip.as_str() };
                let state_s = if !n.online { "OFFLINE" } else if n.active_requests > 0 { "ACTIVE" } else { "IDLE" };
                let mut cx = tx;
                cx = put(buf, cx, ty, "● ", self.st(dot_c, bg), 2);
                let hc = host_col.min((tx + tw).saturating_sub(cx));
                cx = put(buf, cx, ty, &format!("{:<width$}", n.host, width = hc as usize), self.st(p.ink, bg).add_modifier(Modifier::BOLD), hc);
                cx = put(buf, cx, ty, &format!(" {:<4}", n.link), self.st(p.teal, bg), 6);
                let avail = (tx + tw).saturating_sub(cx);
                let rc = compact_roles(role_s);
                let cs = short_chip(chip_s);
                let cands = [
                    format!(" {role_s} · {chip_s} · GPU {gpu_s} {state_s}"),
                    format!(" {role_s} · {cs} · GPU {gpu_s} {state_s}"),
                    format!(" {rc} · {cs} · GPU {gpu_s} {state_s}"),
                    format!(" {rc} · {cs} · {gpu_s} {state_s}"),
                    format!(" {rc} {cs} {gpu_s} {state_s}"),
                    format!(" {cs} {gpu_s} {state_s}"),
                    format!(" {gpu_s} {state_s}"),
                ];
                put(buf, cx, ty, fit_pick(&cands, avail), self.st(p.muted, bg), avail);
                ty += 1;
            }
            let flow_y = ti.y + ti.height.saturating_sub(1);
            if flow_y >= ti.y {
                if let Some(fl) = nodes.iter().find_map(|n| n.active_flow.as_ref()) {
                    // Pass 21.1: width-adaptive flow line; from/to hosts and HMAC are always kept.
                    let cands = [
                        format!("FLOW: {} -- {} · POST /v1/chat · HMAC > {} ({:.1} tok/s)", fl.from, fl.link, fl.to, fl.tok_per_s),
                        format!("FLOW: {} -- {} · POST /v1/chat · HMAC > {}", fl.from, fl.link, fl.to),
                        format!("FLOW: {} -- {} · POST /v1/chat · HMAC>{}", fl.from, fl.link, fl.to),
                        format!("FLOW: {}>{} {} POST /v1/chat HMAC", fl.from, fl.to, fl.link),
                        format!("FLOW: {}>{} {} HMAC", fl.from, fl.to, fl.link),
                        format!("{}>{} {} HMAC", fl.from, fl.to, fl.link),
                    ];
                    // Prefer the padded width; borrow the padding columns only when that lets a
                    // richer (earlier) candidate fit.
                    let fits_at = |width: u16| cands.iter().position(|c| w_(c) <= width).unwrap_or(cands.len());
                    let best_padded = fits_at(tw);
                    let full = ti.width;
                    let (fx, fw) = if best_padded == 0 || fits_at(full) >= best_padded {
                        (tx, tw)
                    } else if fits_at(tw + 1) < best_padded {
                        (ti.x, tw + 1)
                    } else {
                        (ti.x, full)
                    };
                    put(buf, fx, flow_y, fit_pick(&cands, fw), self.st(p.green, bg).add_modifier(Modifier::BOLD), fw);
                } else {
                    let line = format!("MESH: {online_n}/{} online · {active_reqs} active reqs · HMAC-SHA256 verified", nodes.len());
                    put(buf, tx, flow_y, &line, self.st(p.muted, bg), tw);
                }
            }
        }

        let gy = y_after_bar + topo_h + 1;
        let gh = (inner.y + inner.height).saturating_sub(gy);
        if gh < 4 { return; }
        let gi = self.section(buf, (x, gy, w, gh), "CRITICAL GRAPHS :: ALL NODES", Some("LIVE"));
        let gx = gi.x + 1;
        let gw = gi.width.saturating_sub(2);
        let mut cy = gi.y;
        let glyphs: &[&str] = match self.vm.glyphs {
            crate::view::GlyphSet::Full => &[" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"],
            crate::view::GlyphSet::Basic => &[" ", "▄", "█"],
        };
        let ghost_col = nodes.iter().map(|n| n.host.chars().count()).max().unwrap_or(8).max(8) as u16;
        for n in nodes {
            if cy + 1 >= gi.y + gi.height { break; }
            let gpu = n.gpu_util_pct.unwrap_or(0.0);
            let active_tag = if n.active_requests > 0 { "ACT" } else if n.online { "OK " } else { "OFF" };
            let tag_c = if n.active_requests > 0 { p.green } else if n.online { p.accent } else { p.red };
            let mem_s = match (n.mem_used_mib, n.mem_total_mib) {
                (Some(u), Some(t)) if t > 0 => format!("MEM {:.1}/{:.0}G", u as f32 / 1024.0, t as f32 / 1024.0),
                _ => "MEM --/--G".into(),
            };
            let temp_s = n.gpu_temp_c.map(|t| format!("{t:.0}°C")).unwrap_or_else(|| "--°C".into());
            let tps_s = n.tok_per_s.map(|t| format!("{t:.1}t/s")).unwrap_or_else(|| "--t/s".into());
            let tail = format!("{mem_s} {temp_s} {tps_s}");
            let has_bar_row = cy + 2 < gi.y + gi.height && nodes.len() <= 4;
            let host_col = ghost_col.min(gw.saturating_sub(12)).max(1);
            // Columns before the spark: host + " " + "NNN%" + " " + tag + " ".
            let pre = host_col + 1 + 4 + 1 + 3 + 1;
            let one_line = pre + 10 + 1 + w_(&tail) <= gw;
            // Pass 21.1: when MEM/temp/tok/s do not fit on line 1, move them to line 2 beside the
            // purple memory bar (if that row exists); otherwise shrink the spark so the tail fits.
            let tail_on_bar_row = !one_line && has_bar_row;
            let mut cx = gx;
            cx = put(buf, cx, cy, &format!("{:<width$}", n.host, width = host_col as usize), self.st(p.ink, bg).add_modifier(Modifier::BOLD), host_col);
            cx = put(buf, cx, cy, &format!(" {gpu:>3.0}% "), self.st(tag_c, bg).add_modifier(Modifier::BOLD), 6);
            cx = put(buf, cx, cy, active_tag, self.st(tag_c, bg), 3);
            cx += 1;
            let spark_room = (gx + gw).saturating_sub(cx) as usize;
            let spark_w = if one_line || tail_on_bar_row {
                10usize.min(spark_room)
            } else {
                spark_room.saturating_sub(w_(&tail) as usize + 1).min(10)
            };
            let mut spark = String::with_capacity(spark_w);
            let hist = &n.gpu_history;
            let start = hist.len().saturating_sub(spark_w);
            for _ in 0..spark_w.saturating_sub(hist.len()) { spark.push(' '); }
            for &val in &hist[start..] {
                let frac = (val / 100.0).clamp(0.0, 1.0);
                let idx = (frac * (glyphs.len() - 1) as f32).round() as usize;
                spark.push_str(glyphs[idx.min(glyphs.len() - 1)]);
            }
            cx = put(buf, cx, cy, &spark, self.st(p.accent, bg), spark_w as u16);
            if !tail_on_bar_row {
                cx += 1;
                if one_line {
                    // Right-align the metrics so every node's MEM/temp/tok/s columns line up.
                    let tx0 = (gx + gw).saturating_sub(w_(&tail)).max(cx);
                    put(buf, tx0, cy, &tail, self.st(p.text, bg), (gx + gw).saturating_sub(tx0));
                } else {
                    put(buf, cx, cy, &tail, self.st(p.text, bg), (gx + gw).saturating_sub(cx));
                }
            }
            cy += 1;
            if has_bar_row {
                let mem_frac = match (n.mem_used_mib, n.mem_total_mib) {
                    (Some(u), Some(t)) if t > 0 => (u as f32 / t as f32).clamp(0.0, 1.0),
                    _ => 0.0,
                };
                let bx = gx + host_col + 1;
                if tail_on_bar_row {
                    let tw_ = w_(&tail);
                    let tx0 = (gx + gw).saturating_sub(tw_);
                    let bar_w = tx0.saturating_sub(bx + 2).min(24);
                    if bar_w >= 3 && tx0 > bx {
                        self.seg_bar(buf, (bx, cy, bar_w), mem_frac, p.violet, bg);
                    }
                    put(buf, tx0.max(gx), cy, &tail, self.st(p.text, bg), (gx + gw).saturating_sub(tx0.max(gx)));
                } else {
                    self.seg_bar(buf, (bx, cy, (gx + gw).saturating_sub(bx).min(24)), mem_frac, p.violet, bg);
                }
                cy += 1;
            }
        }
        let sum_y = gi.y + gi.height.saturating_sub(1);
        let cands = [
            format!("FLEET TOTAL: {total_tps:.1} tok/s · {online_n}/{} nodes · {active_reqs} active", nodes.len()),
            format!("FLEET TOTAL: {total_tps:.1} tok/s · {online_n}/{} · {active_reqs} act", nodes.len()),
            format!("FLEET TOTAL: {total_tps:.1} tok/s · {online_n}/{}", nodes.len()),
            format!("TOTAL: {total_tps:.1} tok/s · {online_n}/{}", nodes.len()),
        ];
        put(buf, gx, sum_y, fit_pick(&cands, gw), self.st(p.green, bg).add_modifier(Modifier::BOLD), gw);
    }

    /// Pass 21 View 2: [<host>] Single-Node Option C nvtop Drill-Down using signed /swarm/status telemetry.
    fn hud_peer(&self, area: Rect, buf: &mut Buffer, host: &str) {
        let p = &self.t.p;
        let title = format!("GPU HUD :: {}", host.to_ascii_uppercase());
        let inner = self.card_tag(buf, area, &title, Some("PEER"), self.vm.focus == Focus::App);
        if inner.width < 16 || inner.height < 8 { return; }
        let bg = p.panel;
        let target_view = crate::view::HudView::Peer(host.to_string());
        let y0 = self.hud_selector_bar(buf, inner, &target_view);
        let x = inner.x;
        let w = inner.width;
        let node = self.vm.fleet_nodes.iter().find(|n| n.host.eq_ignore_ascii_case(host));
        let Some(n) = node else {
            put(buf, x + 1, y0 + 1, &format!("Peer '{host}' not found in live fleet telemetry."), self.st(p.muted, bg), w.saturating_sub(2));
            return;
        };

        let gpu = n.gpu_util_pct.unwrap_or(0.0);
        let role_s = if n.roles.is_empty() { "Peer" } else { n.roles.as_str() };
        let chip_s = if n.chip.is_empty() { "Apple Silicon" } else { n.chip.as_str() };
        let status_s = if !n.online { "OFFLINE".into() } else { format!("ACTIVE {gpu:.0}%") };
        let hu = n.host.to_ascii_uppercase();
        let cs = short_chip(chip_s);
        let hdr_c = [
            format!("{hu} ({role_s} · {chip_s} · {status_s})"),
            format!("{hu} ({role_s} · {cs} · {status_s})"),
            format!("{hu} ({cs} · {status_s})"),
            format!("{hu} {status_s}"),
        ];
        put(buf, x, y0, fit_pick(&hdr_c, w), self.st(if n.online { p.ink } else { p.red }, bg).add_modifier(Modifier::BOLD), w);

        let mut y = y0 + 1;
        let rem = (inner.y + inner.height).saturating_sub(y);
        if rem < 9 { return; }
        let sec_h = ((rem.saturating_sub(3)) / 3).max(3);

        let gi = self.section(buf, (x, y, w, sec_h), "GPU COMPUTE UTIL", Some(&n.link));
        y += sec_h + 1;
        {
            let x0 = gi.x + 1;
            let bw = gi.width.saturating_sub(2);
            let pct_s = n.gpu_util_pct.map(|v| format!("{v:.1}%")).unwrap_or_else(|| "--%".into());
            let temp_s = n.gpu_temp_c.map(|t| format!("{t:.1}°C")).unwrap_or_else(|| "--°C".into());
            let cores_s = n.gpu_cores.map(|c| format!("{c}c")).unwrap_or_else(|| "--c".into());
            let c = [
                format!("{pct_s}  TEMP {temp_s}  CORES {cores_s}"),
                format!("{pct_s} TEMP {temp_s} {cores_s}"),
                format!("{pct_s} {temp_s}"),
            ];
            put(buf, x0, gi.y, fit_pick(&c, bw), self.st(p.accent, bg).add_modifier(Modifier::BOLD), bw);
            if gi.height >= 2 {
                self.seg_bar(buf, (x0, gi.y + 1, bw), (gpu / 100.0).clamp(0.0, 1.0), p.accent, bg);
            }
            if gi.height >= 3 && !n.gpu_history.is_empty() {
                let plot_area = Rect { x: x0, y: gi.y + 2, width: bw, height: gi.height - 2 };
                self.plot(buf, plot_area, &n.gpu_history, None, p.accent);
            }
        }

        let mi = self.section(buf, (x, y, w, sec_h), "UNIFIED MEMORY", None);
        y += sec_h + 1;
        {
            let x0 = mi.x + 1;
            let bw = mi.width.saturating_sub(2);
            let (mem_txt, frac) = match (n.mem_used_mib, n.mem_total_mib) {
                (Some(u), Some(t)) if t > 0 => {
                    let free_g = t.saturating_sub(u) as f32 / 1024.0;
                    (format!("{:.1} / {:.1} GiB  (free {:.1} GiB)", u as f32 / 1024.0, t as f32 / 1024.0, free_g), (u as f32 / t as f32).clamp(0.0, 1.0))
                }
                _ => ("-- / -- GiB".into(), 0.0),
            };
            let mem_short = match (n.mem_used_mib, n.mem_total_mib) {
                (Some(u), Some(t)) if t > 0 => format!("{:.1}/{:.1} GiB (free {:.1})", u as f32 / 1024.0, t as f32 / 1024.0, t.saturating_sub(u) as f32 / 1024.0),
                _ => "--/-- GiB".into(),
            };
            let c = [mem_txt.clone(), mem_short];
            put(buf, x0, mi.y, fit_pick(&c, bw), self.st(p.text, bg).add_modifier(Modifier::BOLD), bw);
            if mi.height >= 2 {
                self.seg_bar(buf, (x0, mi.y + 1, bw), frac, p.violet, bg);
            }
        }

        let ii = self.section(buf, (x, y, w, sec_h), "INFERENCE", Some("MLX"));
        y += sec_h + 1;
        {
            let x0 = ii.x + 1;
            let bw = ii.width.saturating_sub(2);
            let tps_s = n.tok_per_s.map(|t| format!("{t:.1} tok/s")).unwrap_or_else(|| "-- tok/s".into());
            let avg_s = if n.tps_history.is_empty() {
                "--".into()
            } else {
                let sum: f32 = n.tps_history.iter().sum();
                format!("{:.1}", sum / n.tps_history.len() as f32)
            };
            let c = [
                format!("{tps_s}  avg {avg_s}  reqs:{}  eng:{}", n.active_requests, n.engine),
                format!("{tps_s} avg {avg_s} reqs:{}", n.active_requests),
                format!("{tps_s} reqs:{}", n.active_requests),
            ];
            put(buf, x0, ii.y, fit_pick(&c, bw), self.st(p.green, bg).add_modifier(Modifier::BOLD), bw);
            if ii.height >= 2 && !n.tps_history.is_empty() {
                let plot_area = Rect { x: x0, y: ii.y + 1, width: bw, height: ii.height - 1 };
                self.plot(buf, plot_area, &n.tps_history, None, p.green);
            }
        }

        let flow_y = y.min(inner.y + inner.height.saturating_sub(1));
        let hmac_s = if n.verified { "HMAC OK" } else { "UNVERIFIED" };
        // Pass 21.1: width-adaptive LIVE FLOW strip; hosts, link and HMAC status are always kept.
        if let Some(ref fl) = n.active_flow {
            let (f, t, l, r) = (&fl.from, &fl.to, &fl.link, fl.tok_per_s);
            let c = [
                format!("LIVE FLOW: {f} -> {t} via {l} ({r:.1} tok/s) | {hmac_s}"),
                format!("LIVE FLOW: {f} -> {t} via {l} ({r:.1} t/s) | {hmac_s}"),
                format!("LIVE FLOW: {f} -> {t} via {l} {r:.1}t/s | {hmac_s}"),
                format!("LIVE FLOW: {f} -> {t} via {l} | {hmac_s}"),
                format!("LIVE FLOW: {f}->{t} {l} {r:.1}t/s | {hmac_s}"),
                format!("FLOW: {f}->{t} {l} {r:.1}t/s | {hmac_s}"),
                format!("{f}->{t} {l} {r:.1}t/s | {hmac_s}"),
                format!("{f}->{t} {l} | {hmac_s}"),
            ];
            put(buf, x, flow_y, fit_pick(&c, w), self.st(p.green, bg).add_modifier(Modifier::BOLD), w);
        } else {
            let l = &n.link;
            let c = [
                format!("LIVE FLOW: IDLE (signed /swarm/status via {l} | {hmac_s})"),
                format!("LIVE FLOW: IDLE (signed status via {l} | {hmac_s})"),
                format!("LIVE FLOW: IDLE via {l} | {hmac_s}"),
                format!("IDLE via {l} | {hmac_s}"),
            ];
            put(buf, x, flow_y, fit_pick(&c, w), self.st(p.muted, bg), w);
        }
    }

    /// S8d: the live slot, only while app_active and the app read one; otherwise the inactive wording stays.
    fn live_slot(&self) -> Option<crate::view::LiveSlot> { self.vm.app_slot.filter(|_| self.vm.app_active) }

    fn apps(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.t.p;
        put(buf, area.x + 1, area.y, &apps_title(self.vm.app_count), self.st(p.accent, p.canvas).add_modifier(Modifier::BOLD), area.width - 1);
        let body = Rect { y: area.y + 1, height: area.height - 1, ..area };
        let i = self.card(buf, body, "INSTALLED APPS (RAM-FS)", self.vm.focus == Focus::App);
        let x = put(buf, i.x + 1, i.y, "[1] ", self.st(p.muted, p.panel), 4);
        let x = put(buf, x, i.y, "[C] ", self.st(p.amber, p.panel), 4);
        let x = put(buf, x, i.y, &self.vm.app_name, self.st(p.ink, p.panel), 16);
        // S3-POLISH-2: the sandboxed app slot is not active until S6, so the app is muted "OFF", not green "READY".
        // S6-F2-LIVE (David approved 2026-12-17 05:35 ET): while the slot is live (app_active) the app is green "READY".
        let (state, colour) = if self.live_slot().is_some() { ("READY", p.green) } else { ("OFF", p.muted) };
        put(buf, x + 2, i.y, state, self.st(colour, p.panel), 6);
        put(buf, i.x + 1, i.bottom() - 1, "TAB:Focus  1/Enter:Run  ESC:Chat", self.st(p.muted, p.panel), i.width - 2);
    }

    fn app(&self, area: Rect, buf: &mut Buffer) {
        let p = &self.t.p;
        let x = put(buf, area.x + 1, area.y, &format!("APP :: {}", self.vm.app_name), self.st(p.accent, p.canvas).add_modifier(Modifier::BOLD), area.width - 1);
        let x = put(buf, x, area.y, " [C] ", self.st(p.amber, p.canvas), 5);
        let (state, colour) = if self.live_slot().is_some() { ("[LIVE]", p.green) } else { ("[OFF]", p.muted) };
        put(buf, x, area.y, state, self.st(colour, p.canvas), 6);
        let body = Rect { y: area.y + 1, height: area.height - 1, ..area };
        let i = self.card(buf, body, &self.vm.app_name, self.vm.focus == Focus::App);
        if let Some(s) = self.live_slot() {
            // S6-F3-LIVE (David approved 2026-12-17 05:35 ET, mockup golden/png/s6/f3_proposed.png): only while the
            // sandboxed app slot is live. S8d: bank, generation, CRC32 and self-test counts are the real slot values.
            let bold = |st: Style| st.add_modifier(Modifier::BOLD);
            let x = put(buf, i.x + 1, i.y, "sandboxed app slot: ", self.st(p.muted, p.panel), i.width - 2);
            let x = put(buf, x, i.y, "ACTIVE", bold(self.st(p.green, p.panel)), i.right().saturating_sub(x + 1));
            put(buf, x, i.y, &format!("  bank {}  gen {}", s.bank, s.generation), self.st(p.muted, p.panel), i.right().saturating_sub(x + 1));
            if i.y + 1 < i.bottom() {
                let x = put(buf, i.x + 1, i.y + 1, "CRC32 ", self.st(p.muted, p.panel), i.width - 2);
                let x = put(buf, x, i.y + 1, &format!("{:08x}", s.crc32), self.st(p.text, p.panel), i.right().saturating_sub(x + 1));
                let x = put(buf, x, i.y + 1, &format!("  self-test {}+{} ", s.forward_pass, s.reverse_pass), self.st(p.muted, p.panel), i.right().saturating_sub(x + 1));
                put(buf, x, i.y + 1, "PASS", bold(self.st(p.green, p.panel)), i.right().saturating_sub(x + 1));
            }
        } else {
            put(buf, i.x + 1, i.y, "sandboxed app slot: not active yet (S6)", self.st(p.muted, p.panel), i.width - 2);
        }
    }
}

/// Optional number, "--" when unavailable.
fn opt<T: std::fmt::Display>(v: Option<T>) -> String { v.map(|v| v.to_string()).unwrap_or_else(|| "--".into()) }

/// Optional context size in "32K" style.
fn ctx_k(v: Option<u32>) -> String { v.map(fmt_k).unwrap_or_else(|| "--".into()) }

/// "32K" style.
pub fn fmt_k(n: u32) -> String { if n >= 1024 && n % 1024 == 0 { format!("{}K", n / 1024) } else { n.to_string() } }

/// Pass 20: whether the scroll indicator should be drawn (kept as a helper for clarity).
fn back_rows_hint(vm: &ViewModel) -> bool { vm.chat_scroll > 0 }

fn fmt_uptime(s: u64) -> String { format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) }

fn wrap(s: &str, width: usize) -> Vec<String> {
    // Pass 20: honour explicit line breaks so multi-line replies (local or routed from a peer) keep their
    // paragraphs and list items instead of running together (ratatui drops control characters when drawing).
    if s.contains('\n') {
        let mut out = Vec::new();
        for part in s.split('\n') {
            out.extend(wrap_one(part.strip_suffix('\r').unwrap_or(part), width));
        }
        return out;
    }
    wrap_one(s, width)
}

fn wrap_one(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in s.split(' ') {
        let lw = line.chars().count();
        let ww = word.chars().count();
        if lw > 0 && lw + 1 + ww > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() { line.push(' '); }
        line.push_str(word);
        while line.chars().count() > width {
            let head: String = line.chars().take(width).collect();
            line = line.chars().skip(width).collect();
            out.push(head);
        }
    }
    out.push(line);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps() {
        assert_eq!(wrap("aaa bbb ccc", 7), vec!["aaa bbb", "ccc"]);
        assert_eq!(wrap("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
    }
    #[test]
    fn wrap_keeps_explicit_newlines_as_rows() {
        assert_eq!(wrap("Here:\n1. one\n2. two", 40), vec!["Here:", "1. one", "2. two"]);
        assert_eq!(wrap("para one\n\npara two\r\nend", 40), vec!["para one", "", "para two", "end"]);
        assert_eq!(wrap("aaa bbb ccc\ndd", 7), vec!["aaa bbb", "ccc", "dd"]);
        assert_eq!(wrap("trailing\n", 10), vec!["trailing", ""]);
    }
    #[test]
    fn kfmt() {
        assert_eq!(fmt_k(32768), "32K");
        assert_eq!(fmt_k(1184), "1184");
    }
}
