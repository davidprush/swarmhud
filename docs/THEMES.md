# Themes

Token slots are llm.asm os/theme.inc (24 colours) plus ink (strongest text).

HUDdy source: davidprush/huddy-themes PALETTE.md (HUDdy Themes 1.1, Soft Contrast Spec 1.0). That file says every
HUDdy theme (VS Code davidprush.huddy-theme, Ghostty, bat, btop ...) is generated from these values by one script.
The values agree with the plan page's reading of the VS Code Marketplace theme (#080e19, #0d192c, #112138, #5ee1ff,
#3ef0ff, #3dffa8, #ffb547, #ff5470, #c792ff, #64d2ff, #1b2e41). No colour was invented.

| Slot | Use on screen | HUDdy | HUDdy role | Matrix (repo) | Fault (repo doom) |
|---|---|---|---|---|---|
| canvas | screen background | #080e19 | background | #020a04 | #120608 |
| panel | card fill | #0d192c | surface | #061a0b | #1d0b0e |
| chat | chat fill | #080e19 | background | #041207 | #17080b |
| bar | top/bottom bars | #112138 | panel-2 / raised | #08220f | #260e12 |
| plot | chart background | #080e19 | background | #030e06 | #140709 |
| track | unfilled bar | #1b2e41 | hairline | #0a2812 | #2e1217 |
| border | card borders | #47aac2 | corner bracket | #14532d | #5c1c24 |
| focus | focused border, active tab | #3ef0ff | neon cyan | #00ff88 | #ff2a40 |
| grid | dividers | #275e6d | pane border | #0c3318 | #381218 |
| accent | titles, keys | #5ee1ff | accent cyan | #00ff88 | #ff2a40 |
| teal | util chart | #64d2ff | midnight blue | #22ff99 | #ff6b35 |
| green | values, TEMP bar, tok/s | #3dffa8 | OK green | #00e676 | #f97316 |
| lime | test passes | #77ffc2 | bright green (derived) | #4ade80 | #facc15 |
| amber | CORE bar, PEAK, badge | #ffb547 | warn amber | #a3e635 | #fb923c |
| red | faults | #ff5470 | danger red | #ff4466 | #ff1744 |
| violet | memory | #c792ff | magenta (derived) | #34d399 | #e879f9 |
| text | body text | #c2cfdc | text | #d1fae5 | #fde8e8 |
| muted | labels | #7d93ad | muted | #4ade80 | #c08088 |
| dim | faint | #5e7084 | faint (derived) | #166534 | #6e353d |
| you_fg | Swarm/Node speaker | #3dffa8 | OK green | #00ff88 | #facc15 |
| ai_fg | model speaker | #5ee1ff | accent cyan | #6ee7b7 | #ff4d5e |
| pill_bg | idle badge | #142c3d | selected tint | #0b2d16 | #361117 |
| spark | (reserved) | #2a586d | dim graph blue | #065f36 | #7f1d1d |
| tps | (reserved) | #684c23 | dim graph amber | #3f6212 | #7c2d12 |
| ink | model reply text | #d6e4f2 | ink-high | #d1fae5 (=text) | #fde8e8 (=text) |

Open points (plan page): HUDdy has no lavender or teal token, so memory uses magenta #c792ff and the util chart
midnight blue #64d2ff; the reference screenshot colours were never sampled. Matrix/Fault "ink" reuse their text colour.
Terminal.app without truecolor gets the nearest xterm-256 colours (ColorMode::Ansi256).

## S2 additions (no new colours)
- SIM tags (row-0 legend, INFERENCE " SIM ", RING-0 " NET SIM ", chat " TRANSCRIPT SIM "): canvas text on the theme's
  amber token, bold. The inline "SIM" after "QMD TENSOR GRAPH" and the memory legend: amber text on the panel.
- "--" for unavailable readings uses the same token as the reading it replaces (no grey-out), so layout and colour do
  not jump when a source appears.
- Basic glyph mode changes only chart glyphs (" ▄█" instead of eighth blocks); colours are identical.
