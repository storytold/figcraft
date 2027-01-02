# Attribution

Every asset bundled in this repository (images, icons, fonts, data files) is listed here with its
author, source and licence. `cargo xtask assets` fails if a file under `assets/`, `docs/brand/` or
`docs/images/` is missing from this list.

FigCraft's user-interface icons are drawn in code (`crates/ui-egui/src/icons.rs`): original work,
MIT OR Apache-2.0. The optional libraries below are for use in documents.

## Assets in this repository

| Path | Author | Source | Licence | Notes |
|---|---|---|---|---|
| `crates/format/src/sketch/style_tests.rs`, `crates/format/src/sketch/hue.rs`, `crates/format/src/sketch/fixture.rs` and `crates/engine/src/sketch_import_tests.rs` (`bitmap_hue_*` fixtures only, #4267) | FigCraft contributors | Synthetic Sketch JSON, PNG, GIF, AVIF and HEIF files generated in memory. The AV1 (32×32, 64×64 and 640×480) and HEVC (32×32) tracks use two solid YUV frames from craft-video and craft-heif respectively, muxed by craft-media. FigCraft's generated Display P3 profile with an extended UTF-16 description. | MIT OR Apache-2.0 | Includes 8-bit and 16-bit samples, damaged PNGs, a linear-light PNG, primary AVIF and HEIF images with and without a timed track, and two-cell AVIF grids with shared or distinct tiles. No external files or application captures. |
| `assets/app-icon/` (all files: `figcraft.svg`, `figcraft-small.svg`, `figcraft-*.png`, `figcraft.ico`, `hicolor/`) | The project owner (engraving-style drawing, vectorised) | Original work, see [`assets/app-icon/README.md`](assets/app-icon/README.md); derived files rendered by `cargo xtask icon` | MIT OR Apache-2.0, [`assets/app-icon/LICENSE.txt`](assets/app-icon/LICENSE.txt) | FigCraft app icon (chameleon) |
| `docs/brand/artcraft-logo.svg`, `docs/brand/artcraft-logo.png`, `docs/brand/artcraft-logo-white.svg`, `docs/brand/artcraft-logo-white.png`, `docs/brand/artcraft-mark.svg`, `docs/brand/artcraft-mark.png`, `docs/brand/artcraft-mark-black.svg`, `docs/brand/artcraft-mark-black.png` | ArtCraft Team | ArtCraft brand kit | ArtCraft brand terms (`docs/brand/LICENSE-brand.txt`), not open source | Trademarks; unmodified use within FigCraft only |
| `docs/images/` (all screenshots and exports: `shot-*.png`, `art-*.png`) | FigCraft contributors | Screenshots of FigCraft showing synthetic demo documents made in FigCraft, and PNG exports of those documents by FigCraft's renderer | MIT OR Apache-2.0 | No third-party artwork |
| `assets/libraries/` (`ui-kit.json`, `ui-kit.figcraft`) | FigCraft contributors | Original work: the built-in UI kit library, made in FigCraft by running the command script `ui-kit.json` with `figcraft-cli run` (see [`assets/libraries/README.md`](assets/libraries/README.md)); invented copy, shapes and colours, no images, no embedded fonts, no third-party kit | MIT OR Apache-2.0 | Text names Inter (OFL, from craft-fonts or the system); the font itself is not embedded |
| `examples/*.figcraft` | FigCraft contributors | Synthetic demo documents built through FigCraft's command API; invented copy, shapes and vectors drawn from scratch, no images or embedded fonts | MIT OR Apache-2.0 | Text uses Inter (OFL, from craft-fonts or the system); no third-party artwork |

## Translations

| Language | Catalog | Notes |
|---|---|---|
| Japanese (`ja`) | `crates/ui-egui/locales/ja.toml` | Machine-drafted, then completed with AI assistance; native-speaker review still pending; stays a draft until a maintainer approves it. Written clean-room from the English catalog's meaning. |
| Polish (`pl`) | `crates/ui-egui/locales/pl.toml` | 51 motion, video export and playback entries by @wojko6 with OpenAI ChatGPT; AI-assisted, clean-room from the English source; reviewed by the contributor, a native Polish speaker, for these additions ([#4344](https://github.com/storytold/figcraft/pull/4344)). The 1,271 supplemental UI entries ([#4359](https://github.com/storytold/figcraft/pull/4359)) were AI-assisted and based on FigCraft's English source; the original 1,275-entry batch was reviewed by @wojko6, a native Polish speaker, while subsequent context-sensitive corrections have not received a separate native-speaker review. The 18 shortcut and presentation corrections ([#4355](https://github.com/storytold/figcraft/pull/4355)) are AI-assisted original wording from FigCraft's English catalog and call sites by @wojko6 (no other product’s localisation consulted), reviewed by the contributor as a native Polish speaker; maintainer approval pending. |
| Persian (`fa`) | `crates/ui-egui/locales/fa.toml` | Machine-drafted with AI assistance from FigCraft's English catalog and engine command labels; written clean-room, no proprietary localisation consulted; native-speaker review and maintainer approval pending. |

## Icon libraries downloaded on request

| Path | Author | Source | Licence | Notes |
|---|---|---|---|---|
| `FigCraft/Icons/hugeicons/` (app data) | Hugeicons | [Hugeicons Free, Stroke Rounded](https://github.com/hugeicons/hugeicons/tree/main/packages/core-free-icons), [@hugeicons/core-free-icons 4.5.0](https://registry.npmjs.org/@hugeicons/core-free-icons/-/core-free-icons-4.5.0.tgz) | MIT, copyright (c) 2025 Hugeicons, full text in `NOTICE` | On request, FigCraft verifies the archive, converts the icon data to SVG and keeps `LICENSE.md` as `LICENSE` beside the icons. No icons are bundled. |
| `FigCraft/Icons/tabler/` (app data) | Paweł Kuna | [Tabler Icons](https://github.com/tabler/tabler-icons), [@tabler/icons 3.62.0](https://registry.npmjs.org/@tabler/icons/-/icons-3.62.0.tgz) | MIT, full text in `NOTICE` | On request, FigCraft verifies the archive, stores the SVGs with their licence and substitutes the chosen colour for `currentColor` when reading an icon. |
| `FigCraft/Icons/lucide/` (app data) | Lucide Icons and Contributors, Cole Bemis | [Lucide](https://github.com/lucide-icons/lucide), [lucide-static 1.96.0](https://registry.npmjs.org/lucide-static/-/lucide-static-1.96.0.tgz) | ISC, MIT, full text in `NOTICE` | On request, FigCraft verifies the archive, stores the SVGs with their licence and substitutes the chosen colour for `currentColor` when reading an icon. |
| `crates/engine/src/icons_tests.rs` (pack mapping test) | FigCraft contributors | The existing synthetic `SQUARE` packed by `tgz` under invented file names | MIT OR Apache-2.0 | No third-party geometry |
| `crates/engine/src/icons_tests.rs` (`MARK`) | FigCraft contributors | Original synthetic path and circle in the package's data format, packed by `tgz` in the test | MIT OR Apache-2.0 | No third-party geometry |

## Fonts (build input, not in this repository)

Release builds embed fonts from the optional craft-fonts build input
([storytold/craft-fonts](https://github.com/storytold/craft-fonts), `CRAFT_FONTS_DIR`). Its own
`ATTRIBUTION.md` and licence files are authoritative; the packages ship each font's licence.

| Family | Licence | Upstream |
|---|---|---|
| Figtree (the interface font) | SIL Open Font License 1.1 | https://github.com/erikdkennedy/figtree |
| Inter | SIL Open Font License 1.1 | https://github.com/rsms/inter |
| Archivo | SIL Open Font License 1.1 | [Google Fonts / Archivo](https://github.com/google/fonts/tree/6c70c829f09ea345d3590406693220ea35c6553f/ofl/archivo) |
| Roboto, Montserrat, Lato, Open Sans, Poppins, Nunito Sans, Merriweather, Playfair Display, Carlito, Caladea | SIL Open Font License 1.1 | Google Fonts / upstream repositories (see craft-fonts) |
| Liberation Sans, Serif, Mono | SIL Open Font License 1.1 | https://github.com/liberationfonts |
| BIZ UDPGothic, BIZ UDMincho, Shippori Mincho, Noto Sans Arabic, Noto Sans Georgian | SIL Open Font License 1.1 | Google Fonts (see craft-fonts) |
| Noto Sans Thai, Lao, Hebrew, Devanagari, Bengali, Gurmukhi, Gujarati, Oriya, Tamil, Telugu, Kannada, Malayalam (script fallbacks) | SIL Open Font License 1.1 | Google Fonts / notofonts (see craft-fonts) |

The central catalog also contains Adobe-authored Source Sans 3 and Source Serif 4.
FigCraft filters both families from every build in accordance with its asset policy.

egui's default fonts (compiled into the `egui`/`epaint` crates) keep their own licences (OFL / Apache-2.0 / Ubuntu Font Licence); see those crates.

## FreeBSD package dependencies (not bundled)

The FreeBSD `.pkg` declares these system packages as dependencies in
[`packaging/freebsd/runtime-deps`](packaging/freebsd/runtime-deps). `pkg` installs them from the
FreeBSD package repository; no file of theirs is in this repository or in the package. Licences
are as the FreeBSD ports declare them.

| Package | Licence | FreeBSD port | Use |
|---|---|---|---|
| `fontconfig` | MIT | `x11-fonts/fontconfig` | System font lookup (fontique) |
| `libX11`, `libXcursor`, `libXi` | MIT | `x11/libX11`, `x11/libXcursor`, `x11/libXi` | X11 windowing and input (winit) |
| `libxkbcommon` | MIT | `x11/libxkbcommon` | Keyboard layouts (winit) |
| `wayland` | MIT | `graphics/wayland` | Wayland windowing (winit) |
| `vulkan-loader` | Apache-2.0 | `graphics/vulkan-loader` | Vulkan rendering (wgpu) |
| `libglvnd` | MIT AND Apache-2.0 | `graphics/libglvnd` | `libEGL.so.1` and `libGL.so.1` for the OpenGL fallback |
| `mesa-libs`, `mesa-dri` | MIT | `graphics/mesa-libs`, `graphics/mesa-dri` | EGL implementation and GPU drivers |

## egui dependency font icons

| Asset | Author | Source | Licence | Use |
|---|---|---|---|---|
| `epaint_default_fonts::EGUI_ICONS`, `epaint_default_fonts::EMOJI_ICON` (dependency font inputs) | John Slegers | [egui 6d518fc7](https://github.com/storytold/egui/tree/6d518fc799681571963842f95b55a6b68431b15a/crates/epaint_default_fonts/fonts), [emoji-icon-font](https://github.com/jslegers/emoji-icon-font) | MIT (Copyright (c) 2014 John Slegers; full upstream text in `NOTICE`) | egui-icons.ttf is the five-glyph subset, included by default_fonts independently of monochrome_emoji_fonts; emoji-icon-font.ttf is the full monochrome fallback. Dependency assets unmodified here; no font file copied into this repository. |

## Arabic interface catalog

| Path | Contributor | Source | Licence | Review |
|---|---|---|---|---|
| `crates/ui-egui/locales/ar.toml` | @hussain-hz with OpenAI Codex (AI-assisted) | Original Arabic wording from FigCraft's English catalog and engine command labels; no proprietary localisation consulted | MIT OR Apache-2.0 | Draft; native-speaker review and maintainer approval pending |

## Code adapted from other projects

| Path | Author | Source | Licence | Notes |
|---|---|---|---|---|
| `crates/collab-net/src/portmap.rs`, `crates/collab-net/src/portmap/search.rs`, `crates/collab-net/src/portmap/text.rs` | @Jeremy8776 | Adapted from `veil-portmap`, the author's own code in the Veil project, which maps UDP ports for calls; changed here to map one TCP port for a private session | MIT OR Apache-2.0, offered here by its author under FigCraft's licence | The author owns the original and contributed this adaptation; no third-party code |
