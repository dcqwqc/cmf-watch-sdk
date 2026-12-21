# UI style: native components, the Storage look

How every app screen looks and how to build it. The owner's rule: **almost always native components**. Native
means stock LVGL objects through `cmf_wp2_app::lv` and `cmf_wp2_app::stock` (stock fonts, the stock round scroll bar
with the crown, the stock colours), not pixels drawn on a `cmf-wp2-ui` `Surface`.

This applies to app screens (`sdk/examples`, the apps repo) and to screens of our own firmware (the loader's Apps
menu and sheet, the stub's cards). References, in this order:

1. The Storage app in the apps repo (github.com/fmctools/apps, `apps/storage`): `src/ui.rs` (helpers `start`,
   `block`, `label`, `shape`, `icon`, `navigation`, `row`, `note`), `src/main.rs` (fonts, screen stack, events),
   `shots/*.png` (what it looks like). That repo's `docs/ui-style.md` is this document for app authors.
2. The loader's long-press sheet: `fw/wp2-loader/src/menu.rs`, fn `confirm` (the sheet) and fn `glyph` (44 px
   glyphs). Loader code with raw stock calls: in an app take its numbers, not its code.
3. `docs/app-guide.md`, section 5a "LVGL apps" and its table "Stock components: SDK and ui-gallery".

## 1. Native or canvas

- **LVGL with `stock` is the default** for lists, settings, menus, counters, forms, timers, read-outs, detail
  screens, confirmations: anything made of rows, text and buttons.
- **Canvas (`cmf-wp2-ui`) only when the screen is a drawing**: a game board, a sketch pad, a map, a dial or
  animation redrawn every frame. Text there is `cmf_wp2_ui::font` (AGENTS.md).
