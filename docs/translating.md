# Translating FigCraft

FigCraft's interface strings live in one TOML catalog per language in
[`crates/ui-egui/locales/`](../crates/ui-egui/locales). The build bakes every catalog into the
binary (desktop and web); nothing is read at run time. Preferences ▸ General ▸ Language picks the language
and the interface switches at once. System takes the first of the OS's preferred languages that has
a catalog (the browser's language on the web; on Windows only the first preferred language counts,
since that list also holds the languages added for a keyboard, and a first language without a
catalog reads English): a regional tag reads its language's catalog (`fr-CA` → `fr`), a language
with only a regional catalog reads that one (`pt-PT` → `pt-BR`), and Latin American and US Spanish
(`es-MX`, `es-AR`, `es-CO`, `es-US`, `es-419`…) read `es-419`.
Chinese (`zh`, `zh-CN`, `zh-SG`, `zh-Hans`) reads `zh-Hans`; Traditional Chinese (`zh-Hant`,
`zh-TW`, `zh-HK`, `zh-MO`) reads `zh-Hant`, and an explicit `Hans` (`zh-Hans-TW`) still reads
Simplified.
`pref.language {language}` does the same from the CLI, MCP and the control channel.

The catalogs: English (`en`, the source), and Spanish (`es`, with the Latin American overlay
`es-419`), French (`fr`), German (`de`), Dutch (`nl`), Brazilian Portuguese (`pt-BR`), Korean
(`ko`), Simplified Chinese (`zh-Hans`), Traditional Chinese (`zh-Hant`), Czech
(`cs`), Indonesian (`id`), Finnish
(`fi`), Bengali (`bn`), Italian (`it`), Vietnamese (`vi`), Thai (`th`), Bosnian (`bs`) and Hindi (`hi`), machine-drafted and waiting for native speakers' review. Japanese (`ja`, 日本語) was
machine-drafted, then completed with AI assistance (native-speaker review still pending), and stays a
draft until a maintainer changes its status. Polish (`pl`,
Polski) was reviewed and approved by Lucas (@lukasz-sklad). Georgian (`ka`) was written with AI
assistance and reviewed by a native speaker, and stays a draft until a maintainer changes its status.
Russian (`ru`, Русский) was reviewed and approved by VanTan; its catalog keeps Frame and
Smart animate as familiar tool names and uses « » quotes. Turkish (`tr`) was machine-drafted and
reviewed by a native speaker, and Swedish (`sv`) translates every UI string, command label and menu wording.
Tamil (`ta`, தமிழ்) was machine-drafted and reviewed by a native speaker, and stays a draft until a
maintainer changes its status. Persian (`fa`, فارسی) is a machine draft written with AI assistance
from the English catalog; native-speaker review is pending, and it stays a draft until a maintainer
changes its status.

## The catalogs

- **`en.toml`** lists every key. A key is the English text as the code writes it, so the code stays
  readable: `tr("Fill")`, `trf("Delete {name}?", &[("name", &name)])`, `trn("{n} layers", count, &[])`.
  Values equal their keys except plurals, which give both forms:
  `"{n} layers" = { one = "{n} layer", other = "{n} layers" }`.
- **`es.toml`** and other languages translate the same keys under `[ui]`, plus command labels by
  command id under `[commands]` (the Actions palette, the shortcuts panel and the menus) and, under
  `[menu]`, the few menu items the main menu words differently from the command (the Select matching
  submenu's "Fill" for "Select same fill"). Command ids, the CLI, MCP and control-channel output stay
  English.
- **`[engine]`** translates the engine's refusals that the app shows as toasts (a board command on
  a design file, prototyping or Developer Mode on a board, an edit of a library copy, a view-only or
  comment-only live file, a file being published, an earlier version on the canvas) by stable key:
  `"live.viewOnly" = "…"`. The keys and their English text are `MESSAGES` in
  `crates/engine/src/error.rs`; `en.toml` has no `[engine]` table, since English comes from the
  engine. The toast wraps the reason in the `[ui]` strings
  ``"command `{command}` is not available right now: {why}"`` and, for a step of a batch,
  `"step {step}: {why}"`. A key a catalog lacks reads the engine's English; the CLI, MCP and the
  control channel (`lastError` and the notifications in `ui.inspect` too) always read English.
