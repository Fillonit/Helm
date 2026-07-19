# Helm "Refined Instrument" Redesign Implementation Plan

> **For agentic workers:** Execute task-by-task. The **approved mockup is the visual source of truth**: `scratchpad/helm-redesign.html` (artifact https://claude.ai/code/artifact/31999930-eaf2-457a-ad24-adcd6760141a). Each task ports one surface of that mockup into the real React/Tailwind app, preserving all behavior. Steps use `- [ ]`.

**Goal:** Elevate the Helm desktop UI from flat/utilitarian to a premium "refined instrument" look — real surface elevation, a confident type scale, metadata rendered as designed chips (not debug text), labeled controls, and deliberate teal — without changing any behavior.

**Architecture:** Extend `tokens.css` with an elevation ladder + shared primitives (chips, pills, segmented control, shadows, radii) mapped into the Tailwind v4 `@theme` so components use token classes. Then restyle each component's markup/classes to match the mockup. Logic, data flow, props, and RPC calls are untouched — this is a presentation-layer change.

**Tech Stack:** Existing — Vite 6 + React 18 + TS strict + Tailwind v4 (`@theme inline`) + Zustand + lucide-react. No new dependencies.

## Global Constraints

- **Token-only colors.** Every color lives in `tokens.css` (`:root` vars + `@theme` mappings). Any raw hex in a `.tsx` is a review defect. New surfaces/chips get named tokens.
- **Keep the shipped fonts:** Instrument Sans Variable (UI) + IBM Plex Mono (data). The mockup used SF Pro as a stand-in — do NOT switch fonts.
- **Behavior frozen.** No changes to props, state, stores, `client.ts`, event flow, or RPC. Existing `pnpm test` stays green every task. Components still call the daemon only via `src/lib/client.ts`.
- **Committed dark theme** (single theme — dark-first by identity).
- TS strict, no `any`, explicit return types on exported components (`: JSX.Element` / `: JSX.Element | null`).
- Per task touching the frontend: `pnpm exec tsc --noEmit` + `pnpm test` + `pnpm build` green, and a **visual check** against the mockup in the running dev app (Vite HMR — no restart needed).
- Accent teal (`--accent`) only on: active state, primary action, running status. Semantic status (amber/green/red/violet) is separate from accent.
- Conventional Commits < 72 chars; plain `git commit` (NEVER `--author`).
- Icons: lucide-react only, consistent stroke (~1.75–2).

## File Structure

- `src/styles/tokens.css` — elevation ladder, ink ramp, shadows, radii, `@theme` mappings, primitive utility classes (`.chip`, `.pill`, `.surface-1/2/3`, top-highlight helper), keyframes. Foundation for all tasks.
- `src/components/ui/Button.tsx`, `ui/StatusDot.tsx`, `ui/Dialog.tsx` — primitives.
- `src/components/Sidebar.tsx` — elevation, active rail, group heads, footer.
- `src/components/WorkspaceView.tsx` — header (title/branch chip/status pill/controls), start block, layout.
- `src/components/SessionTabs.tsx` — tab styling + active glow.
- `src/components/Transcript.tsx` + `cards/MessageCard.tsx`, `cards/ToolCard.tsx`, `cards/CostTick.tsx` — composed thread, avatars, tool card w/ diff, cost/system chips.
- `src/components/Composer.tsx` — box, focus ring, footer meta, send.
- `src/components/ChangesPanel.tsx` — file rows, kind chips, commit action, empty state.
- `src/components/ModelPicker.tsx` — align dropdowns with the segmented/chip language.
- `src/App.tsx` — EmptyState polish, shell background.

---

### Task 1: Design tokens — elevation ladder + primitives

**Files:** Modify `src/styles/tokens.css`.

Port the mockup's `:root` token block: elevation ladder (`--canvas #08090B`, `--sidebar #0E0F13`, `--panel #131418`, `--card #191A1F`, `--card-2 #1F2127`), `--line #26272C`, `--line-2 #1C1D22`, `--hl rgba(255,255,255,.045)`; ink ramp (`--ink #ECEDF0`, `--ink-2 #9DA0A8`, `--ink-3 #61646C`, `--ink-4 #45474E`); accent (`--accent #2DD4BF`, `--accent-h`, `--accent-dim #0F3D38`, `--accent-ink #052B25`); status colors (keep existing). Radii `--r-sm/r/r-lg/r-xl`; shadows `--shadow-card`, `--shadow-pop`.

Map into `@theme inline`: `--color-canvas`, `--color-sidebar`, `--color-panel`, `--color-card`, `--color-card-2`, `--color-line`, `--color-line-subtle`, `--color-ink/ink-2/ink-3/ink-4`, `--color-accent`, `--color-accent-hover`, `--color-accent-dim`, plus `--radius-*` if useful. Keep `bg-bg`/`bg-surface`/`bg-raised` aliases working (map to canvas/panel/card) so existing components don't break before they're migrated.

Add utility classes: `.surface-1/.surface-2/.surface-3` (bg + border + inset top-highlight), `.chip`, `.chip .cost/.sep/.mdl`, `.pill`, and keep existing keyframes (`card-in`, `popover-in`, `dialog-in`, `scrim-in`) + add a subtle `rise`/`itemin` if used. Body font-size, focus-visible ring, scrollbar styling (from mockup).

- [ ] Update tokens, keep old aliases, `pnpm build` green (nothing visually breaks yet).
- [ ] Commit: `feat(app): elevation-ladder design tokens and surface/chip primitives`.

**Verification:** app still renders (old classes resolve via aliases); no visual regression expected yet.

---

### Task 2: Primitives — Button, StatusDot, Dialog

Restyle `Button` variants (primary = teal fill w/ contrast ink + glow; ghost; danger) and sizes to the mockup's button language (radius `--r`, inset highlight). `StatusDot` — the status→color map + optional glow (`box-shadow` for running/waiting) + pulse for running. `Dialog` — raised surface (`--shadow-pop`), stronger scrim (45–60% black), inset highlight, radius `--r-lg`.

- [ ] Restyle, tsc/test/build green, visual check any dialog + a primary button.
- [ ] Commit: `style(app): refine button, status dot, dialog primitives`.

---

### Task 3: Sidebar

Match the mockup: gradient sidebar surface + right border + inset highlight; uppercase group heads (10.5px, 600, tracked, `--ink-4`) with hover-only add buttons; workspace rows with status dot, name (500) + mono branch (`--ink-4`), right-aligned diff-stat; **active row** = raised fill + inset highlight + glowing teal left rail (`::before`); dim treatment for idle rows; footer with settings gear + `helmd` version in mono.

- [ ] Restyle, tsc/test/build green, screenshot sidebar vs mockup.
- [ ] Commit: `style(app): redesign sidebar with elevation and active rail`.

---

### Task 4: Workspace header + start block

Header (52px): title (15px/600) + branch chip (mono, panel bg, hairline), status **pill** (semantic color, soft bg+border, glowing dot), right cluster = the labeled controls + panel-toggle icon button (active = teal tint) + overflow menu (move Archive/Interrupt into it or keep as refined ghost buttons). Start block: agent radio + `ModelPicker`, centered, elevated card feel. Keep all handlers/props.

- [ ] Restyle, tsc/test/build green, screenshot header (running + waiting states).
- [ ] Commit: `style(app): redesign workspace header and start block`.

---

### Task 5: Session tabs

Tabs (40px strip): inactive `--ink-3` → hover `--ink-2` → active `--ink` with a glowing teal underline (`box-shadow`), kind icon, status dot, unread accent dot; refined `+` new-tab icon button + popover already exists (align popover to `--shadow-pop`).

- [ ] Restyle, tsc/test/build green, screenshot tabs.
- [ ] Commit: `style(app): redesign session tabs`.

---

### Task 6: Transcript + cards (the "debug text" fix)

- `MessageCard`: role avatar (you = neutral card; ai = teal-tinted gradient w/ icon), role label, body type (15px), inline `code` chips. Cap column at 700px, gap-5 rhythm (already `max-w-[760px]` → tighten to ~700 + avatars).
- `ToolCard`: elevated card (`--shadow-card`), header row (tool name in accent mono + file path + result badge), diff body with add/del line backgrounds + gutter numbers (mono, tabular).
- `CostTick`: render as a **chip** (mono, tabular, teal `$`, `·` separators, model in accent) — NOT a centered hairline-ruled line.
- System messages (role `system`, e.g. the `model → …` note): render as a **designed pill** with a swap icon ("Switched to **opus · high** — applies next turn"), not italic gray text. (Detect in MessageCard or Transcript.)
- Keep the "Working…" live footer, stagger, jump-to-latest.

- [ ] Restyle, tsc/test/build green, screenshot a live claude turn (message + cost chip + a tool call if available + a system switch note).
- [ ] Commit: `style(app): compose transcript with avatars, tool cards, metadata chips`.

---

### Task 7: Composer

Box (`--card`, `--shadow-card`, inset highlight, radius `--r-lg`); focus-within = teal border + soft ring; textarea; footer meta row (`⏎ send · ⇧⏎ newline` in mono key chips, current model/effort on the right); teal send button with glow. Keep send/interrupt/keyboard logic + error surface.

- [ ] Restyle, tsc/test/build green, screenshot composer (idle + focused + error).
- [ ] Commit: `style(app): redesign composer`.

---

### Task 8: Changes panel + empty states + App shell

`ChangesPanel`: header (uppercase label + count chip + refresh) ; file rows (kind chip M/A/D w/ semantic color, mono path w/ dim dir prefix, +/− diff-stat), commit action button in footer; polished empty state. `App` EmptyState (compass icon, refined copy) + shell background (canvas + faint vignette). `TerminalPane` — ensure its frame matches (panel bg, padding) without touching xterm behavior.

- [ ] Restyle, tsc/test/build green, screenshot changes panel (populated + empty) and the no-project empty state.
- [ ] Commit: `style(app): redesign changes panel, empty states, shell`.

---

### Task 9: ModelPicker alignment

Make the picker's two dropdown triggers read as the labeled segmented control from the header mockup (cap + value + chevron), and the popover use `--shadow-pop` + chip-style options with the current value marked. Keep the promise-cache + all behavior.

- [ ] Restyle, tsc/test/build green, screenshot the picker open in header + start block.
- [ ] Commit: `style(app): align model/effort picker with control language`.

---

### Task 10: Final visual QA + verification

- [ ] Full pass comparing every surface to the mockup; fix rough edges (spacing rhythm, hover/focus states, contrast AA on text).
- [ ] `pnpm exec tsc --noEmit && pnpm test && pnpm build` green; `cargo` untouched.
- [ ] Screenshot the whole app; confirm no raw hex in any `.tsx` (`rg "#[0-9a-fA-F]{3,8}" src --glob '*.tsx'` → empty).
- [ ] Commit: `style(app): final polish pass for refined-instrument redesign`.

---

## Done means

- The running app matches the approved mockup's visual language across sidebar, header, tabs, transcript, composer, changes panel, dialogs, pickers, empty states.
- All behavior unchanged; `pnpm test` + `pnpm build` + `tsc` green; no raw hex in `.tsx`.
- Metadata (cost, model switch) reads as designed chips/pills, not debug text.
