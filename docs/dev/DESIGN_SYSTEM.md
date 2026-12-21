# DESIGN_SYSTEM.md — Visual Architecture, Tokens & Mandatory Chrome

> **Scope**: Authoritative UI/UX specification for `FolioTrail`.
> **Phase 1 (Windows)**: Native Win32 + Direct2D / DirectWrite / DirectComposition with Windows 11 Mica / Mica Alt.
> **Phase 2 (macOS)**: Native Swift + AppKit (`NSVisualEffectView` vibrancy, SF Symbols, native AppKit metrics) consuming the exact same semantic tokens and interaction contracts.
> **Rule**: Agents MUST NOT invent ad-hoc hex colors, arbitrary pixel spacings, or omit mandatory desktop file-manager chrome in the name of "minimalism".

---

## 1. Anti-Cliché Rule: Mandatory Desktop Chrome Checklist

AI models frequently over-simplify file managers into stripped-down web-app mockups, silently dropping essential desktop controls. **Every main window MUST implement all of the following chrome elements—omitting any of them fails review:**

### 1.1 Integrated Titlebar & Tab Strip (`height: 40px` at 100% DPI)
- Tabs live directly in the titlebar to maximize vertical file-list space.
- Each tab shows: small folder/drive icon + truncated title + close button (`×`, visible on hover or active tab) + subtle dirty/loading spinner when I/O is pending.
- `+` New Tab button immediately after the last tab.
- **Windows Snap Layouts**: `WM_NCHITTEST` MUST return `HTMAXBUTTON` on the custom maximize button so Windows 11 Snap Layouts hover menu works natively.

### 1.2 Navigation & Address Toolbar (`height: 40px`, NEVER hidden by default)
Every active pane (or unified toolbar bound to the focused pane) MUST include the full classic navigation cluster on the left—**never omit "Up"**:
1. **Back (`←`)** — `Alt + Left` / Mouse XButton1 (on button-up). Disabled state when history stack is empty; long-press or right-click opens recent history dropdown.
2. **Forward (`→`)** — `Alt + Right` / Mouse XButton2 (on button-up).
3. **Up to Parent Directory (`↑`)** — `Alt + Up` / `Backspace`. **MANDATORY.** Disabled only at virtual root (e.g., This PC / `/`).
4. **Refresh / Stop (`↻` / `×`)** — `F5` / `Ctrl + R`. Morphs into a `Cancel` (`×`) button while a slow directory (e.g., SMB/NAS) is loading.
5. **Interactive Breadcrumb & Editable Path Bar (Flex-grow center)**:
   - Displays clickable path segments (`This PC > D: > Projects > Core`) with `>` chevron dropdowns to jump into sibling folders.
   - Clicking empty space inside the bar, or pressing `Ctrl + L` / `Alt + D`, switches immediately to a selectable text input with autocomplete.
   - Displays a subtle inline icon for special namespaces (WSL, SMB, Archive, Recycle Bin, Read-Only).
6. **Instant Filter / Search Box (Right side, `width: 220px–280px`)**:
   - `Ctrl + F` focuses local live filter; `Ctrl + K` opens global instant search (Everything / MFT / Spotlight) command palette.
