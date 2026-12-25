# AURAForge Gamepad Suite - Unslop Design Chart

## Identity & Intent
- **Application Type:** Native Windows 11 desktop hardware diagnostic, DualSense/DSX actuator lab, and virtual controller mapping instrument (`winit` + `egui` + `egui_glow`).
- **Base Style:** `monochrome` (high-contrast neutral instrument surfaces, `1px` hairline dividers, tabular monospace telemetry, zero nested card-in-card containers).
- **Primary Task on Launch:** Live controller workspace immediately visible on frame 1. Do not block startup with a welcome modal or multi-step tutorial banner.

## Intentional Brand & Personalization Decisions (Keep)
- **User-Selectable Single Functional Accent:** Default functional accent is Cobalt Blue (`#2563EB`) on Obsidian Monochrome (`#0A0A0B` / `#121214`). Users may switch between 4 surface presets (*Obsidian Dark*, *OLED Pure Black*, *Slate Studio*, *Daylight High-Contrast*) and choose a custom single functional accent color in Settings.
- **Accent Restraint Rule:** Exactly ONE functional accent color is active at a time, reserved for active toggle states, focused input rings, and primary shaped output vectors. Avoid multi-stop neon gradients and decorative pills next to static labels.
- **Semantic Hardware Verdict Colors:** Reserved strictly for measured diagnostic states (`PASS` `#16A34A`, `WARN` `#D97706`, `FAIL` `#DC2626`). Uncalibrated or untouched hardware displays neutral `Untested` (`#71717A`), not pre-filled `PASS`.

## Non-Negotiable Quality Invariants
1. **Contrast:** Primary and secondary text maintain `>= 4.5:1` contrast against active surface presets; custom user accent colors are luminance-clamped for legibility.
2. **Focus & Keyboard Safety:** 60 Hz background telemetry refreshes (`ArcSwap`) do not steal keyboard focus, reset slider drags, or regenerate widget IDs. Interactive controls remain reachable via `Tab` with a visible `2px` focus ring.
3. **DPI & Zoom Scaling:** Layout reflows and scrolls cleanly from `100%` to `200%` Windows DPI scaling down to `1120x740` without clipped buttons.
4. **Vector Iconography:** Controller symbols (Cross, Circle, Square, Triangle, Paddles), bus indicators, and gauges use crisp vector geometry (`egui::Painter`) rather than emoji or Unicode text stand-ins.
5. **Actionable Error States:** Driver or transport notices state the specific cause and offer a direct recovery action (power-only USB cable notice, 1-click ViGEmBus install, or USB 4-channel audio fix).