- An app is one or the other: the first LVGL `submit` hides the framebuffer (`app-guide.md`, "LVGL or
  `cmf-wp2-ui`?"). A game's menus are then drawn on the canvas too.
- `vibration-lab` (the apps repo's `make new` template) is a canvas app. For an LVGL app use the Storage pattern
  below (copy the helpers from Storage's `src/ui.rs`; they are private to that crate).
- The simulator has no LVGL. Verify with host tests and the emulator (section 8).

## 2. Fonts and the screen root

Fonts, in a batch of their own before the first screen (`apps/storage/src/main.rs`, `run`):

```rust
stock::font(b)?;                 // slot 0: font32M, the system font (stock::FONT)
b.font(1, StockFont::F24M)?;     // slot 1: secondary lines, notes
// optional: b.font(2, StockFont::F48M)? (a big number), b.font(3, StockFont::F36M)?
b.submit(lv)?;
```

Four slots at most. Set a label's font with `b.style(o, Prop::TextFont, 0, slot)`. No other fonts, no LVGL default.

Each screen is one root from `stock::page` (`apps/storage/src/ui.rs`, `start`):

```rust
stock::theme(b)?;                                   // labels: font32M, white
let (root, bar) = stock::page(b)?;                  // full screen, jx_scroll_bar, crown = knob
b.style(root, Prop::PadLeft, 0, 24)?;               // rows 418 wide at x 24
b.style(root, Prop::PadRight, 0, 24)?;
b.style(root, Prop::PadRow, 0, 10)?;                // 10-12 px between rows
b.style(root, Prop::PadBottom, 0, (466 - LAST_ROW_H) / 2)?; // the last row scrolls up to the middle
b.flex(root, Flow::Column, FlexAlign::Start, FlexAlign::Start, FlexAlign::Start)?;
```

- One scrollable object per screen: the root. Rows, glyphs and labels clear `Flag::Scrollable`, so a drag on them
  scrolls the root.
- `stock::page` puts the first child at y 56 (`stock::TITLE_Y`): clear of the status bar (top ~30 px).
- Going deeper: hide the old root and bar with `Flag::Hidden`, build the new one; going back, `del` the new root
  (its bar goes with it), unhide the old ones and give the crown back with `b.knob(root)` (Storage `Screen::visible`,
  `main.rs` back handling).
- Long lists come in chunks with "More" / "Previous" rows (Storage pages files by 12): 192 LVGL objects per app.

## 3. Header

| Screen | Header |
|---|---|
| App's home | `stock::title(b, root, "Name")`: font32M, `stock::ACCENT`, centred (Storage home) |
| Sub-page | the same label in `stock::WHITE` (Storage `heading(.., accent: false)`) |
| Detail or action sheet for one thing | 96 px icon centred at y 36, title font32M white centred at y 140, one grey font24M line centred at y 184; rows from y 228 (loader `confirm`) |

The 96 px icon: a bitmap from `bitmaps/*.png` (`Batch::image` + `Batch::set_image`, `docs/bitmap-assets.md`)
or a letter circle: a 96×96 `Class::Obj`, `stock::LETTER_BG`, radius 48, the initial in font32M white centred.
Another installed app's icon: `Batch::installed_app_icon(obj, slot, IconSize::Native)` (Storage, Apps page).

## 4. Rows

One row = one pill, tapped as a whole. Values:

| Part | Value |
|---|---|
| Size | 418 wide; 112 high (104-128); radius = height / 2 |
| Background | `stock::ROW_BG` (0x2966; an emulator capture reads it as ~#1A1C1F); pressed `b.style(o, Prop::BgColor, stock::PRESSED, stock::ROW_PRESSED)` |
| Glyph | 44×44 at x 34, vertically centred: y = (h - 44) / 2 |
| Title | font 0 (font32M), `stock::WHITE`, x 98 (96-98), `LongMode::Dot`, width 418 - x - 40 |
| Second line | font 1 (font24M), secondary grey, same x, 4 px under the title; the two lines centred as a block |
| Row without glyph | text at x 40 |
| Gap | `PadRow` 10-12 |

Measured layouts to copy:

- Loader sheet row (`confirm`): 418×112, glyph at (34, 34), text at x 98, font32M title over a font24M state. This
  is the default for new screens.
- Storage navigation row (`navigation`): 418×128, glyph at (34, 42), text at x 96, larger type (F36M title in slot 3,
  F32M value). Storage uses it for every row that opens a page; match it only when extending Storage-like lists.
- Storage partition row (`row`, actions 128-174): 104 high, radius 52, no glyph, transparent until pressed, title
  font 0 at (40, 10), line font 1 at (40, 59): a lighter list where a pill per item would be heavy.

Build (Storage `block` + `navigation`): a `Class::Obj` with zero padding and border, `BgOpa` 255, `Flag::Clickable`
added, `Flag::Scrollable` cleared, `b.events(o, &[Ev::Clicked])`; its children clear `Flag::Clickable` and
`Flag::Scrollable` so the press goes to the row. A tap arrives as `Event { kind: LV, x: row handle, y: 7 }`; keep a
table of (handle, action) as Storage's `Screen::bind` / `Screen::action` do.

States and kinds:

- **Neutral state**: the second line in grey says what the row is or what a tap does ("Add to the cards",
  "Use as the watch face", "239.20 KiB").
- **On / active**: the same line in `stock::ACCENT` and says the state ("On the cards", "Is the watch face").
  Don't add switches or checkmarks to a row for this.
- **Destructive** (delete, reset): title and glyph in `stock::ACCENT` (the stock red-orange) on the normal
  `ROW_BG`; never a red-filled pill. Second line says what goes ("The app and its data").
- **Cancel / Back**: a plain pill without glyph, 418×88, title font32M white centred; the last row. Storage's
  older Back/Refresh is a narrower 280×72 pill; new screens use the full-width one.
- **One primary action** may be an accent-filled pill (Storage's Refresh). At most one per screen.
- **Read-only facts**: no pill; a transparent block, title font 0 white at (40, 10), value font 1 grey at (40, 55)
  (Storage `row` with action 0).
- **Explanations**: wrapped font 1 grey text at x 40, 338 wide, no background (Storage `note`).

Secondary grey: `stock::GREY` (0x8C92, #8E9196) is the SDK's and the loader's; Storage defines
`SECONDARY = 0x8C51` (#8E8B8E, sampled on the Watch 3 Pro). Either; don't add a third grey.

## 5. Glyphs

44 px pictograms built of rounded shapes, filled, in the stock Settings style. No icon font, no outlines.

- A shape is a `Class::Obj` with zero padding and border, `BgColor`, `BgOpa` 255, `Radius`, `Flag::Clickable` and
  `Flag::Scrollable` cleared (Storage `shape`). A disc is a square shape with radius = side / 2.
- Colours: `stock::WHITE` for the body, the grey for a second part, `stock::ROW_BG` to cut holes (a shape in the row
  colour on top), `stock::ACCENT` for one small detail, or for the whole glyph on a destructive row.
- No `BorderWidth`: on a rounded object it stops the emulator. A ring is a disc with a `ROW_BG` disc inside.
- Copy before drawing new ones. Storage `icon`: Apps (3×3 dots), Face (watch), Folder, Document, Chip, Drive,
  Usage. Loader `glyph`: Widget (two tiles), Page (screen and face edge), Face, Delete (bin).
- Each shape is one of the 192 objects. Keep a glyph to ~2-9 shapes, and `submit` after each row with its glyph (as
  Storage's `icon` and `navigation` do) so no batch passes 2048 B.
- A glyph shapes can't draw: a 44×44 bitmap from `bitmaps/*.png` (Storage `Icon::Music`, `bitmaps/recordings.png`).

## 6. Text

- English, sentence case, short: "Watch faces", "Add to the cards", "Refresh did not finish".
- Titles fit one row line (~16 characters at font32M in a glyph row); longer names get `LongMode::Dot`, and the full
  name goes in a note on the detail screen (Storage does this over 16).
- A number with its unit and a space: "9.20 MiB". Row text has no final period; notes are full sentences.
- The watch font has ASCII and Cyrillic only.

## 7. The round screen

- Content stays inside the 466 px circle: rows at x 24-442, nothing in the top ~30 px.
- The root scrolls with the crown and the stock round bar; nothing else on the screen scrolls or takes the knob
  (a roller takes the crown when created: `knob` it back, `app-guide.md`, "Rules that cost time").
- Bottom padding = (466 - last row height) / 2, so the last row can reach the middle of the screen.

## 8. Verify

- **Host test of every screen builder**: run each page's build against the loader's checker and track live objects
  (Storage `src/ui_tests.rs`: `wp2_core::lvcmd::validate` per submit, `assert!(peak <= 192)`).
- **Emulator** (README.md, "In the emulator or on a watch"; harness: `docs/app-guide.md`, "Emulator
  e2e"): open the app, screenshot the top, scroll, screenshot again. Input lines: crown one detent down `r -80`,
  up `r 80`; tap `t 1 X Y` then `t 0 X Y`; crown press `c 1` / `c 0`. `emu.frame()` returns the panel.
- **Mask to the circle before judging edges.** After partial redraws the emulator leaves stale pixels outside the
  circle; they are not your app. Black out everything farther than 233 px from (233, 233), e.g.:

  ```python
  from PIL import Image, ImageDraw
  im = Image.open("shot.png").convert("RGB")
  m = Image.new("L", im.size, 0); ImageDraw.Draw(m).ellipse((0, 0, 465, 465), fill=255)
  Image.composite(im, Image.new("RGB", im.size), m).save("shot-masked.png")
  ```

- Compare with Storage's `shots/*.png` and `runs/sheet/` (the loader sheet): same row widths, radii, fonts, greys.
- The panel capture is darker than the watch (white reads ~160): compare hues, not absolute values.