7. **Compact Action Cluster (Far Right)**:
   - View Mode Switcher (`Details` / `Grid` / `Gallery`), Sort & Group menu, Split Pane toggle (`Ctrl + \`), Preview Pane toggle (`Alt + P`), and Overflow/Settings (`⋯`).

### 1.3 Sidebar (`width: 220px`, resizable `160px–360px`, collapsible via `Ctrl + B`)
- **Pinned / Favorites** (offline-resilient: disconnected NAS/USB stays visible in muted state, never vanishes).
- **This PC / Drives** with slim horizontal storage usage bars (`3px` height, turns warning amber at >85%, danger red at >95%).
- **Cloud Drives** (OneDrive / Google Drive / iCloud) & **Network / Devices** (SMB, WSL, Android MTP/ADB).
- **Recycle Bin** & **Collapsible Folder Tree** (optional toggle, lazy-loaded).

### 1.4 Split-Pane Focus Clarity
- Each split pane MUST have its own independent tab strip (or clear pane header), independent scroll state, and independent I/O loading indicator.
- **Active vs. Inactive Pane**: The focused pane's selection uses the full Accent highlight; the unfocused pane's selection MUST visibly dim to a neutral muted tint so the user NEVER accidentally deletes or renames files in the wrong pane.

### 1.5 Status Bar (`height: 28px`, NEVER omitted)
- **Left**: Total item count (`1,248 items`), Selected count & exact total size (`3 selected · 42.8 MB`), and active filter badge if filtered.
- **Center**: Compact inline progress pill for background copy/move/index jobs (click to expand the non-modal Transfer Queue drawer).
- **Right**: Free disk space on current volume (`184.2 GB free`), current directory view-density quick toggle, and thumbnail zoom slider (when in Grid/Gallery view).

---

## 2. Native Material, Surfaces & Elevation

### 2.1 Windows 11 Native Backdrop
- **Main Window**: Enable native **Mica Alt** (`DWMSBT_TABBEDWINDOW` via `DwmSetWindowAttribute`) with native rounded corners (`DWMWCP_ROUND`) and automatic Light/Dark mode sync (`DWMWA_USE_IMMERSIVE_DARK_MODE`).
- **Floating Overlays** (Context Menus, Command Palette, Toast Capsules, Transfer Drawer): Use subtle translucent Acrylic/surface backdrop with a crisp `1px` inner hairline border and soft elevation shadow.
- **Zero Legacy Dialogs**: NEVER use Win32 `MessageBox` for rename conflicts, locked-file diagnostics, or copy errors. Use non-blocking bottom-center Toast capsules or clean in-window modal sheets.

### 2.2 Depth Hierarchy (No Heavy Grid Lines)
Separate regions using **subtle surface luminance steps + 1px hairline borders**, NEVER thick opaque borders:
- `surface.backdrop` — Window Mica base (Titlebar + Sidebar).
- `surface.canvas` — Main file list card (slightly elevated, rounded top-left corner `8px` meeting the sidebar and toolbar).
- `surface.elevated` — Popovers, context menus, command palette, preview drawer.
- `surface.hover` / `surface.selected` / `surface.selected_unfocused` — Distinct interactive states.

---

## 3. Design Tokens (Semantic Only — Zero Hardcoded Colors)

All UI code MUST read from `ui-tokens` (`ThemeTokens`). Hardcoding `#RRGGBB` or arbitrary pixel values in rendering code is forbidden.

### 3.1 Color Tokens (Reference Defaults)

| Semantic Token | Dark Theme (Default) | Light Theme | Usage |
| :--- | :--- | :--- | :--- |
| `surface.canvas` | `rgba(28, 28, 30, 0.72)` | `rgba(255, 255, 255, 0.78)` | Main file list background over Mica |
| `surface.elevated` | `#252528` | `#FFFFFF` | Menus, command palette, tooltips |
| `surface.hover` | `rgba(255, 255, 255, 0.06)` | `rgba(0, 0, 0, 0.04)` | Row / button hover |
| `surface.selected` | `rgba(96, 165, 250, 0.22)` | `rgba(37, 99, 235, 0.14)` | Focused pane selection fill |
| `surface.selected_unfocused` | `rgba(255, 255, 255, 0.09)` | `rgba(0, 0, 0, 0.07)` | Inactive split-pane selection fill |
| `border.subtle` | `rgba(255, 255, 255, 0.08)` | `rgba(0, 0, 0, 0.08)` | Pane hairlines, input outlines |
| `border.strong` | `rgba(255, 255, 255, 0.16)` | `rgba(0, 0, 0, 0.16)` | Focused input, active tab |
| `text.primary` | `#F3F4F6` | `#111827` | Filenames, primary labels |
| `text.secondary` | `#9CA3AF` | `#4B5563` | File size, modified date, metadata |
| `text.muted` | `#6B7280` | `#9CA3AF` | Disabled nav buttons, offline drives |
| `accent.primary` | `#60A5FA` (or OS Accent) | `#2563EB` (or OS Accent) | Active focus ring, primary CTA |
| `status.success` | `#34D399` | `#059669` | Synced badge, completed transfer |
| `status.warning` | `#FBBF24` | `#D97706` | Disk >85%, locked file warning |
| `status.danger` | `#F87171` | `#DC2626` | Permanent delete, error state |

### 3.2 Spacing, Radii & Density Presets (Strict 4px Grid)
- **Spacing Scale**: `2`, `4`, `8`, `12`, `16`, `24` (px at 100% DPI).
- **Corner Radii**:
  - `radius.xs = 4px` (badges, tags, inline rename box)
  - `radius.sm = 6px` (file list rows, toolbar icon buttons, sidebar items)
  - `radius.md = 8px` (main canvas inset, menus, dialogs, thumbnails)
  - `radius.pill = 999px` (Git branch badges, status pills, filter chips)
- **User-Selectable Row Density** (Details View):
  - `Compact` (Power user): Row height `26px`, icon `16px`, font `12.5px`.
  - `Default` (Balanced): Row height `32px`, icon `18px`, font `13px`.
  - `Comfortable` (Touch / HiDPI): Row height `38px`, icon `20px`, font `14px`.

---

## 4. Typography & Crisp Rendering (CJK + Latin)

- **Font Stack (Windows)**: `Segoe UI Variable Text` (fallback: `Microsoft YaHei UI` / `Segoe UI Emoji`), Monospace: `Cascadia Mono` / `Consolas`.
- **Tabular Figures (`tnum`) — MANDATORY**: File size (`14.2 MB`), modified timestamps (`2026-12-17 13:01`), and item counts MUST enable OpenType tabular numerals (`DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES`) so columns align vertically like a precision instrument.
- **DirectWrite on Transparent/Mica Surfaces**: NEVER enable RGB ClearType on alpha-composited Mica layers (causes color fringing). Use high-quality grayscale antialiasing (`D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE`) with strict pixel snapping across 100% / 125% / 150% / 200% DPI.
- **Truncation**: Long filenames MUST truncate cleanly with middle or end ellipsis while keeping the file extension visible (e.g., `quarterly_financial_re...2026.pdf`).

---

## 5. Iconography & Media Grid Aesthetics

- **UI Chrome Icons**: Unified crisp vector icons (`1.5px` stroke, Fluent / Lucide style) for all navigation, toolbar, and sidebar controls.
- **File Type Icons**: Built-in crisp modern SVG icon pack for common formats (folders, code, archives, media, PDF, Office) with async fallback to OS `IThumbnailProvider` / `SHGetFileInfo`—never stretch blurry 16px legacy icons.
- **Media & Gallery Auto-Mode**:
  - In Grid/Gallery view, thumbnails render inside `radius.md (8px)` containers with aspect-ratio preservation and a smooth `120ms` fade-in once decoded.
  - Optional "Borderless Media Mode" hides filenames under thumbnails until hover/selection for photo/design folders.

---

## 6. Motion & Micro-Interaction Rules

- Driven by **DirectComposition** at native display refresh rate (60Hz / 120Hz / 144Hz), with **0% idle GPU usage** (event-driven dirty-rect invalidation).
- **Timings**:
  - Hover / focus state transition: `80ms ease-out`
  - Thumbnail fade-in: `120ms ease-out`
  - Preview / Transfer drawer slide: `160ms cubic-bezier(0.2, 0.8, 0.2, 1)`
  - Smooth inertial wheel/trackpad scrolling.
- **Accessibility**: Automatically disable non-essential transitions when Windows `SPI_GETCLIENTAREAANIMATION` (Reduce Motion) is turned off.

---

## 7. Anti-Ugly Enforcement: `ui-gallery` Visual Verification Gate

Text rules alone do not stop AI from misaligning buttons or clipping CJK text. The workspace MUST include a lightweight `ui-gallery` binary that renders deterministic offscreen PNG snapshots of:
1. Main window (Dark & Light) at `100%` and `150%` DPI—verifying **Back / Forward / Up / Refresh**, Breadcrumb, Sidebar, File List, and Status Bar are all present and aligned.
2. Dual-pane split view showing active vs. dimmed inactive selection.
3. Long CJK + Latin + Emoji filenames with `tnum` aligned Size/Date columns.
4. Context menu (flattened, no two-layer Win11 nesting) + inline rename box with IME caret.
5. Media Grid view + bottom floating Transfer Queue capsule.

**Gate Rule**: Any PR modifying layout, tokens, or rendering MUST run `cargo run -p ui-gallery -- --out target/ui-snapshots/` and verify zero clipping, overlap, or contrast regressions before completion.