- `[meta] name` is the language's own name (the picker shows it untranslated); `[meta] status` marks
  a draft (the Preferences window says so).
- A **regional overlay** (`es-419.toml`: a code with a region whose language has a catalog) lists
  only the entries worded differently there; everything else reads the language's catalog, then
  English. The check fails on an overlay entry that reads as in the catalog under it.

A key a catalog lacks shows its English text, so a partial catalog is safe to ship.

Typography follows each language: French puts a no-break space (`\u00A0` in the TOML) before
`:` `;` `?` `!`, inside « » and before `%`; German uses „ “ and formal address (Sie); Brazilian
Portuguese uses Brazilian words (arquivo, salvar, tela, você), not European ones. Latin American
Spanish overrides Spain's wording where it differs (agregar, presionar, configuración for settings,
Enter for the key, control for a gamepad, resorte) and keeps Spanish's tú. Japanese is
concise, without です/ます endings, with full-width （）「」：、。 where Japanese UI text has them;
Korean labels end without 합니다 (instructions in -세요). Simplified Chinese is concise, with
full-width （）：，、。“” in Chinese text and a space between Chinese and Latin words or numbers.
Traditional Chinese (Taiwan) is concise too, with full-width （）：，、「」 and a space between
Chinese and Latin words or numbers, and Taiwan design terms (畫布, 圖層, 框架, 元件, 原型, 約束,
填色, 邊框, 效果, 匯出, 版本; Auto Layout stays English).
None of the three has plural forms. Turkish uses bare imperatives for buttons and menu items
(Kaydet, Sil) and the polite -in/-ın for instructions (seçin, tıklayın), puts the percent sign before
the number (%50) and keeps a noun singular after a count, so its plural entries give only `other`.
Czech uses formal address, „ “ quotes and no space before `:`. Use consistent design terms (rámec,
komponenta, instance, varianta, automatické rozvržení, omezení, výplň, tah, efekt, prototyp,
proměnná, styl). Indonesian uses bare imperatives for buttons and menu items (Simpan, Hapus), the
formal Anda (never kamu), keeps established design terms in English (frame, layer, component,
instance, auto layout, plugin, file) and keeps a noun unchanged after a count, so its plural entries
give only `other`. Georgian has no letter case (never write Mtavruli for capitals), uses verbal nouns
for commands (გვერდის დამატება) and keeps a noun singular after a numeral, so counts read
"შრე: {n}" and its plural entries give the same text for `one` and `other`. Vietnamese uses concise
imperatives for buttons and menu items (Lưu, Xóa) and keeps a noun unchanged after a count, so its
plural entries give only `other`. Thai is concise, with bare imperatives for buttons and
menu items (บันทึก, ลบ), no ครับ/ค่ะ endings, no spaces between Thai words (a space only separates
clauses, and Thai from Latin words or numbers), and design terms transliterated as Thai designers say
them (เฟรม, เลเยอร์, คอมโพเนนต์, อินสแตนซ์, ออโต้เลย์เอาต์). It has no plural forms: plural entries give
only `other`, and dates read `{day} {month} {year}` with Thai month abbreviations. Bosnian is
written in Latin script with ijekavian forms and Bosnian words (historija, hiljada, sačuvati,
sedmica), uses bare imperatives for buttons and menu items (Sačuvaj, Izbriši) and the formal Vi for
instructions (Odaberite, Kliknite), „ “ quotes, and consistent design terms (okvir, sloj,
komponenta, instanca, varijanta, automatski raspored, ograničenja, ispuna, obrub, efekat, varijabla,
stil, način for a variable mode, dodatak for a plugin). Tamil uses modern written Tamil, bare
imperatives for buttons and menu items (சேமி, நீக்கு), the polite -கவும் for instructions
(தேர்ந்தெடுக்கவும்), Western digits, and design terms in Tamil script as Tamil designers say them
(ஃப்ரேம், லேயர், காம்போனென்ட், இன்ஸ்டன்ஸ், ஆட்டோ லேஅவுட்) while everyday words are translated
(கோப்பு, பக்கம், நிறம், ஏற்றுமதி). A case ending follows a placeholder after a space (`{name} கோப்பை`).
Hindi uses standard Hindi in Devanagari, the polite -एँ/-ें imperative for buttons and menu items
(सहेजें, हटाएँ, बनाएँ), Western digits, the danda (।) to end a sentence, and design terms in
Devanagari as Indian designers say them (फ़्रेम, लेयर, कंपोनेंट, इंस्टेंस, वेरिएंट, वेरिएबल, ऑटो लेआउट,
प्रोटोटाइप, प्लगइन) while everyday words are translated (फ़ाइल, पेज, रंग, छवि, सहेजें). A postposition
follows a placeholder after a space (`{name} को`, `{file} में`), and dates read `{day} {month} {year}`.

CJK and Thai text need their own fonts, which egui and Inter lack: the desktop app adds an installed
one when something on screen needs it, so layer and page names in those scripts show whatever the
UI language (see `crates/ui-egui/src/cjk.rs`). The web build has no system fonts,
so Japanese, Korean and Chinese appear there only in a build with craft-fonts and
`FIGCRAFT_EMBED_CJK=1` (Noto Sans CJK SC, +16 MB); otherwise they are left out of the picker, and
Traditional Chinese is left out unless that build has a Noto Sans CJK TC face. A
Chinese UI puts its Chinese face first so Han takes Simplified Chinese shapes, and a Traditional
Chinese UI puts an installed Noto Sans CJK TC first, then the system's Taiwan faces (Microsoft
JhengHei, PingFang TC, Heiti TC), so Han takes Traditional shapes. No font is added to this
repository.

Web builds with craft-fonts embed Noto Sans Arabic Regular by default for Persian and Arabic
documents, and the picker offers Arabic without extra build flags (#1902). Required web builds
reject a catalog without that face (`crates/text/build.rs`). Web faces are compressed losslessly
at build time and restored once at runtime to preserve the WASM size budget. Additional script
faces (Noto Sans Hebrew, Thai, Devanagari) join a web build with
`FIGCRAFT_EMBED_SCRIPTS=Hebr,Thai,Deva` (one tag per script wanted, as the manifest lists them).
Georgian is drawn in craft-fonts' Noto Sans Georgian, one of the built-in faces in
`theme::install_fonts`, or else in an installed font on the desktop. Required web builds also
require Noto Sans Georgian Regular. A new CJK or other non-Latin language needs its script in
`cjk::language`, or a built-in craft-fonts face.

## Arabic draft

`ar.toml` adds العربية as a draft: 1,857 UI entries, 620 command labels and 31 menu
wordings (2,508 entries, measured 2026-10-28). Contributed by @hussain-hz with OpenAI Codex;
not yet reviewed by a native speaker. Existing language catalogs are unchanged.

The catalog uses Modern Standard Arabic, logical Unicode order, Western digits, and Arabic
punctuation. Product names, command ids, keyboard glyphs and `{placeholders}` are preserved.
English plural entries give only `other`, with count-neutral wording such as `عدد الطبقات: {n}`.
This is deliberate: the current plural `Forms` have no zero/two fields. It is not an implementation
of Arabic's six CLDR categories; wording remains valid for 0, 1, 2 and larger integer counts.

Arabic text uses the existing bidi/shaping and Arabic system-font fallback on desktop. Web builds
with craft-fonts include Noto Sans Arabic by default and offer Arabic. This fallback makes Persian
and Arabic text readable; matching Iran Sans exactly still requires that installed font. In a
browser that supports local font access, choose “Use fonts installed on this computer…” in the
Design panel's font menu and grant the browser's permission. No font is added to this repository.
The window mirrors (the panels swap sides), and so do the Design panel's rows and the layers; the
Assets panel, Dev Mode, the toolbar and the tab bar keep their left-to-right order. Native review
and representative in-app checks remain required.

## Persian draft

`fa.toml` adds فارسی as a draft: 3,248 UI entries, 835 command labels and 35 menu wordings
(4,118 entries, counted 2026-12-29), covering every key in `en.toml` and every command id.
Written clean-room from the English catalog and command labels with AI assistance; not yet
reviewed by a native speaker, and no proprietary localisation tables or other product's Persian
interface were consulted.

The catalog uses Iranian Persian in the UI register: bare imperatives for buttons, menu items and
command labels (ذخیره، حذف، باز کردن), polite second person plural for instructions (انتخاب کنید),
Persian punctuation («»، ؛ ؟), proper ZWNJ (نیم‌فاصله) in compounds, and Western digits (0–9) with
a dot decimal separator; product names, command ids, keyboard glyphs and `{placeholders}` are
preserved. Persian counts 0 and 1 as singular (CLDR's `one`: `i = 0 or n = 1`), so plural entries
carry `one` and `other`, and decimals with an integer part of 0 take `one` (`plural` and
`decimal_plural` in `crates/ui-egui/src/i18n.rs`).

Persian is written right to left: `writes_right_to_left` already listed `fa`, so selecting فارسی
mirrors the window and the panels as Arabic does. Documents and the UI draw Persian in the same
Arabic-script fallback (installed system faces on desktop; web builds with craft-fonts embed Noto
Sans Arabic by default), and `cjk::shows` offers `fa` on the web only with that face. Native
review, a pass over the panels for overflow and representative in-app checks remain open.

## Tamil draft

`ta.toml` adds தமிழ் as a draft: 2,012 UI entries, 630 command labels and 31 menu wordings
(2,673 entries, measured 2026-11-09), covering every English key. Drafted with AI assistance against a
fixed style guide and glossary, then reviewed by a native speaker (#2159).

The desktop UI draws Tamil in an installed face (Tamil Sangam MN, Nirmala UI or Noto Sans Tamil,
#2018); no font is added to this repository. The web picker leaves Tamil out until craft-fonts has
Noto Sans Tamil. Tamil runs longer than English: the left rail's Variables label and the frame type
dropdown cut it off.

## Hindi draft

`hi.toml` adds हिन्दी as a machine draft: 2,467 UI entries, 731 command labels and 34 menu wordings
(3,232 entries, measured 2026-12-07), covering every English key. It waits for a native speaker's
review. Hindi takes the `one` form for 0 and 1.

The desktop UI draws Hindi in an installed Devanagari face (Nirmala UI, Kohinoor Devanagari, Noto
Sans Devanagari or Lohit, #2014); no font is added to this repository. The web picker offers Hindi
only when the build embeds Noto Sans Devanagari (`FIGCRAFT_EMBED_SCRIPTS=Deva`).

## Traditional Chinese (Taiwan) draft

`zh-Hant.toml` adds 繁體中文（台灣） as a draft: 1,975 UI entries, 641 command labels and 31 menu
wordings (2,647 entries, measured 2026-11-03). It was translated clean-room from the English source
in `en.toml`; the Simplified Chinese catalog was not used as a source. It covers every English key,
so the completeness test keeps it that way.

Taiwan design terms: 畫布 (canvas), 圖層 (layer), 框架 (frame), 元件 (component), 原型 (prototype),
Auto Layout (kept in English), 約束 (constraints), 填色 (fill), 邊框 (stroke), 效果 (effects),
匯出 (export) and 版本 (version). Actions use concise Taiwan verbs (儲存, 刪除, 建立副本), and
quotes are 「」. Placeholders, command ids, keyboard glyphs and product names stay as in English.

Traditional Chinese has no plural forms, so plural entries give the same text for `one` and
`other`; `plural` never picks `one` for `zh-Hant`. The desktop UI adds an installed Noto Sans CJK
TC first, then Microsoft JhengHei, PingFang TC, Heiti TC and the other Taiwan faces; no font is
bundled. The web picker leaves Traditional Chinese out unless the build embeds a Noto Sans CJK TC
face, as it does for the other CJK catalogs. Native review remains open (draft), as do the in-app
checks of long labels in the right panel.

## Adding a language

1. Copy `crates/ui-egui/locales/es.toml` to `<code>.toml` (a BCP 47 code: `fr`, `pt-BR`, `ja`) and
   set `[meta] name` and `status = "draft — needs native review"`.
2. Translate every value; keep the keys. Keep `{placeholders}` exactly, "…" where English has it,
   brand names and keyboard glyphs. English labels of commands: `figcraft-cli commands --all`.
3. Plurals: give `one` only if the language has a singular form (Japanese, Korean, Chinese and
   Vietnamese give only `other`). `other` is required; `one`, `few` and `many` are optional. `trn` picks `one` for
   1 (also 0 in French, Brazilian Portuguese and Hindi). Russian uses `one` for 1, 21, 31… except 11;
   `few` for 2–4, 22–24… except 12–14; and `many` for the other integers, including 0. Keep `{n}`
   in all Russian forms. Add new rules to `plural` in
   [`crates/ui-egui/src/i18n.rs`](../crates/ui-egui/src/i18n.rs). A missing form reads `other`;
   a missing key uses the fallback catalog's own plural rule. Czech uses `one` for 1, `few` for
   2–4 and `other` for 0 and 5+ (e.g. `{n} vrstva`, `{n} vrstvy`, `{n} vrstev`). Keep `{n}` in all
   three forms. Czech's CLDR `many` applies only to decimals (`trn_decimal`, "1,5 sekundy"); give
   it where a string takes a decimal count, else decimals read `other`. Decimal counts
   (`trn_decimal`) follow CLDR's rule for numbers with a fraction: Bosnian picks by the fraction
   digits (1,1 `one`, 1,2 `few`, 1,5 `other`), French and Brazilian Portuguese take `one` below 2,
   Hindi, Bengali, Hebrew and Persian `one` below 1, Russian, Polish and the rest `other`.
   Persian uses `one` for 0 and 1 (CLDR's `i = 0 or n = 1`), like French and Hindi.
   Polish uses `one` for 1 only, `few` like Russian (2–4, 22–24… except 12–14) and `many` for
   the other integers, including 0 and 21 (e.g. `{n} warstwa`, `{n} warstwy`, `{n} warstw`).
   Bosnian uses `one` for 1, 21, 31… except 11, `few` for 2–4, 22–24… except 12–14, and `other`
   for the rest, including 0 (e.g. `{n} sloj`, `{n} sloja`, `{n} slojeva`); since `one` covers 21,
   keep `{n}` in every form.
4. A string added later shows English in every language until someone translates it; a missing
   translation never fails a check or a build. `cargo xtask i18n-report` lists what each language
   lacks (UI strings, command labels, menu wordings), and `cargo xtask ci` prints the same list.
5. Run the check and look at the panels in the app (longer words must fit the right panel):

       cargo test -p figcraft-ui-egui i18n

   Dropdowns, the right panel's two-column labels and the home cards cut a label that doesn't fit
   with "…" and show it in full on hover; elsewhere, look for clipped or wrapped text.

The check fails on keys the code uses that `en.toml` lacks (it prints the lines to paste), keys no
code uses, unknown command ids and placeholders that don't match English. Machine-drafted catalogs
stay marked as drafts until a native speaker has reviewed them; a reviewed catalog stays a draft
until a maintainer approves it (its `status` says which).

## Adding strings in code

Wrap every string a user sees or a screen reader hears: `tr` for plain text, `trf` for `{named}`
placeholders, `trn` for counts, `trn_decimal` for decimal counts ("1.5 seconds"), `tr_noop` for literals in `const` tables that are looked up later
with `tr(label)`. The key must be a string literal as the first argument (the check reads the
source). Don't wrap ids, command ids, JSON, log messages, file extensions or document content. Then
add the key to `en.toml`; translations may follow later.

Labels from the engine and document crates (tool names, blend modes, easing curves…) are looked up
at display with `tr(x.label())`; they are listed in `dynamic_labels` in `i18n_tests.rs`.

The importers' fixed notes (the string literals passed to `warn` in `crates/format/src/fig` and
`crates/format/src/rest`) are keys too: the import report shows them in the UI language, so a new
note goes into `en.toml`. Notes built with `format!` show in English.
