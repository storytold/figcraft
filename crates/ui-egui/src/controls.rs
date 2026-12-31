//! Craft controls for FigCraft's dense inspector rows, menus and floating panels.
//! FigCraft supplies the bounds, theme and session actions. Craft renders each
//! control and handles keyboard, pointer and accessibility input.
pub(crate) mod palette;
use craft_ui::buttons::Button;

#[cfg(not(target_arch = "wasm32"))]
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props, Show};
use craft_ui::display::{Elide, Text};
use craft_ui::fonts::FontRef;
use craft_ui::primitives::DocRun;
use egui::{Color32, Response, TextStyle, TextWrapMode, Ui, Vec2, Widget, WidgetText};
pub trait EditorUi {
    #[cfg(not(target_arch = "wasm32"))]
    fn check(&mut self, on: &mut bool, text: impl Into<WidgetText>) -> Response;
    fn link_action(&mut self, text: impl Into<WidgetText>) -> Response;
    fn caption(&mut self, text: impl Into<WidgetText>) -> Response;
    fn caption_with_sense(&mut self, text: impl Into<WidgetText>, sense: egui::Sense) -> Response;
    fn action(&mut self, text: impl Into<WidgetText>) -> Response;
    fn compact_action(&mut self, text: impl Into<WidgetText>) -> Response;
    fn choice(&mut self, selected: bool, text: impl Into<WidgetText>) -> Response;
    fn choose<V: PartialEq>(&mut self, current: &mut V, value: V, text: impl Into<WidgetText>) -> Response;
    fn rule(&mut self) -> Response;
    fn web_link(&mut self, text: impl Into<WidgetText>, url: impl Into<String>) -> Response;
}
impl EditorUi for Ui {
    #[cfg(not(target_arch = "wasm32"))]
    fn check(&mut self, on: &mut bool, text: impl Into<WidgetText>) -> Response {
        let was = *on;
        let label = text.into().text().to_owned();
        let check = Checkbox::new(Bind::bound(on));
        let mut response = if label.is_empty() {
            let (id, rect) = self.allocate_space(egui::vec2(self.spacing().icon_width, self.spacing().interact_size.y));
            check.id(id).show_at(self, rect).response
        } else {
            // Let Craft show and claim the label so the box and its text form one hit target
            // with hover and press feedback over the whole width.
            let mut response = check.label(label).show(self).response;
            if response.interact_rect.is_positive() {
                response.rect = response.rect.union(response.interact_rect);
            }
            response
        };
        if was != *on {
            response.mark_changed();
        }
        response
    }
    fn link_action(&mut self, text: impl Into<WidgetText>) -> Response {
        match text.into() {
            WidgetText::Text(text) => craft_ui::buttons::Link::new(text.to_string()).show(self).response,
            formatted => self.add(egui::Link::new(formatted)),
        }
    }

    fn caption(&mut self, text: impl Into<WidgetText>) -> Response {
        caption(self, None, text.into(), self.wrap_mode(), None, None)
    }

    fn caption_with_sense(&mut self, text: impl Into<WidgetText>, sense: egui::Sense) -> Response {
        caption(self, None, text.into(), self.wrap_mode(), Some(sense), None)
    }

    fn action(&mut self, text: impl Into<WidgetText>) -> Response {
        self.add(Action::new(text))
    }

    fn compact_action(&mut self, text: impl Into<WidgetText>) -> Response {
        self.add(Action::new(text).small().frame(false))
    }

    fn choice(&mut self, selected: bool, text: impl Into<WidgetText>) -> Response {
        self.add(Action::choice(selected, text))
    }

    fn choose<V: PartialEq>(&mut self, current: &mut V, value: V, text: impl Into<WidgetText>) -> Response {
        let mut response = self.choice(*current == value, text);
        if response.clicked() && *current != value {
            *current = value;
            response.mark_changed();
        }
        response
    }

    fn web_link(&mut self, text: impl Into<WidgetText>, url: impl Into<String>) -> Response {
        // egui::Hyperlink underlines on hover and keyboard focus until Craft Link supports it.
        self.add(egui::Hyperlink::from_label_and_url(text, url.into()))
    }
    fn rule(&mut self) -> Response {
        let horizontal = self.layout().is_horizontal();
        let room = if self.is_sizing_pass() { Vec2::ZERO } else { self.available_size_before_wrap() };
        let size = if horizontal { egui::vec2(6., room.y) } else { egui::vec2(room.x, 6.) };
        let (id, rect) = self.allocate_space(size);
        if self.is_rect_visible(rect) {
            use craft_ui::primitives::{Rule, RuleKind};
            // The divider token also colours disabled buttons and slider handles. Give only
            // this rule the panel border colour and let Craft snap it to the display grid.
            let env = craft_ui::runtime::env::Env::of(self);
            let mut look = craft_ui::style::StyleCx::of_env(self.ctx(), &env).rule(RuleKind::Divider);
            look.color = crate::theme::Tokens::get(self.ctx()).border;
            let (from, to) = if horizontal { (rect.center_top(), rect.center_bottom()) } else { (rect.left_center(), rect.right_center()) };
            self.painter().extend(Rule::shapes(&look, from, to, self.ctx().pixels_per_point()));
        }
        self.interact(rect, id, egui::Sense::hover())
    }
}

/// Resolve existing typography roles, including font overrides and coloured
/// document runs, without flattening data and prose to the same face.
pub struct Caption {
    text: WidgetText,
    id: Option<egui::Id>,
    wrap_mode: Option<TextWrapMode>,
    selectable: Option<bool>,
}
impl Caption {
    pub fn new(text: impl Into<WidgetText>) -> Self {
        Self { text: text.into(), id: None, wrap_mode: None, selectable: None }
    }
    pub fn id(mut self, id: egui::Id) -> Self {
        self.id = Some(id);
        self
    }
    pub fn truncate(mut self) -> Self {
        self.wrap_mode = Some(TextWrapMode::Truncate);
        self
    }
    pub fn extend(mut self) -> Self {
        self.wrap_mode = Some(TextWrapMode::Extend);
        self
    }
    pub fn wrap(mut self) -> Self {
        self.wrap_mode = Some(TextWrapMode::Wrap);
        self
    }
    pub fn selectable(mut self, selectable: bool) -> Self {
        self.selectable = Some(selectable);
        self
    }
}
impl Widget for Caption {
    fn ui(self, ui: &mut Ui) -> Response {
        caption(ui, self.id, self.text, self.wrap_mode.unwrap_or_else(|| ui.wrap_mode()), None, self.selectable)
    }
}

const CAPTION_SIZE_CACHE_LIMIT: usize = 4096;

struct CaptionSizeCache {
    revision: egui::epaint::text::FontCacheRevision,
    ppp: u32,
    sizes: std::collections::HashMap<(u64, usize, u32), Vec2>,
    #[cfg(test)]
    clones: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl CaptionSizeCache {
    fn new(revision: egui::epaint::text::FontCacheRevision, ppp: u32) -> Self {
        Self {
            revision,
            ppp,
            sizes: std::collections::HashMap::new(),
            #[cfg(test)]
            clones: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }
}

impl Clone for CaptionSizeCache {
    fn clone(&self) -> Self {
        #[cfg(test)]
        self.clones.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self {
            revision: self.revision.clone(),
            ppp: self.ppp,
            sizes: self.sizes.clone(),
            #[cfg(test)]
            clones: std::sync::Arc::clone(&self.clones),
        }
    }
}

enum PreparedCaption {
    Plain(String),
    Job(egui::text::LayoutJob),
    Galley(std::sync::Arc<egui::Galley>),
}

impl PreparedCaption {
    fn as_str(&self) -> &str {
        match self {
            Self::Plain(text) => text.as_str(),
            Self::Job(job) => job.text.as_str(),
            Self::Galley(galley) => galley.text(),
        }
    }
}

fn caption_alignment(ui: &Ui) -> (egui::Align, bool) {
    (ui.layout().horizontal_placement(), ui.layout().horizontal_justify())
}

fn prepare_caption(ui: &Ui, text: WidgetText, mode: TextWrapMode, room: f32) -> PreparedCaption {
    let (halign, justify) = caption_alignment(ui);
    match text {
        WidgetText::Text(text) => PreparedCaption::Plain(text),
        WidgetText::RichText(rich) => {
            let mut job = egui::text::LayoutJob::default();
            std::sync::Arc::unwrap_or_clone(rich).append_to(&mut job, ui.style(), TextStyle::Body.into(), ui.text_valign());
            job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(mode, room);
            job.halign = halign;
            job.justify = justify;
            job.language = job.language.or_else(|| ui.language());
            PreparedCaption::Job(job)
        }
        WidgetText::LayoutJob(job) => {
            let mut job = std::sync::Arc::unwrap_or_clone(job);
            job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(mode, room);
            if job.halign == egui::Align::LEFT {
                job.halign = halign;
            }
            job.justify |= justify;
            job.language = job.language.or_else(|| ui.language());
            PreparedCaption::Job(job)
        }
        WidgetText::Galley(galley) => PreparedCaption::Galley(galley),
    }
}

fn caption_cache_key(ui: &Ui, prepared: &PreparedCaption, mode: TextWrapMode, room: f32) -> Option<(u64, usize, u32)> {
    use std::hash::{Hash as _, Hasher as _};
    if matches!(prepared, PreparedCaption::Galley(_)) {
        return None;
    }
    let wrap_bits = if mode == TextWrapMode::Extend { 0 } else { room.to_bits() };
    let (halign, justify) = caption_alignment(ui);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&mode).hash(&mut h);
    wrap_bits.hash(&mut h);
    ui.style().spacing.extra_text_line_spacing.to_bits().hash(&mut h);
    ui.language().hash(&mut h);
    std::mem::discriminant(&halign).hash(&mut h);
    justify.hash(&mut h);
    match prepared {
        PreparedCaption::Plain(text) => {
            0u8.hash(&mut h);
            text.hash(&mut h);
            let font_id = egui::FontSelection::default().resolve_with_fallback(ui.style(), TextStyle::Body.into());
            font_id.family.hash(&mut h);
            font_id.size.to_bits().hash(&mut h);
        }
        PreparedCaption::Job(job) => {
            1u8.hash(&mut h);
            job.text.hash(&mut h);
            std::mem::discriminant(&job.halign).hash(&mut h);
            job.justify.hash(&mut h);
            job.first_row_min_height.to_bits().hash(&mut h);
            std::mem::discriminant(&job.direction).hash(&mut h);
            job.language.hash(&mut h);
            for section in &job.sections {
                section.byte_range.start.0.hash(&mut h);
                section.byte_range.end.0.hash(&mut h);
                section.leading_space.to_bits().hash(&mut h);
                section.format.font_id.family.hash(&mut h);
                section.format.font_id.size.to_bits().hash(&mut h);
                section.format.italics.hash(&mut h);
                section.format.extra_letter_spacing.to_bits().hash(&mut h);
                section.format.line_height.map(f32::to_bits).hash(&mut h);
            }
        }
        PreparedCaption::Galley(_) => return None,
    }
    Some((h.finish(), prepared.as_str().len(), wrap_bits))
}

#[cfg(test)]
std::thread_local! {
    static CAPTION_SHAPE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_caption_shape_count() -> usize {
    CAPTION_SHAPE_COUNT.with(|c| c.replace(0))
}

/// Lay out a caption job using Craft's whole-point line heights and default baseline alignment so
/// idle, hovered, selected and clickable captions share one identical vertical layout at all scales.
fn layout_caption_job(ui: &Ui, mut job: egui::text::LayoutJob) -> std::sync::Arc<egui::Galley> {
    #[cfg(test)]
    CAPTION_SHAPE_COUNT.with(|c| c.set(c.get() + 1));
    let default_valign = egui::text::TextFormat::default().valign;
    ui.ctx().fonts_mut(|fonts| {
        for section in &mut job.sections {
            section.format.valign = default_valign;
            if section.format.line_height.is_none() {
                section.format.line_height = Some(fonts.row_height(&section.format.font_id).ceil());
            }
        }
        fonts.layout_job(job)
    })
}

fn shape_prepared_caption(ui: &Ui, prepared: PreparedCaption, mode: TextWrapMode, room: f32) -> std::sync::Arc<egui::Galley> {
    let (halign, justify) = caption_alignment(ui);
    match prepared {
        PreparedCaption::Plain(text) => {
            let mut job = egui::text::LayoutJob::default();
            let font_id = egui::FontSelection::default().resolve_with_fallback(ui.style(), TextStyle::Body.into());
            job.append(&text, 0.0, egui::text::TextFormat::simple(font_id, Color32::PLACEHOLDER));
            job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(mode, room);
            job.halign = halign;
            job.justify = justify;
            job.language = ui.language();
            layout_caption_job(ui, job)
        }
        PreparedCaption::Job(job) => layout_caption_job(ui, job),
        PreparedCaption::Galley(galley) => galley,
    }
}

fn lookup_caption_size(ctx: &egui::Context, key: (u64, usize, u32)) -> Option<Vec2> {
    let revision = ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used());
    let ppp = ctx.pixels_per_point().to_bits();
    let id = egui::Id::unique("figcraft.controls.caption_sizes");
    ctx.data_mut(|d| {
        let cache = d.get_temp_mut_or_insert_with(id, || CaptionSizeCache::new(revision.clone(), ppp));
        if cache.revision == revision && cache.ppp == ppp { cache.sizes.get(&key).copied() } else { None }
    })
}

fn store_caption_size(ctx: &egui::Context, key: (u64, usize, u32), size: Vec2) {
    let revision = ctx.fonts_mut(|fonts| fonts.cache_revision_and_mark_used());
    let ppp = ctx.pixels_per_point().to_bits();
    let id = egui::Id::unique("figcraft.controls.caption_sizes");
    ctx.data_mut(|d| {
        let cache = d.get_temp_mut_or_insert_with(id, || CaptionSizeCache::new(revision.clone(), ppp));
        if cache.revision != revision || cache.ppp != ppp {
            cache.revision = revision;
            cache.ppp = ppp;
            cache.sizes.clear();
        } else if cache.sizes.len() >= CAPTION_SIZE_CACHE_LIMIT {
            cache.sizes.clear();
        }
        cache.sizes.insert(key, size);
    });
}

/// Align wrapped rows to the right edge in an RTL interface so hovered/selected captions match Craft's `DocText`.
fn align_galley_for_rtl(ui: &Ui, mut galley: std::sync::Arc<egui::Galley>, rtl: bool) -> std::sync::Arc<egui::Galley> {
    if !rtl || galley.rows.len() <= 1 || galley.job.halign != egui::Align::LEFT {
        return galley;
    }
    let width = galley.rect.width();
    if galley.rows.iter().all(|row| row.size.x >= width) {
        return galley;
    }
    let ppp = ui.ctx().pixels_per_point();
    let g = std::sync::Arc::make_mut(&mut galley);
    for row in &mut g.rows {
        let free = (width - row.size.x).max(0.0);
        row.pos.x = (free * ppp).round() / ppp;
    }
    galley
}

fn galley_anchor(rect: egui::Rect, halign: egui::Align) -> egui::Pos2 {
    match halign {
        egui::Align::LEFT => rect.left_top(),
        egui::Align::Center => rect.center_top(),
        egui::Align::RIGHT => rect.right_top(),
    }
}

fn caption(
    ui: &mut Ui,
    explicit_id: Option<egui::Id>,
    text: WidgetText,
    mode: TextWrapMode,
    sense: Option<egui::Sense>,
    selectable: Option<bool>,
) -> Response {
    let room = ui.available_width();
    let prepared = prepare_caption(ui, text, mode, room);
    let cache_key = caption_cache_key(ui, &prepared, mode, room);
    let cached_size = cache_key.and_then(|key| lookup_caption_size(ui.ctx(), key));
    let (id, rect, galley) = if let Some(size) = cached_size {
        let (auto_id, rect) = ui.allocate_space(size);
        let id = explicit_id.unwrap_or(auto_id);
        let rect = ui.layout().align_size_within_rect(size, rect);
        if !ui.is_rect_visible(rect) {
            let offscreen_sense = sense.unwrap_or(egui::Sense::hover());
            let response = ui.interact(rect, id, offscreen_sense);
            if !offscreen_sense.senses_click() {
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), prepared.as_str()));
            }
            return response;
        }
        (id, rect, shape_prepared_caption(ui, prepared, mode, room))
    } else {
        let galley = shape_prepared_caption(ui, prepared, mode, room);
        let size = galley.size();
        if let Some(key) = cache_key {
            store_caption_size(ui.ctx(), key, size);
        }
        let (auto_id, rect) = ui.allocate_space(size);
        let id = explicit_id.unwrap_or(auto_id);
        let rect = ui.layout().align_size_within_rect(size, rect);
        // A long library update can be scrolled entirely outside the review.
        // Keep its extent for the scrollbar without submitting hidden text or running a second layout.
        if !ui.is_rect_visible(rect) {
            // A field can still reference this caption by ID after the caption scrolls out of view.
            let offscreen_sense = sense.unwrap_or(egui::Sense::hover());
            let response = ui.interact(rect, id, offscreen_sense);
            if !offscreen_sense.senses_click() {
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text()));
            }
            return response;
        }
        (id, rect, galley)
    };
    let rtl = craft_ui::runtime::env::Env::of(ui).view().text_direction() == craft_i18n::Direction::Rtl;
    // Register interactive captions once with the caller's sense so egui never drops keyboard focus
    // between a passive label registration and a click-target registration.
    if let Some(sense) = sense.filter(|s| s.senses_click() || s.senses_drag() || s.is_focusable()) {
        let mut response = ui.interact(rect, id, sense);
        let painted = align_galley_for_rtl(ui, galley, rtl);
        let at = galley_anchor(rect, painted.job.halign);
        let elided = painted.elided;
        ui.painter().galley(at, painted.clone(), ui.visuals().text_color());
        if elided {
            response = response.on_hover_text(painted.text());
        }
        if response.has_focus() {
            let t = crate::theme::Tokens::get(ui.ctx());
            ui.painter().rect_stroke(
                response.rect.expand(1.0),
                egui::CornerRadius::same(3),
                egui::Stroke::new(2.0, t.focus),
                egui::StrokeKind::Outside,
            );
            crate::a11y::own_focus(&response);
        }
        return response;
    }
    let selectable = selectable.unwrap_or_else(|| ui.style().interaction.selectable_labels);
    let custom_halign = galley.rows.len() > 1 && (galley.job.halign != egui::Align::LEFT || galley.job.justify);
    // Craft's display spans are passive and start-aligned. Joining a selection across multiple
    // captions needs the host's single selection and exact shaped runs. Keep the same text ranges
    // available for the accessibility client as well, and preserve non-start alignment (centered,
    // right-aligned, or justified wrapped captions) identically at rest and while hovered.
    if selectable {
        use egui::text_selection::LabelSelectionState;
        let sense = if ui.input(|i| i.has_touch_screen()) { egui::Sense::click() } else { egui::Sense::click_and_drag() };
        // Preserve touch scrolling and keep ordinary captions out of the Tab order.
        let sense = if ui.memory(|m| m.options.screen_reader) { sense } else { sense - egui::Sense::FOCUSABLE };
        let mut selection = ui.interact(rect, id, sense);
        selection.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text()));
        if selection.hovered()
            || selection.is_pointer_button_down_on()
            || ui.ctx().has_accesskit_node(id)
            || ui.ctx().with_plugin::<LabelSelectionState, _>(|state| state.has_selection()).unwrap_or(false)
        {
            if galley.elided {
                selection = selection.on_hover_text(galley.text());
            }
            let painted = align_galley_for_rtl(ui, galley, rtl);
            let at = galley_anchor(rect, painted.job.halign);
            LabelSelectionState::label_text_selection(ui, &selection, at, painted, ui.visuals().text_color(), egui::Stroke::NONE);
            return selection;
        }
        if custom_halign {
            if galley.elided {
                selection = selection.on_hover_text(galley.text());
            }
            let painted = align_galley_for_rtl(ui, galley, rtl);
            let at = galley_anchor(rect, painted.job.halign);
            ui.painter().galley(at, painted, ui.visuals().text_color());
            return selection;
        }
    } else if custom_halign {
        let mut response = ui.interact(rect, id, egui::Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text()));
        if galley.elided {
            response = response.on_hover_text(galley.text());
        }
        let painted = align_galley_for_rtl(ui, galley, rtl);
        let at = galley_anchor(rect, painted.job.halign);
        ui.painter().galley(at, painted, ui.visuals().text_color());
        return response;
    }
    let runs: Vec<_> = galley
        .job
        .sections
        .iter()
        .map(|section| {
            let f = &section.format;
            let face = match &f.font_id.family {
                egui::FontFamily::Monospace => FontRef::monospace(),
                egui::FontFamily::Proportional => FontRef::proportional(),
                egui::FontFamily::Name(name) => FontRef::named(name),
            };
            let ink = if f.color == Color32::PLACEHOLDER { ui.visuals().text_color() } else { f.color };
            let mut span = DocRun::new(&galley.job.text[section.byte_range.start.0..section.byte_range.end.0], face, f.font_id.size, ink.into());
            span.italic = f.italics;
            span.underline = !f.underline.is_empty();
            span.strikethrough = !f.strikethrough.is_empty();
            span
        })
        .collect();
    let how = if mode == TextWrapMode::Truncate { Elide::End } else { Elide::Off };
    // Craft clips text to its own rectangle. Allow for ink beyond the advance width and descenders
    // below the line box, while keeping the original layout and the same line breaks.
    let (ink, laid) = (galley.mesh_bounds, galley.rect);
    let past = (ink.max.x - laid.max.x).max(laid.min.x - ink.min.x).max(0.5);
    let width = match mode {
        TextWrapMode::Truncate => rect.width(),
        _ if galley.rows.len() > 1 => {
            let wider = (rect.width() + past).max(rect.width());
            if wider <= room || breaks_hold(ui, &galley, wider) { wider } else { room.max(rect.width()) }
        }
        _ => rect.width() + past,
    };
    let height = rect.height().max(galley.size().y).max(ink.max.y - laid.min.y);
    let shown = Vec2::new(width, if galley.rows.len() > 1 { height } else { height + 1.0 });
    let shown =
        if rtl { egui::Rect::from_min_size(egui::pos2(rect.max.x - width, rect.min.y), shown) } else { egui::Rect::from_min_size(rect.min, shown) };
    let mut response = Text::spans(&runs).id(id).elide(how).show_at(ui, shown);
    // Keep the original hit target and the original space in the row.
    response.rect = rect;
    response.interact_rect = rect.intersect(ui.clip_rect());
    if selectable {
        ui.ctx().accesskit_node_builder(response.id, |node| node.clear_label());
    }
    response
}

/// Whether egui breaks `galley`'s text into the same rows at `width` as in the room it was laid out in.
fn breaks_hold(ui: &Ui, galley: &egui::Galley, width: f32) -> bool {
    let mut job = (*galley.job).clone();
    job.wrap.max_width = width;
    let wider = ui.ctx().fonts_mut(|fonts| fonts.layout_job(job));
    wider.rows.len() == galley.rows.len()
        && wider.rows.iter().zip(&galley.rows).all(|(a, b)| a.char_count_including_newline() == b.char_count_including_newline())
}

pub struct Action {
    label: WidgetText,
    id: Option<egui::Id>,
    selected: Option<bool>,
    minimum: Vec2,
    small: bool,
    frame: bool,
    wrap_mode: Option<TextWrapMode>,
}

impl Action {
    pub fn new(label: impl Into<WidgetText>) -> Self {
        Self { label: label.into(), id: None, selected: None, minimum: Vec2::ZERO, small: false, frame: true, wrap_mode: None }
    }
    pub fn choice(selected: bool, label: impl Into<WidgetText>) -> Self {
        Self { selected: Some(selected), ..Self::new(label) }
    }
    pub fn id(mut self, id: egui::Id) -> Self {
        self.id = Some(id);
        self
    }
    pub fn frame(mut self, frame: bool) -> Self {
        self.frame = frame;
        self
    }
    pub fn min_size(mut self, size: Vec2) -> Self {
        self.minimum = size;
        self
    }
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }
    pub fn truncate(mut self) -> Self {
        self.wrap_mode = Some(TextWrapMode::Truncate);
        self
    }
}

impl Widget for Action {
    fn ui(self, ui: &mut Ui) -> Response {
        let in_menu = egui::containers::menu::is_in_menu(ui);
        let menu = in_menu && !ui.layout().is_horizontal();
        let mut pad = ui.spacing().button_padding;
        if self.small {
            pad.y = 0.;
        }
        // Shape the label once for both sizing and painting so Craft never lays out the same text a second time.
        let label = self.label.text().to_owned();
        let face = if self.small { TextStyle::Small } else { TextStyle::Button };
        let styled = if !ui.is_enabled() { self.label.color(ui.visuals().weak_text_color()) } else { self.label };
        let wrap = self.wrap_mode.unwrap_or_else(|| if menu && ui.style().wrap_mode.is_none() { TextWrapMode::Extend } else { ui.wrap_mode() });
        let max_text_w = match wrap {
            TextWrapMode::Extend => f32::INFINITY,
            TextWrapMode::Wrap | TextWrapMode::Truncate => {
                let extra = if menu { 2. * ui.spacing().item_spacing.x } else { 0. };
                (ui.available_width() - 2. * pad.x - extra).max(0.0)
            }
        };
        let text = styled.into_galley(ui, Some(wrap), max_text_w, face);
        let elided = text.elided;
        let mut size = text.size() + 2. * pad;
        if !self.small {
            size.y = size.y.max(ui.spacing().interact_size.y);
        }
        if menu {
            size.x += 2. * ui.spacing().item_spacing.x;
        }
        if wrap == TextWrapMode::Truncate {
            size.x = size.x.min(ui.available_width());
        }
        let (auto_id, rect) = ui.allocate_space(size.max(self.minimum));
        let id = self.id.unwrap_or(auto_id);
        if let Some(selected) = self.selected {
            let mut button = Button::new(label.clone()).tight().id(id).selected(selected).variant(craft_theme::Variant::GHOST).painted("");
            if selected {
                let fill = crate::theme::over(ui.visuals().selection.bg_fill, ui.visuals().panel_fill);
                button = button.tint(craft_theme::Rgba(fill.to_srgba_unmultiplied()));
            }
            let mut response = button.show_at(ui, rect).response;
            if ui.is_rect_visible(rect) {
                let start = rect.center() - text.size() * 0.5;
                ui.painter().with_clip_rect(rect).galley(start, text, ui.style().interact(&response).text_color());
            }
            if elided {
                response = response.on_hover_text(&label);
            }
            response
        } else {
            let mut button = Button::new(label.clone()).tight().id(id).painted("");
            if !self.frame || menu {
                button = button.variant(craft_theme::Variant::GHOST);
            }
            if self.small {
                button = button.size(craft_theme::ControlSize::Sm);
            }
            let mut response = button.show_at(ui, rect).response;
            if ui.is_rect_visible(rect) {
                let start = if menu {
                    let rtl = craft_ui::runtime::env::Env::of(ui).view().text_direction() == craft_i18n::Direction::Rtl;
                    let x = if rtl { rect.right() - pad.x - text.size().x } else { rect.left() + pad.x };
                    egui::pos2(x, rect.center().y - text.size().y * 0.5)
                } else {
                    rect.center() - text.size() * 0.5
                };
                ui.painter().with_clip_rect(rect).galley(start, text, ui.style().interact(&response).text_color());
            }
            if elided {
                response = response.on_hover_text(&label);
            }
            response
        }
    }
}

/// The least width of a framed number field in board and dialog rows; longer values widen the slot.
const NUMBER_MIN_WIDTH: f32 = 46.0;

fn number_slot<T: egui::emath::Numeric>(ui: &mut Ui, value: T, precision: Option<usize>) -> (egui::Id, egui::Rect) {
    let decimals = match precision {
        Some(places) => places..=places,
        None if T::INTEGRAL => 0..=0,
        None => 0..=2,
    };
    let env = craft_ui::runtime::env::Env::of(ui);
    let text = env.units().number(value.to_f64(), decimals);
    let face = ui.style().drag_value_text_style.resolve(ui.style());
    let text_w = ui.painter().layout_no_wrap(text, face, Color32::PLACEHOLDER).size().x.ceil();
    let pad = craft_ui::style::StyleCx::of_env(ui.ctx(), &env).control().pad_x.max(ui.spacing().button_padding.x);
    let width = (text_w + 2.0 * pad + 2.0).max(NUMBER_MIN_WIDTH);
    ui.allocate_space(egui::vec2(width, ui.spacing().interact_size.y))
}

fn with_wheel_preference<R>(ui: &mut Ui, rect: egui::Rect, show: impl FnOnce(&mut Ui) -> R) -> R {
    if crate::widgets::field_wheel::enabled(ui) {
        show(ui)
    } else {
        use craft_ui::runtime::env::{WheelScope, with_env};
        let mut slot = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        with_env(&mut slot, |env| env.wheel = Some(WheelScope::Scroll), show)
    }
}

/// The board controls bind to integers and floats. Keep the draft in Craft
/// while the value is being scrubbed and write back in the document's units.
pub fn number<T: egui::emath::Numeric>(ui: &mut Ui, label: &str, value: &mut T, bounds: std::ops::RangeInclusive<T>, step: f64) -> Response {
    let slot = number_slot(ui, *value, None);
    number_in_slot(ui, label.to_owned(), value, bounds, step, None, slot)
}

/// Show nudge amounts as centred values with a field outline only while editing.
pub fn nudge_amounts(ui: &mut Ui, label: &str, small: &mut f64, big: &mut f64) -> (Response, Response) {
    use crate::i18n::tr;
    use craft_ui::runtime::env::with_env;
    use craft_ui::text::NumberLook;
    use egui::emath::GuiRounding;
    let inset = craft_ui::style::StyleCx::of_env(ui.ctx(), &craft_ui::runtime::env::Env::of(ui)).control().pad_x;
    with_env(
        ui,
        |env| {
            env.values.set(NumberLook::Plain);
        },
        |ui| {
            let mut field = |value: &mut f64, bounds, size_name: &str| {
                let text = ui.style().number_formatter.format(*value, 0..=2);
                let face = ui.style().drag_value_text_style.resolve(ui.style());
                let size = ui.painter().layout_no_wrap(text, face, Color32::PLACEHOLDER).size();
                let slot = (size + 2. * ui.spacing().button_padding).max(ui.spacing().interact_size);
                let (id, rect) = ui.allocate_space(slot);
                // Plain numbers align to the end. Centre the text without reducing the hit target.
                let offset = ((slot.x - size.x) * 0.5 - inset).round_to_pixels(ui.ctx().pixels_per_point());
                let dx = if ui.layout().prefer_right_to_left() { offset } else { -offset };
                number_in_slot(ui, format!("{label}, {size_name}"), value, bounds, 1., None, (id, rect.translate(egui::vec2(dx, 0.))))
            };
            (field(small, 0.1..=100., tr("Small")), field(big, 1.0..=1000., tr("Large")))
        },
    )
}

fn number_in_slot<T: egui::emath::Numeric>(
    ui: &mut Ui,
    label: String,
    value: &mut T,
    bounds: std::ops::RangeInclusive<T>,
    step: f64,
    precision: Option<usize>,
    (id, rect): (egui::Id, egui::Rect),
) -> Response {
    use craft_ui::text::{NumberField, NumberFit};
    let mut shown = value.to_f64();
    let field = NumberField::named(label, Bind::bound(&mut shown))
        .range(bounds.start().to_f64()..=bounds.end().to_f64())
        .fit(NumberFit::Value)
        .step(if T::INTEGRAL { 1. } else { step })
        .scrub_step(step)
        .max_decimals(if T::INTEGRAL { 0 } else { 2 })
        .whole_only(T::INTEGRAL)
        .select_on_focus();
    let field = match precision {
        Some(places) => field.fixed_decimals(places).commit_decimals(places),
        None => field,
    };
    let mut response = with_wheel_preference(ui, rect, |ui| field.id(id).show_at(ui, rect).edit.response);
    if shown.is_finite() && shown != value.to_f64() {
        *value = T::from_f64(shown);
        response.mark_changed();
    }
    response
}

pub fn track<T: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut T,
    bounds: std::ops::RangeInclusive<T>,
) -> craft_ui::contract::EditResponse<f64> {
    let mut shown = value.to_f64();
    let (id, rect) = ui.allocate_space(egui::vec2(ui.spacing().slider_width, ui.spacing().interact_size.y));
    let slider = craft_ui::value_drag::Slider::new(Bind::bound(&mut shown), bounds.start().to_f64()..=bounds.end().to_f64())
        .track_press(craft_ui::value_drag::TrackPress::OnPress)
        .label(label.to_owned());
    let mut edit = with_wheel_preference(ui, rect, |ui| slider.id(id).show_at(ui, rect));
    if shown.is_finite() && (edit.events.landed().is_some() || shown != value.to_f64()) {
        *value = T::from_f64(shown);
        edit.response.mark_changed();
    }
    edit
}

pub fn slider<T: egui::emath::Numeric>(ui: &mut Ui, label: &str, value: &mut T, bounds: std::ops::RangeInclusive<T>) -> Response {
    use craft_ui::contract::Sizing;
    use craft_ui::form::{FieldDecimals, SliderField, SliderFieldLayout};
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::value_drag::TrackPress;
    let step = if T::INTEGRAL { 1.0 } else { 0.01 };
    let mut shown = value.to_f64();
    let field = SliderField::new(label.to_owned(), Bind::bound(&mut shown), bounds.start().to_f64()..=bounds.end().to_f64())
        .layout(SliderFieldLayout::Inline)
        .short(true)
        .field_sizing(Sizing::Content)
        .step(step)
        .pointer_model_step(step)
        .track_press(TrackPress::OnPress)
        .field_decimals(FieldDecimals::Step)
        .select_on_focus();
    let out = if crate::widgets::field_wheel::enabled(ui) {
        field.show(ui)
    } else {
        with_env(ui, |env| env.wheel = Some(WheelScope::Scroll), |ui| field.show(ui))
    };
    let mut response = out.edit.response;
    // Clear any Commit-triggered CHANGED flag from Craft so release at the already-applied drag
    // value does not re-fire callers; report changed only when the rounded value actually differs.
    response.flags.set(egui::response::Flags::CHANGED, false);
    if shown.is_finite() && (out.edit.events.landed().is_some() || shown != value.to_f64()) {
        // Round values from either the track or the number field (including AccessKit SetValue).
        let rounded = if T::INTEGRAL { shown.round() } else { (shown * 100.0).round() / 100.0 };
        let next = T::from_f64(rounded);
        if next != *value {
            *value = next;
            response.mark_changed();
        }
    }
    response
}

/// A text field fills just the requested space in horizontal menu rows.
pub fn input(ui: &mut Ui, field: craft_ui::text::TextField<'_>, width: f32) -> Response {
    let (id, rect) = ui.allocate_space(egui::vec2(width.min(ui.available_width()), ui.spacing().interact_size.y));
    let edit = field.id(id).show_at(ui, rect);
    let mut response = edit.response;
    if edit.events.landed().is_some() {
        response.mark_changed();
    }
    response
}
pub fn field<'a>(value: &'a mut String, label: &str) -> craft_ui::text::TextField<'a> {
    craft_ui::text::TextField::new(label.to_owned(), Bind::bound(value)).limit(None).keeps_on_escape()
}

fn error_notice_with(ui: &mut Ui, message: &str, politeness: craft_ui::contract::Politeness) -> Response {
    use craft_theme::variant::Tone;
    use craft_ui::notices::{Notice, NoticeLayout};
    Notice::new(Tone::Bad, message.to_owned()).layout(NoticeLayout::Inline).announce(politeness).show(ui).response
}

/// An inline error notice with an icon and a live-region announcement so colour is not the only signal.
pub fn error_notice(ui: &mut Ui, message: &str) -> Response {
    error_notice_with(ui, message, craft_ui::contract::Politeness::Assertive)
}

/// An inline error notice for live-typing validation, announced politely so each keystroke does not
/// interrupt assistive technology.
pub fn polite_error_notice(ui: &mut Ui, message: &str) -> Response {
    error_notice_with(ui, message, craft_ui::contract::Politeness::Polite)
}

/// Keeps a scroll target inside `bounds` so a widget clipped inside a nested `ScrollArea` never
/// makes an outer scroll pane overshoot past its row. When `rect` is clipped only horizontally
/// (for example, inside a horizontally scrolled code block), the vertical overlap with `bounds` is
/// preserved.
fn clamp_target_rect(rect: egui::Rect, bounds: egui::Rect) -> egui::Rect {
    let clamped = rect.intersect(bounds);
    if clamped.is_positive() {
        return clamped;
    }
    let y_min = rect.min.y.max(bounds.min.y);
    let y_max = rect.max.y.min(bounds.max.y);
    if y_min < y_max {
        return egui::Rect::from_x_y_ranges(bounds.x_range(), y_min..=y_max);
    }
    bounds
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
struct NestedScrollOverride {
    frame: u64,
    layer_id: egui::LayerId,
    target_id: egui::Id,
    rect: egui::Rect,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Default)]
struct NestedScrollSlot(Option<NestedScrollOverride>);

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Default)]
struct PendingNestedOffset(Option<(u64, egui::Vec2)>);

#[cfg(not(target_arch = "wasm32"))]
fn nested_scroll_override_id() -> egui::Id {
    egui::Id::unique("figcraft.controls.nested_scroll_override")
}

#[cfg(not(target_arch = "wasm32"))]
fn nested_focus_override_id() -> egui::Id {
    egui::Id::unique("figcraft.controls.nested_focus_override")
}

#[cfg(not(target_arch = "wasm32"))]
fn take_nested_override(ui: &Ui, key: egui::Id, frame: u64, layer_id: egui::LayerId, target_id: egui::Id) -> Option<egui::Rect> {
    ui.data_mut(|d| {
        let ov = d.get_temp::<NestedScrollSlot>(key)?.0?;
        if ov.frame == frame && ov.layer_id == layer_id && ov.target_id == target_id {
            d.remove_temp::<NestedScrollSlot>(key);
            Some(ov.rect)
        } else {
            None
        }
    })
}

fn take_nested_scroll_override(ui: &Ui, frame: u64, layer_id: egui::LayerId, target_id: egui::Id) -> Option<egui::Rect> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        take_nested_override(ui, nested_scroll_override_id(), frame, layer_id, target_id)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ui, frame, layer_id, target_id);
        None
    }
}

fn take_nested_focus_override(ui: &Ui, frame: u64, layer_id: egui::LayerId, target_id: egui::Id) -> Option<egui::Rect> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        take_nested_override(ui, nested_focus_override_id(), frame, layer_id, target_id)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ui, frame, layer_id, target_id);
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn record_nested_override(ui: &Ui, key: egui::Id, layer_id: egui::LayerId, target_id: egui::Id, rect: egui::Rect) {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|d| {
        d.insert_temp(key, NestedScrollSlot(Some(NestedScrollOverride { frame, layer_id, target_id, rect })));
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn accesskit_scroll_request(ui: &Ui) -> Option<egui::accesskit::NodeId> {
    ui.input(|i| {
        let mut target = None;
        for event in &i.raw.events {
            if let egui::Event::AccessKitActionRequest(req) = event
                && req.target_tree == egui::accesskit::TreeId::ROOT
                && req.action == egui::accesskit::Action::ScrollIntoView
            {
                target = Some(req.target_node);
            }
        }
        target
    })
}

fn layer_widget_count(ctx: &egui::Context, layer_id: egui::LayerId) -> usize {
    ctx.viewport(|v| v.this_pass.widgets.layers().find(|(l, _)| **l == layer_id).map_or(0, |(_, widgets)| widgets.len()))
}

#[cfg(not(target_arch = "wasm32"))]
fn reveal_in_nested_scroll_area<R>(
    ui: &Ui,
    pending_key: egui::Id,
    out: &egui::scroll_area::ScrollAreaOutput<R>,
    axes: [bool; 2],
    prev_offset: egui::Vec2,
    raw_rect: egui::Rect,
) -> egui::Rect {
    let mut desired_offset = prev_offset;
    for d in 0..2 {
        if !axes[d] {
            continue;
        }
        let max_offset = (out.content_size[d] - out.inner_rect.size()[d]).max(0.0);
        let target_delta = if raw_rect.size()[d] > out.inner_rect.size()[d] {
            raw_rect.min[d] - out.inner_rect.min[d]
        } else {
            raw_rect.center()[d] - out.inner_rect.center()[d]
        };
        desired_offset[d] = (prev_offset[d] + target_delta).clamp(0.0, max_offset);
    }
    let frame = ui.ctx().cumulative_frame_nr();
    ui.data_mut(|d| {
        d.insert_temp(pending_key, PendingNestedOffset(Some((frame, desired_offset))));
    });
    ui.ctx().request_repaint();
    clamp_target_rect(raw_rect.translate(prev_offset - desired_offset), out.inner_rect)
}

/// Shows a nested [`egui::ScrollArea`] inside a virtualized outer scroll list.
///
/// When AccessKit sends `ScrollIntoView` for a child while this nested scroll area is offscreen or
/// clipped by the outer list, egui's built-in scroll target calculation reads the clipped/inverted
/// `content_ui.clip_rect()`. Computing the inner offset against `out.inner_rect` scrolls the nested
/// list accurately on the next layout pass and records the target's post-scroll bounds for
/// [`VirtualFocusPass`] so the outer list reveals the scrolled child without overshooting past its
/// container.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn show_nested_scroll_area<R>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + Copy + std::fmt::Debug,
    mut scroll_area: egui::ScrollArea,
    axes: [bool; 2],
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    let pending_key = ui.make_persistent_id(id_salt).with("nested_scroll_pending");
    let frame = ui.ctx().cumulative_frame_nr();
    let pending = ui.data_mut(|d| d.remove_temp::<PendingNestedOffset>(pending_key)).and_then(|p| p.0);
    if let Some((req_frame, offset)) = pending
        && frame <= req_frame.saturating_add(4)
    {
        if axes[0] {
            scroll_area = scroll_area.horizontal_scroll_offset(offset.x);
        }
        if axes[1] {
            scroll_area = scroll_area.vertical_scroll_offset(offset.y);
        }
    }
    let scroll_node = accesskit_scroll_request(ui);
    let focused_id = ui.memory(|m| m.focused());
    let layer_id = ui.layer_id();
    let start_widget = (scroll_node.is_some() || focused_id.is_some()).then(|| layer_widget_count(ui.ctx(), layer_id));
    let mut prev_offset = egui::Vec2::ZERO;
    let out = scroll_area.id_salt(id_salt).show_viewport(ui, |ui, viewport| {
        prev_offset = viewport.min.to_vec2();
        add_contents(ui)
    });
    let Some(start_widget) = start_widget else {
        return out;
    };
    let mut scroll_target_id = None;
    let mut has_focus_widget = false;
    ui.ctx().viewport(|v| {
        if let Some(slice) = v.this_pass.widgets.layers().find(|(l, _)| **l == layer_id).and_then(|(_, widgets)| widgets.get(start_widget..)) {
            for w in slice {
                if scroll_node.is_some_and(|node| w.id.accesskit_id() == node) {
                    scroll_target_id = Some(w.id);
                }
                if focused_id == Some(w.id) {
                    has_focus_widget = true;
                }
            }
        }
    });
    if let Some(target_id) = scroll_target_id
        && let Some(resp) = ui.ctx().read_response(target_id)
    {
        let revealed = reveal_in_nested_scroll_area(ui, pending_key, &out, axes, prev_offset, resp.rect);
        record_nested_override(ui, nested_scroll_override_id(), layer_id, target_id, revealed);
        if focused_id == Some(target_id) {
            record_nested_override(ui, nested_focus_override_id(), layer_id, target_id, revealed);
        }
    }
    if has_focus_widget
        && let Some(fid) = focused_id
        && Some(fid) != scroll_target_id
        && let Some(resp) = ui.ctx().read_response(fid)
    {
        let visible = clamp_target_rect(resp.rect, out.inner_rect);
        record_nested_override(ui, nested_focus_override_id(), layer_id, fid, visible);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RevealKind {
    Approximate,
    Exact,
}

#[derive(Clone, Copy)]
pub(crate) struct RowMark {
    candidate: usize,
    widget: usize,
}

/// Tracks keyboard focus and AccessKit `ScrollIntoView` targets across frames inside a virtualized
/// list so the focused row and its focusable neighbors stay laid out (preserving Tab and Shift+Tab
/// traversal), offscreen nodes requested via `ScrollIntoView` lay out at their exact bounds on the
/// same frame, and controls focused by keyboard or accessibility actions scroll into view
/// automatically without moving content under a pointer press.
#[derive(Clone, Default)]
pub(crate) struct VirtualFocus {
    revealed: Option<(egui::Id, RevealKind)>,
    last_pointer_press: Option<(u64, Option<egui::Pos2>)>,
    last_pass_widgets: Vec<(egui::Id, usize)>,
    last_pass_nodes: Vec<(egui::Id, usize)>,
}

pub(crate) struct VirtualFocusPass {
    id: egui::Id,
    layer_id: egui::LayerId,
    accessible: bool,
    state: VirtualFocus,
    frame: u64,
    pointer_down: bool,
    focused: Option<egui::Id>,
    focused_row: Option<usize>,
    scroll_target: Option<(egui::Id, usize)>,
    this_pass_widgets: Vec<(egui::Id, usize)>,
    this_pass_nodes: Vec<(egui::Id, usize)>,
    saw_focused: bool,
}

impl VirtualFocusPass {
    pub(crate) fn reset(ui: &Ui, id: egui::Id) {
        ui.data_mut(|d| {
            d.remove_temp::<VirtualFocus>(id);
        });
    }

    pub(crate) fn begin(ui: &Ui, id: egui::Id) -> Self {
        let mut state = ui.data_mut(|d| d.remove_temp::<VirtualFocus>(id)).unwrap_or_default();
        let layer_id = ui.layer_id();
        let accessible = crate::a11y::active(ui.ctx());
        let frame = ui.ctx().cumulative_frame_nr();
        let (pointer_pressed, pointer_pos, pointer_down, explicit_nav, focus_request, scroll_request) = ui.input(|i| {
            let mut pressed = i.pointer.any_pressed();
            let mut pos = i.pointer.press_origin().or_else(|| i.pointer.interact_pos());
            let mut nav = false;
            let mut focus_target = None;
            let mut scroll_target = None;
            for event in &i.raw.events {
                match event {
                    egui::Event::PointerButton { pos: p, pressed: true, .. } => {
                        pressed = true;
                        pos = Some(*p);
                        nav = false;
                        focus_target = None;
                    }
                    egui::Event::Touch { pos: p, phase: egui::TouchPhase::Start, .. } => {
                        pressed = true;
                        pos = Some(*p);
                        nav = false;
                        focus_target = None;
                    }
                    egui::Event::Key { pressed: true, .. } => {
                        nav = true;
                    }
                    egui::Event::AccessKitActionRequest(req) if req.target_tree == egui::accesskit::TreeId::ROOT => match req.action {
                        egui::accesskit::Action::Focus => {
                            nav = true;
                            focus_target = Some(req.target_node);
                        }
                        egui::accesskit::Action::ScrollIntoView => {
                            scroll_target = Some(req.target_node);
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            (pressed, pos, i.pointer.any_down(), nav, focus_target, scroll_target)
        });
        if explicit_nav {
            state.last_pointer_press = None;
        } else if pointer_pressed {
            state.last_pointer_press = Some((frame, pointer_pos));
        }
        let focused = ui.memory(|m| m.focused());
        if let Some(target) = focus_request
            && focused.is_some_and(|fid| fid.accesskit_id() == target)
        {
            state.revealed = None;
        }
        let focused_row = focused.and_then(|fid| state.last_pass_widgets.iter().find_map(|&(wid, row)| (wid == fid).then_some(row)));
        let scroll_target = scroll_request.and_then(|target| {
            state
                .last_pass_nodes
                .iter()
                .chain(state.last_pass_widgets.iter())
                .find_map(|&(wid, row)| (wid.accesskit_id() == target).then_some((wid, row)))
        });
        let mut this_pass_widgets = std::mem::take(&mut state.last_pass_widgets);
        this_pass_widgets.clear();
        let mut this_pass_nodes = std::mem::take(&mut state.last_pass_nodes);
        this_pass_nodes.clear();
        Self {
            id,
            layer_id,
            accessible,
            state,
            frame,
            pointer_down,
            focused,
            focused_row,
            scroll_target,
            this_pass_widgets,
            this_pass_nodes,
            saw_focused: false,
        }
    }

    pub(crate) fn focused_row(&self) -> Option<usize> {
        self.focused_row
    }

    /// Whether `row` needs its real laid-out geometry this pass — either because an AccessKit
    /// `ScrollIntoView` request targets a node inside `row`, or because `row` owns the currently
    /// focused control and still needs its exact bounds to scroll into view.
    pub(crate) fn needs_exact_row(&self, row: usize) -> bool {
        self.scroll_target.is_some_and(|(_, target_row)| target_row == row)
            || (self.focused_row == Some(row) && self.focused.is_some_and(|fid| self.state.revealed != Some((fid, RevealKind::Exact))))
    }

    pub(crate) fn begin_row(&self, ui: &Ui) -> RowMark {
        let candidate = ui.memory(|m| m.focus_candidates().len());
        let widget = if self.accessible { layer_widget_count(ui.ctx(), self.layer_id) } else { 0 };
        RowMark { candidate, widget }
    }

    /// Records a laid-out row's focusable widgets and scrolls newly keyboard/AccessKit-focused
    /// controls (or `ScrollIntoView` targets) to their exact laid-out rectangle. Returns `true`
    /// when the focused row changed.
    pub(crate) fn end_row(&mut self, ui: &mut Ui, row: usize, start: RowMark, fallback_rect: egui::Rect) -> bool {
        self.finish_row(ui, row, start, fallback_rect, true)
    }

    /// Records an offscreen placeholder row's widgets. Scrolls toward the placeholder rectangle
    /// without marking the focused control as finally revealed, so the real laid-out control still
    /// scrolls cleanly into view once measured (critical for tall rows).
    pub(crate) fn end_placeholder_row(&mut self, ui: &mut Ui, row: usize, start: RowMark, fallback_rect: egui::Rect) -> bool {
        self.finish_row(ui, row, start, fallback_rect, false)
    }

    fn finish_row(&mut self, ui: &mut Ui, row: usize, start: RowMark, fallback_rect: egui::Rect, exact: bool) -> bool {
        if self.accessible {
            let layer_id = self.layer_id;
            ui.ctx().viewport(|v| {
                if let Some((_, widgets)) = v.this_pass.widgets.layers().find(|(l, _)| **l == layer_id) {
                    for w in widgets.get(start.widget..).unwrap_or_default() {
                        self.this_pass_nodes.push((w.id, row));
                    }
                }
            });
        }
        let focused = ui.memory(|m| m.focused());
        let mut row_has_focus = None;
        ui.memory(|m| {
            for candidate in m.focus_candidates().get(start.candidate..).unwrap_or_default() {
                self.this_pass_widgets.push((candidate.id, row));
                if focused == Some(candidate.id) {
                    row_has_focus = Some(candidate.id);
                }
            }
        });
        let mut changed = false;
        if let Some(fid) = row_has_focus {
            changed = self.focused_row != Some(row);
            self.focused = Some(fid);
            self.focused_row = Some(row);
            self.saw_focused = true;
            let already_revealed = match self.state.revealed {
                Some((id, RevealKind::Exact)) if id == fid => true,
                Some((id, RevealKind::Approximate)) if id == fid => !exact,
                _ => false,
            };
            if !already_revealed {
                let target = take_nested_focus_override(ui, self.frame, self.layer_id, fid)
                    .or_else(|| ui.ctx().read_response(fid).map(|r| r.rect))
                    .map_or(fallback_rect, |rect| clamp_target_rect(rect, fallback_rect));
                let from_pointer = self.state.last_pointer_press.is_some_and(|(pf, pos)| {
                    (self.pointer_down || self.frame <= pf.saturating_add(1)) && pos.is_none_or(|p| target.contains(p) || fallback_rect.contains(p))
                });
                if !from_pointer {
                    ui.scroll_to_rect(target, None);
                    if !exact {
                        ui.ctx().request_repaint();
                    }
                }
                self.state.revealed = Some((fid, if exact || from_pointer { RevealKind::Exact } else { RevealKind::Approximate }));
            }
        }
        if let Some((target_id, target_row)) = self.scroll_target
            && target_row == row
        {
            let target = take_nested_scroll_override(ui, self.frame, self.layer_id, target_id)
                .or_else(|| ui.ctx().read_response(target_id).map(|r| r.rect))
                .map_or(fallback_rect, |rect| clamp_target_rect(rect, fallback_rect));
            let align = if target.height() > ui.clip_rect().height() { Some(egui::Align::Min) } else { Some(egui::Align::Center) };
            ui.scroll_to_rect_animation(target, align, egui::style::ScrollAnimation::none());
            if !exact {
                ui.ctx().request_repaint();
            }
        }
        changed
    }

    pub(crate) fn finish(mut self, ui: &Ui) {
        if !self.saw_focused {
            self.state.revealed = None;
        }
        self.state.last_pass_widgets = self.this_pass_widgets;
        self.state.last_pass_nodes = self.this_pass_nodes;
        ui.data_mut(|d| d.insert_temp(self.id, self.state));
    }
}

#[cfg(test)]
mod tests {
    use crate::live_tests::{Harness, text_center};
    use egui::{Event, OutputCommand, PointerButton};

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_offscreen_token_caption_still_names_its_field() {
        use egui::accesskit::Role;

        struct Profile;
        impl crate::Services for Profile {
            fn design_image_dir(&self) -> Option<std::path::PathBuf> {
                Some(std::path::PathBuf::from("test-profile"))
            }
        }
        for theme in ["dark", "light"] {
            let (mut h, _) = Harness::new();
            h.app.session.prefs.theme = theme.into();
            h.app.services = Box::new(Profile);
            h.ctx.enable_accesskit();
            let shapes = h.preferences_showing("Clipboard images");
            h.click(text_center(&shapes, "Clipboard images"));
            h.skip(1.0);
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.unwrap();
            let nodes: std::collections::HashMap<_, _> = tree.nodes.into_iter().collect();
            for node in nodes.values() {
                assert!(node.labelled_by().iter().all(|id| nodes.contains_key(id)), "{theme}: missing label for {:?}", node.role());
            }
            let field = nodes.values().find(|n| n.role() == Role::PasswordInput).expect("access token input");
            let [id] = field.labelled_by() else { panic!("expected one token caption") };
            let caption = &nodes[id];
            assert_eq!((caption.role(), caption.value(), caption.label()), (Role::Label, Some("Read-only access token"), None));
            assert!(caption.bounds().unwrap().y0 >= f64::from(h.ctx.content_rect().max.y), "caption lies below the view");
        }
    }

    #[test]
    fn grid_sliders_display_hundredths_including_trailing_zeros() {
        for dark in [false, true] {
            for ppp in [1.0, 1.5, 2.0] {
                let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
                app.session.prefs.theme = if dark { "dark" } else { "light" }.into();
                app.ui.dark = dark;
                let ctx = crate::framework::headless_context();
                ctx.set_pixels_per_point(ppp);
                let theme = if dark { crate::theme::Tokens::dark() } else { crate::theme::Tokens::light() };
                crate::theme::apply(&ctx, theme);
                for value in [0.25, 0.5, 1.0, 1.5, 2.25, 4.0] {
                    app.before_input(&ctx);
                    let mut shown = value;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        ui.horizontal(|ui| {
                            super::slider(ui, "Contrast", &mut shown, 0.25..=4.0);
                        });
                    });
                    out.textures_delta.clear();
                    let shapes = crate::live_tests::flat(&out.shapes);
                    assert!(crate::live_tests::has_text(&shapes, &format!("{value:.2}")), "{value} at {ppp}x, dark={dark}");
                    assert_eq!(shown, value);
                }
            }
        }
    }

    fn assert_focus_colours(h: &mut Harness, name: &str) {
        use crate::theme::{Tokens, over, ratio};
        let out = h.frame_output(vec![]);
        let tree = out.platform_output.accesskit_update.unwrap();
        let node = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        assert_eq!(node.1.label(), Some(name));
        let b = node.1.bounds().unwrap();
        let field = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let t = Tokens::get(&h.ctx);
        let mut colours = Vec::new();
        for part in h.ctx.tessellate(out.shapes, out.pixels_per_point) {
            if let egui::epaint::Primitive::Mesh(mesh) = part.primitive {
                colours.extend(mesh.vertices.into_iter().filter(|v| field.expand(2.0).contains(v.pos)));
            }
        }
        // Allow for premultiplication when the translucent selection tint is converted to a theme token.
        let close = |a: egui::Color32, b: egui::Color32| a.to_array().iter().zip(b.to_array()).all(|(x, y)| x.abs_diff(y) <= 2);
        let solid = egui::epaint::WHITE_UV;
        assert!(colours.iter().any(|v| v.uv == solid && close(v.color, t.text_selection)), "{name} selection");
        assert!(colours.iter().any(|v| v.uv != solid && close(v.color, t.accent_text)), "{name} selected digits");
        for side in [field.left(), field.right()] {
            assert!(colours.iter().any(|v| v.uv == solid && (v.pos.x - side).abs() <= 2.0 && v.color == t.focus), "{name} focus outline");
        }
        for bg in [t.field, t.panel] {
            assert!(ratio(over(t.focus, bg), bg) >= 3.0);
        }
    }

    #[test]
    fn focused_nudge_fields_follow_the_theme_and_accent() {
        for theme in ["light", "dark"] {
            for accent in ["", "#0D99FF"] {
                let (mut h, _) = Harness::new();
                h.app.session.prefs.theme = theme.into();
                h.app.session.prefs.accent = accent.into();
                h.ctx.enable_accesskit();
                h.preferences_showing("Nudge amount");
                h.skip(1.0);
                h.frames(2);
                let tree = h.frame_output(vec![]).platform_output.accesskit_update.unwrap();
                let (_, small) = tree.nodes.iter().find(|(_, n)| n.label() == Some("Nudge amount, Small")).unwrap();
                h.click(crate::plugins_browse_tests::centre(small));
                h.frame(vec![Event::PointerGone]);
                h.frames(3);
                assert_focus_colours(&mut h, "Nudge amount, Small");
                let tab = |pressed| Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
                h.frame(vec![tab(true), tab(false)]);
                h.frames(3);
                assert_focus_colours(&mut h, "Nudge amount, Large");
            }
        }
    }

    fn painted(shapes: &[egui::epaint::ClippedShape], text: &str) -> Vec<(egui::Rect, std::sync::Arc<egui::Galley>, egui::Pos2)> {
        fn walk(clip: egui::Rect, s: &egui::Shape, text: &str, out: &mut Vec<(egui::Rect, std::sync::Arc<egui::Galley>, egui::Pos2)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(clip, s, text, out)),
                egui::Shape::Text(t) if t.galley.text() == text => out.push((clip, t.galley.clone(), t.pos)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|c| walk(c.clip_rect, &c.shape, text, &mut out));
        out
    }

    #[test]
    fn a_wrapped_caption_shows_every_row_whole_and_breaks_where_the_label_did() {
        // The Agent panel's API-key note (chat.rs `caption`, 10 pt), its longer German and Finnish wordings, and a line
        // with descenders, at the sizes FigCraft's notes, rows and headings use, across column widths and display scales.
        let notes = [
            "Paste a key and FigCraft picks a model for you. Keys stay in this app's settings, readable only by you.",
            "Fügen Sie einen Schlüssel ein, und FigCraft wählt ein Modell für Sie. Schlüssel bleiben in den Einstellungen dieser App und sind nur für Sie lesbar.",
            "Liitä avain, niin FigCraft valitsee mallin puolestasi. Avaimet säilyvät tämän sovelluksen asetuksissa vain sinun luettavissasi.",
            "Spacing, typography and gjpqy",
        ];
        let ctx = crate::framework::headless_context();
        let input =
            || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))), ..Default::default() };
        let (mut problems, mut checked) = (Vec::new(), 0);
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            ctx.set_pixels_per_point(ppp);
            for size in [9.0, 10.0, 11.0, 11.5, 12.0, 13.0, 15.0] {
                let font = crate::theme::regular(size);
                for note in notes {
                    for width in (100..=460).step_by(9).map(|w| w as f32) {
                        let (mut slot, mut label_rows, mut out) = (egui::Rect::NOTHING, 0, None);
                        for _ in 0..2 {
                            let mut frame = ctx.run_ui(input(), |ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(width);
                                    // Expected row count for standard wrapped text at this width.
                                    let label = egui::WidgetText::from(egui::RichText::new(note).font(font.clone())).into_galley(
                                        ui,
                                        Some(egui::TextWrapMode::Wrap),
                                        ui.available_width(),
                                        egui::TextStyle::Body,
                                    );
                                    label_rows = label.rows.len();
                                    slot = super::EditorUi::caption(ui, egui::RichText::new(note).font(font.clone())).rect;
                                });
                            });
                            // No painter takes the font atlas's updates here; epaint panics on dropping them unapplied.
                            frame.textures_delta.clear();
                            out = Some(frame);
                        }
                        let shown = painted(&out.expect("two frames ran").shapes, note);
                        let case = format!("{ppp}x {size} pt {width} wide {:?}", note.chars().take(12).collect::<String>());
                        checked += 1;
                        let [(clip, galley, pos)] = shown.as_slice() else {
                            problems.push(format!("{case}: painted {} times", shown.len()));
                            continue;
                        };
                        let ink = galley.mesh_bounds.translate(pos.to_vec2());
                        if galley.rows.len() != label_rows {
                            problems.push(format!("{case}: {} rows, the label had {label_rows}", galley.rows.len()));
                        }
                        if ink.max.y > clip.max.y + 0.01 || ink.max.x > clip.max.x + 0.01 || ink.min.x < clip.min.x - 0.01 {
                            problems.push(format!("{case}: ink {ink:?} cut by the clip {clip:?} (slot {slot:?})"));
                        }
                        if ink.max.y > slot.max.y + 1.0 {
                            problems.push(format!("{case}: ink {ink:?} reaches past the slot {slot:?} into what follows"));
                        }
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{} of {checked} captions: {:#?}", problems.len(), &problems[..problems.len().min(40)]);
    }

    #[test]
    fn compact_actions_are_unframed_at_rest_and_accept_pointer_and_keyboard_input() {
        use super::EditorUi;
        use egui::{Key, Modifiers, Shape};
        for dark in [false, true] {
            let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
            app.session.prefs.theme = if dark { "dark" } else { "light" }.into();
            app.ui.dark = dark;
            let ctx = crate::framework::headless_context();
            ctx.enable_accesskit();
            crate::theme::apply(&ctx, if dark { crate::theme::Tokens::dark() } else { crate::theme::Tokens::light() });
            let mut frame = |events| {
                app.before_input(&ctx);
                let mut action = None;
                let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                    ui.horizontal(|ui| action = Some(ui.compact_action("Check again")));
                });
                out.textures_delta.clear();
                (action.unwrap(), crate::live_tests::flat(&out.shapes))
            };
            frame(vec![]);
            let (button, shapes) = frame(vec![]);
            let pos = text_center(&shapes, "Check again");
            assert!(button.rect.contains(pos));
            for s in &shapes {
                if let Shape::Rect(r) = s
                    && r.rect.contains(pos)
                    && r.rect.width() <= button.rect.width() + 2.0
                {
                    assert!(r.stroke.is_empty() && r.fill == egui::Color32::TRANSPARENT, "compact button has an idle frame: {r:?}");
                }
            }
            let click = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            frame(vec![Event::PointerMoved(pos)]);
            frame(vec![click(true)]);
            assert!(frame(vec![click(false)]).0.clicked());
            button.request_focus();
            assert!(frame(vec![Event::PointerGone]).0.has_focus());
            let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            assert!(frame(vec![enter(true), enter(false)]).0.clicked());
        }
    }

    fn copy_part(h: &mut Harness, text: &str, part: &str) {
        let shapes = h.frames(4);
        let text_shape = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(s) if s.galley.text() == text => Some(s),
                _ => None,
            })
            .expect("the visible message");
        let cursor = |index| text_shape.pos + text_shape.galley.pos_from_cursor(egui::text::CCursor::new(index)).center().to_vec2();
        let start = text[..text.find(part).unwrap()].chars().count();
        let from = cursor(start);
        let to = cursor(start + part.chars().count());
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame(vec![Event::PointerMoved(from)]);
        h.frame(vec![button(from, true)]);
        h.frame(vec![Event::PointerMoved(to)]);
        h.frame(vec![button(to, false)]);
        let out = h.frame_output(vec![Event::Copy]);
        let copied: Vec<_> = out
            .platform_output
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(copied, [part]);
    }

    #[test]
    fn copy_part_of_a_template_caption_and_replacement_prompt() {
        for (theme, access) in [("light", false), ("dark", true)] {
            for confirm in [false, true] {
                let (mut h, _) = Harness::new();
                h.app.session.prefs.theme = theme.into();
                if access {
                    h.ctx.enable_accesskit();
                }
                h.app.session.execute("file.newBoard", &serde_json::json!({})).unwrap();
                let name = if confirm { "Standup".into() } else { String::new() };
                h.app.ui.menu_input = Some(crate::dialogs::MenuInput::SaveTemplate { name, confirm });
                if confirm {
                    copy_part(&mut h, "You have a template called “Standup”. Replace it?", "called “Standup”");
                } else {
                    copy_part(&mut h, "Template name", "plate");
                }
            }
        }
    }

    #[test]
    fn copy_part_of_the_import_report_title() {
        use serde_json::json;
        let (mut h, _) = Harness::new();
        crate::import_report::capture(&mut h.app, "file.import", &json!({"path":"poster-design.fig"}), &json!({"warnings":["Missing layer"]}));
        copy_part(&mut h, "poster-design.fig", "design");
    }

    #[test]
    fn copy_part_of_a_comment_including_a_mention() {
        use serde_json::json;
        let (mut h, _) = Harness::new();
        let text = "Please ask @Mira to review";
        let id = h.app.session.execute("comment.add", &json!({"x": 100, "y": 100, "text": text, "author": "Mira"})).unwrap()["id"].as_u64().unwrap();
        h.app.session.execute("view.set", &json!({"cx":100,"cy":100,"zoom":1})).unwrap();
        h.app.ui.comments.open = Some(id);
        copy_part(&mut h, text, "ask @Mira to");
    }

    #[test]
    fn copy_part_of_an_import_warning() {
        use serde_json::json;
        let (mut h, _) = Harness::new();
        let text = "The imported page has unsupported effects";
        crate::import_report::capture(&mut h.app, "file.import", &json!({"path":"design.fig"}), &json!({"warnings":[text]}));
        copy_part(&mut h, text, "imported page");
    }

    #[test]
    fn copy_across_multiple_import_warnings() {
        use serde_json::json;
        let (mut h, _) = Harness::new();
        let first = "First compatibility warning";
        let second = "Second compatibility warning";
        crate::import_report::capture(&mut h.app, "file.import", &json!({"path":"design.fig"}), &json!({"warnings":[first, second]}));
        let shapes = h.frames(4);
        let find = |text: &str| {
            shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(s) if s.galley.text() == text => Some(s),
                    _ => None,
                })
                .expect("the warning")
        };
        let (s1, s2) = (find(first), find(second));
        let cursor = |s: &egui::epaint::TextShape, i| s.pos + s.galley.pos_from_cursor(egui::text::CCursor::new(i)).center().to_vec2();
        let from = cursor(s1, "First ".chars().count());
        let to = cursor(s2, "Second compat".chars().count());
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame(vec![Event::PointerMoved(from)]);
        h.frame(vec![button(from, true)]);
        h.frame(vec![Event::PointerMoved(to)]);
        h.frame(vec![button(to, false)]);
        let out = h.frame_output(vec![Event::Copy]);
        let copied: Vec<_> = out
            .platform_output
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(copied.len(), 1);
        assert!(copied[0].contains("compatibility warning") && copied[0].contains("Second compat"), "copied: {:?}", copied[0]);
    }

    #[test]
    fn dragging_a_board_grid_slider_follows_the_pointer_across_frames() {
        use egui::accesskit::Role;
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.preferences_showing("Size");
        h.skip(0.5);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, node) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Slider && n.label() == Some("Size")).expect("Size slider");
        let b = node.bounds().unwrap();
        let track = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let point = |t: f32| egui::pos2(track.min.x + track.width() * t, track.center().y);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let p0 = point(0.3);
        h.frame(vec![Event::PointerMoved(p0)]);
        h.frame(vec![button(p0, true)]);
        let s0 = h.app.session.prefs.board_grid.size;
        let p1 = point(0.6);
        h.frame(vec![Event::PointerMoved(p1)]);
        let s1 = h.app.session.prefs.board_grid.size;
        let p2 = point(0.85);
        h.frame(vec![Event::PointerMoved(p2)]);
        h.frame(vec![button(p2, false)]);
        h.frames(2);
        let s2 = h.app.session.prefs.board_grid.size;
        assert!(s1 > s0 + 0.5, "slider followed mid-drag move: {s0} -> {s1}");
        assert!(s2 > s1 + 0.5, "slider followed final drag move: {s1} -> {s2}");
    }

    #[test]
    fn typed_grid_slider_value_rounds_to_hundredths() {
        use egui::accesskit::Role;
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.preferences_showing("Size");
        h.skip(0.5);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, field) = tree.nodes.iter().find(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Size")).expect("Size field");
        h.click(crate::plugins_browse_tests::centre(field));
        h.frames(2);
        let press =
            |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        h.frame(vec![Event::Text("1.234".into())]);
        h.frame(press(egui::Key::Enter).into());
        h.frames(2);
        assert_eq!(h.app.session.prefs.board_grid.size, 1.23);
    }

    #[test]
    fn shortened_caption_shows_full_text_on_hover() {
        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let full = "A very long layer name that does not fit inside sixty points";
        let mut run = |events: Vec<Event>, time: f64| {
            app.before_input(&ctx);
            let mut rect = egui::Rect::NOTHING;
            let input = egui::RawInput {
                time: Some(time),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(60.0);
                    rect = ui.add(super::Caption::new(full).truncate()).rect;
                });
            });
            out.textures_delta.clear();
            (rect, crate::live_tests::flat(&out.shapes))
        };
        let (rect, idle) = run(vec![], 0.0);
        assert!(!idle.iter().any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == full && !t.galley.elided)), "no tooltip before hover");
        run(vec![Event::PointerMoved(rect.center())], 0.1);
        run(vec![], 1.5);
        let (_, hovered) = run(vec![], 1.6);
        assert!(
            hovered.iter().any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == full && !t.galley.elided)),
            "hovering a shortened caption shows the full text in a tooltip"
        );
    }

    #[test]
    fn long_number_widens_field_without_clipping() {
        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let mut value = 1_000_000_u32;
        let mut rect = egui::Rect::NOTHING;
        let mut out = None;
        for _ in 0..2 {
            app.before_input(&ctx);
            let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.horizontal(|ui| {
                    rect = super::number(ui, "Start", &mut value, 0..=1_000_000, 0.25).rect;
                });
            });
            frame.textures_delta.clear();
            out = Some(frame);
        }
        assert!(rect.width() > super::NUMBER_MIN_WIDTH, "seven-digit value widens the field beyond {}: {rect:?}", super::NUMBER_MIN_WIDTH);
        let shapes = out.unwrap().shapes;
        let mut found = false;
        fn walk(clip: egui::Rect, s: &egui::Shape, found: &mut bool) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(clip, s, found)),
                egui::Shape::Text(t) if t.galley.text().contains("000") => {
                    *found = true;
                    let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                    assert!(ink.min.x >= clip.min.x - 0.5 && ink.max.x <= clip.max.x + 0.5, "number text clipped: ink={ink:?}, clip={clip:?}");
                }
                _ => {}
            }
        }
        for c in &shapes {
            walk(c.clip_rect, &c.shape, &mut found);
        }
        assert!(found, "rendered the 7-digit number");
    }

    #[test]
    fn inline_error_notice_announces_as_alert() {
        use egui::accesskit::{Live, Role};
        let (mut h, id) = Harness::new();
        h.ctx.enable_accesskit();
        crate::dialogs::open_batch_rename(&mut h.app, &[id]);
        let b = h.app.ui.batch_rename.as_mut().unwrap();
        b.find = "[unclosed".into();
        b.regex = true;
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, alert) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Alert).expect("inline error alert node");
        assert_eq!(alert.live(), Some(Live::Polite), "live-typing regex error should be polite");
        assert!(alert.label().is_some_and(|l| !l.is_empty()), "alert carries error text: {alert:?}");

        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        let mut out = None;
        for _ in 0..3 {
            app.before_input(&ctx);
            let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
                super::error_notice(ui, "Export failed");
            });
            frame.textures_delta.clear();
            out = Some(frame);
        }
        let tree = out.unwrap().platform_output.accesskit_update.expect("AccessKit tree");
        let (_, alert) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Alert).expect("assertive error alert node");
        assert_eq!(alert.live(), Some(Live::Assertive));
        assert!(alert.label().is_some_and(|l| l.contains("Export failed")), "alert carries error text: {alert:?}");
    }

    #[test]
    fn dialogs_fit_inside_a_narrow_window() {
        use egui::accesskit::Role;
        use serde_json::json;

        let narrow_w = 300.0;
        let run_dialog = |width: f32, setup: fn(&mut crate::FigApp), must_find: &str| {
            let mut s = figcraft_engine::Session::new();
            s.execute("variable.createCollection", &json!({"name": "T"})).unwrap();
            s.execute("variable.create", &json!({"collection": "T", "name": "Brand Primary Red", "type": "color", "value": "#FF0000"})).unwrap();
            for i in 0..3 {
                s.execute(
                    "shape.rectangle",
                    &json!({
                        "x": i * 20, "y": 0, "width": 10, "height": 10,
                        "props": {"name": format!("A very long layer name {i} in Check designs"), "fill": "#FF0000"}
                    }),
                )
                .unwrap();
            }
            let mut app = crate::FigApp::new(s, Box::new(crate::NoServices));
            setup(&mut app);
            let ctx = crate::framework::headless_context();
            ctx.enable_accesskit();
            let mut out = None;
            for step in 0..4 {
                app.before_input(&ctx);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 1200.0))),
                    time: Some(step as f64 * 0.05),
                    ..Default::default()
                };
                let mut frame = ctx.run_ui(input, |ui| crate::dialogs::show(&mut app, ui.ctx()));
                frame.textures_delta.clear();
                out = Some(frame);
            }
            let tree = out.unwrap().platform_output.accesskit_update.expect("AccessKit tree");
            let mut found = false;
            for (_, node) in &tree.nodes {
                let text = node.label().or(node.value());
                if text.is_some_and(|t| t.contains(must_find)) {
                    found = true;
                }
                if matches!(node.role(), Role::Button | Role::ComboBox | Role::Link | Role::Slider | Role::SpinButton)
                    && let Some(b) = node.bounds()
                {
                    assert!(
                        b.x0 >= -1.0 && b.x1 <= f64::from(width) + 1.0,
                        "{must_find}: control {:?} ({:?}) exceeds {width}pt window: {b:?}",
                        node.role(),
                        node.label()
                    );
                }
            }
            assert!(found, "dialog showed {must_find:?}");
            tree
        };

        run_dialog(narrow_w, |app| app.ui.about = true, "About");
        run_dialog(
            narrow_w,
            |app| {
                crate::import_report::capture(
                    app,
                    "file.import",
                    &json!({"path": "design.fig"}),
                    &json!({"warnings": ["A long compatibility warning that should wrap inside a narrow window"]}),
                );
            },
            "Close",
        );
        let check_tree = run_dialog(narrow_w, crate::check_designs::open, "Apply");
        let mut apply_tops: Vec<f64> = check_tree
            .nodes
            .iter()
            .filter_map(|(_, n)| {
                (n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("Apply Brand Primary Red")))
                    .then(|| n.bounds().map(|b| b.y0))
                    .flatten()
            })
            .collect();
        apply_tops.sort_by(f64::total_cmp);
        assert!(apply_tops.len() >= 3, "all three Check designs rows must be present: {apply_tops:?}");
        for pair in apply_tops.windows(2) {
            let row_h = pair[1] - pair[0];
            assert!(row_h > 20.0 && row_h < 90.0, "narrow Check designs row height must stay bounded, got {row_h} pt ({apply_tops:?})");
        }
        run_dialog(narrow_w, |app| app.ui.preferences = true, "Preferences");
        run_dialog(380.0, |app| app.ui.preferences = true, "Preferences");
        run_dialog(
            narrow_w,
            |app| {
                let ids: Vec<_> = app.session.doc().unwrap().nodes().filter(|n| !n.is_page()).map(|n| n.id).collect();
                crate::dialogs::open_batch_rename(app, &ids);
            },
            "Rename",
        );
        run_dialog(narrow_w, |app| app.ui.color_profile = Some(figcraft_color::ColorProfile::DisplayP3), "Keep appearance");
        run_dialog(narrow_w, |app| app.ui.confirm_close = true, "Don't Save");
    }

    #[test]
    fn comment_filter_reset_caption_is_a_named_button() {
        use egui::accesskit::Role;
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.app.session.execute("tool.set", &serde_json::json!({"tool": "comment"})).unwrap();
        h.app.ui.comments.filter = figcraft_engine::cmd::comment::Filter::Resolved;
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, button) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("Show open")).expect("Show open button");
        assert_eq!(button.value(), None);
    }

    fn wheel(h: &mut Harness, at: egui::Pos2) {
        let event = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(at), event]);
        h.skip(0.5);
        h.frames(2);
    }

    #[test]
    fn nudge_wheel_requires_the_preference_focus_and_the_pointer() {
        for (on, focus, target, expected) in [(false, true, "1", 1.), (true, false, "1", 1.), (true, true, "10", 1.), (true, true, "1", 2.)] {
            let (mut h, _) = Harness::new();
            h.app.session.prefs.wheel_steps_fields = on;
            let shapes = h.preferences_showing("Nudge amount");
            let row = text_center(&shapes, "Nudge amount");
            let field = |label: &str| {
                crate::live_tests::texts(&shapes)
                    .into_iter()
                    .map(|(s, p, size)| (s, p + size * 0.5))
                    .find(|(s, p)| s == label && (p.y - row.y).abs() < 2.)
                    .expect("nudge value")
                    .1
            };
            if focus {
                h.click(field("1"));
                h.frames(2);
            }
            wheel(&mut h, field(target));
            let prefs = &h.app.session.prefs;
            assert_eq!((prefs.nudge_small, prefs.nudge_big), (expected, 10.), "preference={on}, focused={focus}, over {target}");
        }
    }

    #[test]
    fn board_number_wheel_and_batch_rename_follow_the_preference() {
        use egui::accesskit::Role;
        for on in [false, true] {
            let (mut h, _) = Harness::new();
            h.app.session.prefs.wheel_steps_fields = on;
            h.ctx.enable_accesskit();
            h.preferences_showing("Spacing");
            h.skip(0.5);
            let before = h.app.session.prefs.board_grid.spacing;
            let pos = text_center(&h.frames(3), &before.to_string());
            h.click(pos);
            h.frames(2);
            wheel(&mut h, pos);
            assert_eq!(h.app.session.prefs.board_grid.spacing, if on { before + 1.0 } else { before });

            let (mut h, _) = Harness::new();
            h.app.session.prefs.wheel_steps_fields = on;
            h.ctx.enable_accesskit();
            h.preferences_showing("Size");
            h.skip(0.5);
            h.frames(3);
            let slider_center = |h: &mut Harness| {
                let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
                let (_, slider) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Slider && n.label() == Some("Size")).expect("Size slider");
                crate::plugins_browse_tests::centre(slider)
            };
            let pos = slider_center(&mut h);
            h.click(pos);
            h.frames(2);
            let before_size = h.app.session.prefs.board_grid.size;
            let pos = slider_center(&mut h);
            wheel(&mut h, pos);
            if on {
                assert!(h.app.session.prefs.board_grid.size > before_size, "wheel steps focused slider when enabled");
            } else {
                assert_eq!(h.app.session.prefs.board_grid.size, before_size, "wheel leaves focused slider alone when disabled");
            }

            let (mut h, id) = Harness::new();
            h.app.session.prefs.wheel_steps_fields = on;
            crate::dialogs::open_batch_rename(&mut h.app, &[id]);
            h.frames(3);
            h.skip(0.5);
            let pos = text_center(&h.frames(2), "1");
            h.click(pos);
            h.frames(2);
            wheel(&mut h, pos);
            assert_eq!(h.app.ui.batch_rename.as_ref().unwrap().start, if on { 2 } else { 1 });
        }
    }

    #[test]
    fn clicking_the_about_link_asks_the_platform_once() {
        let (mut h, _) = Harness::new();
        h.app.ui.about = true;
        let label = "getartcraft.com/apps/figcraft";
        let pos = text_center(&h.frames(4), label);
        let hovered = crate::live_tests::flat(&h.frame_output(vec![Event::PointerMoved(pos)]).shapes);
        let underlined = hovered.iter().any(|s| {
            matches!(s, egui::Shape::Text(t) if t.galley.text() == label && (!t.underline.is_empty() || t.galley.job.sections.iter().any(|sec| !sec.format.underline.is_empty())))
        });
        assert!(underlined, "hovering the About link must show an underline");
        let mut urls = Vec::new();
        for pressed in [true, false] {
            let out = h.frame_output(vec![
                Event::PointerMoved(pos),
                Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ]);
            assert!(craft_ui::runtime::frame::take_output(&h.ctx).opened.is_empty());
            urls.extend(out.platform_output.commands.into_iter().filter_map(|command| match command {
                OutputCommand::OpenUrl(open) => Some(open.url),
                _ => None,
            }));
        }
        assert_eq!(urls, ["https://getartcraft.com/apps/figcraft"]);
    }

    #[test]
    fn tabbing_to_a_type_settings_tab_keeps_focus_and_activates_on_enter() {
        use egui::accesskit::{Action, ActionRequest, Role, TreeId};
        use serde_json::json;

        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        let text = h.app.session.execute("text.create", &json!({"text": "Heading", "x": 10, "y": 10})).unwrap()["id"].clone();
        h.app.session.execute("select.set", &json!({"ids": [text]})).unwrap();
        h.frames(3);
        // Click the "Type settings" button to open the popover, then focus its first tab and Tab to "Details".
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, open_btn) =
            tree.nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("Type settings")).expect("Type settings button");
        h.click(crate::plugins_browse_tests::centre(open_btn));
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (basics_id, _) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Tab && n.label() == Some("Basics")).expect("Basics tab");
        h.frame(vec![Event::AccessKitActionRequest(ActionRequest {
            action: Action::Focus,
            target_tree: TreeId::ROOT,
            target_node: *basics_id,
            data: None,
        })]);
        h.frames(1);

        let press =
            |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        // Tab from "Basics" to "Details".
        h.frame(press(egui::Key::Tab).into());
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focused Details tab");
        assert_eq!((node.role(), node.label()), (Role::Tab, Some("Details")), "Tab must reach the Details tab in Type settings");

        // Run one more idle frame to prove clickable captions do not drop focus after landing.
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, still_focused) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focus survived another frame");
        assert_eq!((still_focused.role(), still_focused.label()), (Role::Tab, Some("Details")), "focus must survive an extra frame");

        // Pressing Enter activates the focused tab.
        h.frame(press(egui::Key::Enter).into());
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, details) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Tab && n.label() == Some("Details")).expect("Details tab");
        assert_eq!(details.is_selected(), Some(true), "Enter on focused Details tab must select it");

        // Tabbing again moves past the tab rather than resetting to the first control.
        let details_id = tree.focus;
        h.frame(press(egui::Key::Tab).into());
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        assert_ne!(tree.focus, details_id, "Tab must advance past the Details tab");
    }

    #[test]
    fn escape_closes_dialogs_from_focused_number_and_search_fields() {
        use egui::accesskit::Role;

        let escape = || {
            [true, false]
                .map(|pressed| Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE })
                .into()
        };

        // 1. Rename layers from "Start ascending from / stop descending at".
        let (mut h, id) = Harness::new();
        h.ctx.enable_accesskit();
        crate::dialogs::open_batch_rename(&mut h.app, &[id]);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, start_field) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Start ascending from / stop descending at"))
            .expect("Start ascending from field");
        h.click(crate::plugins_browse_tests::centre(start_field));
        h.frames(2);
        h.frame(escape());
        assert!(h.app.ui.batch_rename.is_none(), "one Escape must close Rename layers from its number field");

        // 2a. Preferences from a nudge number field (without deselecting the canvas layer).
        let (mut h, id) = Harness::new();
        h.ctx.enable_accesskit();
        h.app.session.execute("select.set", &serde_json::json!({"ids": [id]})).unwrap();
        h.preferences_showing("Nudge amount");
        h.skip(0.5);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, nudge_small) =
            tree.nodes.iter().find(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Nudge amount, Small")).expect("Nudge small field");
        h.click(crate::plugins_browse_tests::centre(nudge_small));
        h.frames(2);
        h.frame(escape());
        assert!(!h.app.ui.preferences, "one Escape must close Preferences from a nudge number field");
        assert_eq!(h.app.session.selection(), &[id], "closing Preferences via Escape must not deselect the canvas layer");

        // 2b. Preferences from a grid number field.
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.preferences_showing("Spacing");
        h.skip(0.5);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, spacing) = tree.nodes.iter().find(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Spacing")).expect("Spacing field");
        h.click(crate::plugins_browse_tests::centre(spacing));
        h.frames(2);
        h.frame(escape());
        assert!(!h.app.ui.preferences, "one Escape must close Preferences from a grid number field");

        // 2c. Popup precedence: an open popup inside Preferences takes the first Escape alone.
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.preferences_showing("Interface size");
        h.skip(0.5);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, size_combo) =
            tree.nodes.iter().find(|(_, n)| n.role() == Role::ComboBox && n.label() == Some("Interface size")).expect("Interface size combo");
        h.click(crate::plugins_browse_tests::centre(size_combo));
        h.frames(2);
        assert!(egui::Popup::is_any_open(&h.ctx), "clicking Interface size must open its popup");
        h.frame(escape());
        h.frames(1);
        assert!(!egui::Popup::is_any_open(&h.ctx), "first Escape must close the open popup");
        assert!(h.app.ui.preferences, "first Escape must leave Preferences open when a popup took it");
        h.frame(escape());
        assert!(!h.app.ui.preferences, "second Escape must close Preferences once the popup is gone");

        // 3. Keyboard shortcuts from "Search shortcuts".
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.app.ui.shortcuts_panel = true;
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (_, search) =
            tree.nodes.iter().find(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Search shortcuts")).expect("Search shortcuts input");
        h.click(crate::plugins_browse_tests::centre(search));
        h.frames(2);
        h.frame(vec![Event::Text("copy".into())]);
        h.frames(1);
        h.frame(escape());
        assert!(!h.app.ui.shortcuts_panel, "one Escape must close Keyboard shortcuts from Search shortcuts");
    }

    #[test]
    fn accesskit_set_value_on_grid_slider_field_rounds_to_hundredths() {
        use egui::accesskit::{Action, ActionData, ActionRequest, Role};

        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        h.preferences_showing("Size");
        h.skip(0.5);
        h.frames(3);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (field_id, _) = tree.nodes.iter().find(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Size")).expect("Size field");
        let request = ActionRequest {
            action: Action::SetValue,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: *field_id,
            data: Some(ActionData::NumericValue(1.234)),
        };
        h.frame(vec![Event::AccessKitActionRequest(request)]);
        h.frames(2);
        assert_eq!(h.app.session.prefs.board_grid.size, 1.23, "AccessKit SetValue must round grid slider values to hundredths");
    }

    #[test]
    fn rtl_wrapped_caption_keeps_horizontal_alignment_on_hover() {
        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        app.ui.mirrored = true;
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let note = "Wrapped Latin import note with a short last line here";
        let mut run = |events: Vec<Event>| {
            app.before_input(&ctx);
            let mut rect = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(140.0);
                    rect = ui.add(super::Caption::new(note).wrap()).rect;
                });
            });
            out.textures_delta.clear();
            (rect, out.shapes)
        };
        let (rect, idle_shapes) = run(vec![]);
        let (_, hovered_shapes) = run(vec![Event::PointerMoved(rect.center())]);
        let last_row_right = |shapes: &[egui::epaint::ClippedShape]| {
            let shown = painted(shapes, note);
            let [(_, galley, pos)] = shown.as_slice() else { panic!("expected one painted caption") };
            assert!(galley.rows.len() > 1, "note must wrap onto multiple lines");
            let last = galley.rows.last().unwrap();
            pos.x + last.pos.x + last.size.x
        };
        let at_rest = last_row_right(&idle_shapes);
        let at_hover = last_row_right(&hovered_shapes);
        assert!((at_rest - at_hover).abs() < 1.0, "RTL wrapped caption jumped sideways on hover: rest={at_rest}, hover={at_hover}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn hidden_chat_spinners_do_not_request_repaints() {
        use crate::chat::{Entry, ToolState};
        use std::time::Duration;

        let (mut h, _) = Harness::new();
        h.app.ui.left_tab = crate::LeftTab::Agent;
        h.app.ui.left_collapsed = false;
        h.app.chat.entries.push(Entry::Tool {
            title: "Running tool".into(),
            step_title: None,
            label: String::new(),
            summary: String::new(),
            step_summary: None,
            raw: String::new(),
            state: ToolState::Running,
            layers: Vec::new(),
        });
        for i in 0..40 {
            h.app.chat.entries.push(Entry::Assistant(format!("Paragraph {i}: a long enough message so the conversation overflows the scroll area.")));
        }
        h.app.chat.running = true;
        // Settle initial layout and scroll to the top so the bottom "Working…" spinner is offscreen,
        // and verify scrolling to the middle hides both the top running tool spinner and bottom spinner.
        h.frames(4);
        let chat_pos = egui::pos2(120.0, 260.0);
        // Scroll up well past the bottom so "Working…" is offscreen, then scroll down slightly so row 0 is also offscreen.
        let scroll = |dy: f32| {
            vec![
                Event::PointerMoved(chat_pos),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Wheel,
                    delta: egui::vec2(0.0, dy),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        // Scroll up from the bottom (`stick_to_bottom`) to the middle of the history, hiding both spinners.
        for _ in 0..6 {
            h.frame(scroll(220.0));
        }
        h.skip(0.5);
        h.frames(2);
        let hidden = h.frame_output(vec![]).viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(hidden > Duration::from_secs(10), "hidden chat spinners must not keep requesting repaints: {hidden:?}");

        // Scroll back down to the bottom so the "Working…" spinner is visible again and animates.
        for _ in 0..10 {
            h.frame(scroll(-220.0));
        }
        h.frames(1);
        let visible = h.frame_output(vec![]).viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        assert!(visible < Duration::from_millis(100), "visible chat spinner should still animate: {visible:?}");
    }

    #[test]
    fn nudge_amounts_are_plain_at_rest_and_both_editable_by_keyboard() {
        let (mut h, _) = Harness::new();
        h.ctx.enable_accesskit();
        let shapes = h.preferences_showing("Nudge amount");
        let row = text_center(&shapes, "Nudge amount");
        let value = |label: &str| {
            crate::live_tests::texts(&shapes)
                .into_iter()
                .map(|(text, pos, size)| (text, pos + size * 0.5))
                .find(|(text, p)| text == label && (p.y - row.y).abs() < 2.0)
                .expect("nudge value")
                .1
        };
        let small = value("1");
        let big = value("10");
        let height = h.ctx.global_style().spacing.interact_size.y;
        for pos in [small, big] {
            assert!(
                !shapes.iter().any(|s| {
                    matches!(s, egui::Shape::Rect(r) if r.rect.contains(pos) && r.rect.height() <= height && r.fill != egui::Color32::TRANSPARENT)
                }),
                "only the focused amount has a field background"
            );
        }
        let assert_focused_amount = |h: &mut Harness, name: &str| {
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
            let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focused amount");
            assert_eq!(node.role(), egui::accesskit::Role::SpinButton);
            assert_eq!(node.label(), Some(name));
        };
        h.click(small);
        assert_focused_amount(&mut h, "Nudge amount, Small");
        let press =
            |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        h.frame(vec![Event::Text("2.5".into())]);
        h.frame(press(egui::Key::Tab).into());
        assert_focused_amount(&mut h, "Nudge amount, Large");
        h.frame(vec![Event::Text("25".into())]);
        h.frame(press(egui::Key::Enter).into());
        h.frames(2);
        assert_eq!((h.app.session.prefs.nudge_small, h.app.session.prefs.nudge_big), (2.5, 25.0));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn labeled_checkbox_toggles_from_label_click_and_keeps_one_tab_stop() {
        use super::EditorUi as _;
        use egui::accesskit::Role;

        for dark in [false, true] {
            let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
            app.session.prefs.theme = if dark { "dark" } else { "light" }.into();
            app.ui.dark = dark;
            let ctx = crate::framework::headless_context();
            ctx.enable_accesskit();
            crate::theme::apply(&ctx, if dark { crate::theme::Tokens::dark() } else { crate::theme::Tokens::light() });
            let mut first = false;
            let mut second = false;
            let mut time = 0.0_f64;
            let mut run = |events: Vec<Event>| {
                time += 0.25;
                app.before_input(&ctx);
                let mut r1 = egui::Rect::NOTHING;
                let input = egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 120.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    r1 = ui.check(&mut first, "First option").rect;
                    ui.check(&mut second, "Second option");
                });
                out.textures_delta.clear();
                (r1, first, crate::live_tests::flat(&out.shapes), out.platform_output.accesskit_update)
            };
            let box_visual = |shapes: &[egui::Shape], r1: egui::Rect| -> Vec<(egui::Color32, egui::Color32)> {
                let box_area = egui::Rect::from_min_size(r1.min, egui::vec2(24.0, r1.height())).expand(2.0);
                shapes
                    .iter()
                    .filter_map(|s| match s {
                        egui::Shape::Rect(r) if box_area.contains_rect(r.rect) && r.rect.width() >= 10.0 => Some((r.fill, r.stroke.color)),
                        _ => None,
                    })
                    .collect()
            };
            let _ = run(vec![]);
            let (r1, _, idle_shapes, _) = run(vec![Event::PointerMoved(egui::pos2(290.0, 110.0))]);
            let label_pos = egui::pos2(r1.max.x - 8.0, r1.center().y);
            assert!(label_pos.x > r1.min.x + 24.0, "label hit point must lie on the label text, not the box: {r1:?}");
            run(vec![Event::PointerMoved(label_pos)]);
            let (_, _, hovered_shapes, _) = run(vec![]);
            run(vec![Event::PointerButton { pos: label_pos, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
            let (_, _, pressed_shapes, _) = run(vec![]);
            let idle_box = box_visual(&idle_shapes, r1);
            let hovered_box = box_visual(&hovered_shapes, r1);
            let pressed_box = box_visual(&pressed_shapes, r1);
            assert!(!idle_box.is_empty(), "dark={dark}: expected checkbox well shape");
            assert_ne!(hovered_box, idle_box, "dark={dark}: hovering the checkbox label must change the box visual state");
            assert_ne!(pressed_box, hovered_box, "dark={dark}: pressing the checkbox label must show pressed feedback on the box");
            assert_ne!(pressed_box, idle_box, "dark={dark}: pressing the checkbox label must differ from idle");

            let (_, toggled, _, _) =
                run(vec![Event::PointerButton { pos: label_pos, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
            assert!(toggled, "dark={dark}: clicking the checkbox label must toggle the checkbox");

            // Tab reaches the first checkbox, and a single further Tab lands directly on the second
            // checkbox (proving one Tab stop per checkbox with no phantom label stop).
            let press =
                |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
            run(press(egui::Key::Tab).into());
            let (_, _, _, tree) = run(vec![]);
            let tree = tree.expect("AccessKit tree");
            let (_, focused_first) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focused first checkbox");
            assert_eq!((focused_first.role(), focused_first.label()), (Role::CheckBox, Some("First option")));

            run(press(egui::Key::Tab).into());
            let (_, _, _, tree) = run(vec![]);
            let tree = tree.expect("AccessKit tree");
            let (_, focused_second) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focused second checkbox");
            assert_eq!((focused_second.role(), focused_second.label()), (Role::CheckBox, Some("Second option")));
        }
    }

    #[test]
    fn caption_size_lookup_does_not_clone_the_cache() {
        use super::EditorUi as _;
        use std::sync::atomic::Ordering;

        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        // Warm fonts and populate the cache with many entries.
        let mut frame = |draw: &mut dyn FnMut(&mut egui::Ui)| {
            app.before_input(&ctx);
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 120.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, draw);
            out.textures_delta.clear();
        };
        frame(&mut |_| {});
        for i in 0..256u64 {
            super::store_caption_size(&ctx, (i, 12, 200.0_f32.to_bits()), egui::vec2(80.0, 14.0));
        }
        let id = egui::Id::unique("figcraft.controls.caption_sizes");
        let clones = ctx.data_mut(|d| {
            let cache: &mut super::CaptionSizeCache = d.get_temp_mut_or_insert_with(id, || panic!("caption cache should already exist"));
            std::sync::Arc::clone(&cache.clones)
        });
        assert_eq!(clones.load(Ordering::Relaxed), 0, "populating the cache must not clone it");

        for round in 0..4 {
            for i in 0..256u64 {
                assert_eq!(super::lookup_caption_size(&ctx, (i, 12, 200.0_f32.to_bits())), Some(egui::vec2(80.0, 14.0)), "round {round} key {i}");
            }
        }
        // Also exercise repeated visible + offscreen captions across multiple frames.
        for _ in 0..4 {
            frame(&mut |ui| {
                egui::ScrollArea::vertical().max_height(80.0).show(ui, |ui| {
                    for i in 0..24 {
                        ui.caption(format!("Cached caption row {i}"));
                    }
                });
            });
        }
        assert_eq!(clones.load(Ordering::Relaxed), 0, "repeated caption size lookups must never clone the cache map");
    }

    #[test]
    fn page_context_menu_items_paint_hover_fill_in_both_themes() {
        use serde_json::json;

        for theme in ["light", "dark"] {
            let (mut h, _) = Harness::new();
            h.app.session.prefs.theme = theme.into();
            h.app.session.execute("page.add", &json!({"name": "Second Page"})).unwrap();
            h.app.ui.left_tab = crate::LeftTab::File;
            h.app.ui.left_collapsed = false;
            h.app.ui.pages_open = true;
            let shapes = h.frames(4);
            let page_pos = text_center(&shapes, "Second Page");
            // Open the page context menu via right-click.
            h.frame(vec![
                Event::PointerMoved(page_pos),
                Event::PointerButton { pos: page_pos, button: PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE },
            ]);
            h.frame(vec![Event::PointerButton { pos: page_pos, button: PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE }]);
            // Settle popup fade-in with pointer away from all menu rows.
            let away = egui::pos2(1400.0, 850.0);
            for _ in 0..30 {
                h.frame(vec![Event::PointerMoved(away)]);
            }
            let t = crate::theme::Tokens::get(&h.ctx);
            let has_hover_fill = |shapes: &[egui::Shape], pos: egui::Pos2| {
                shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.rect.contains(pos) && r.fill == t.menu_hover))
            };
            let idle_shapes = crate::live_tests::flat(&h.frame_output(vec![]).shapes);
            for label in ["Rename page", "Duplicate page", "Copy link to page", "Set as opening page", "Delete page"] {
                let pos = text_center(&idle_shapes, label);
                assert!(!has_hover_fill(&idle_shapes, pos), "{theme}: {label} must not show hover fill when pointer is away");
                let hovered_shapes = crate::live_tests::flat(&h.frame_output(vec![Event::PointerMoved(pos)]).shapes);
                assert!(has_hover_fill(&hovered_shapes, pos), "{theme}: hovering {label} must paint menu_hover fill");
            }
        }
    }

    #[test]
    fn wrapped_caption_in_vertical_centered_stays_centered_at_rest_and_hovered() {
        use super::EditorUi as _;

        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let note = "You edited the file while the agent worked, so Undo answer is off for this turn.";
        let container_w = 180.0;
        let mut run = |events: Vec<Event>| {
            app.before_input(&ctx);
            let mut rect = egui::Rect::NOTHING;
            let mut container = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.allocate_ui(egui::vec2(container_w, 160.0), |ui| {
                    container = ui.max_rect();
                    ui.vertical_centered(|ui| {
                        rect = ui.caption(egui::RichText::new(note).font(crate::theme::regular(10.5))).rect;
                    });
                });
            });
            out.textures_delta.clear();
            (container, rect, out.shapes)
        };
        let _ = run(vec![]);
        let (container, rect, idle_shapes) = run(vec![]);
        let (_, _, hovered_shapes) = run(vec![Event::PointerMoved(rect.center())]);

        let row_centers = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(f32, f32)> {
            let shown = painted(shapes, note);
            let [(_, galley, pos)] = shown.as_slice() else { panic!("expected one painted caption, got {}", shown.len()) };
            assert!(galley.rows.len() >= 2, "note must wrap onto at least two lines");
            galley.rows.iter().map(|row| (pos.x + row.rect().center().x, row.size.x)).collect()
        };
        let expected_cx = container.center().x;
        let idle = row_centers(&idle_shapes);
        let hovered = row_centers(&hovered_shapes);
        assert_eq!(idle.len(), hovered.len());
        // Verify lines have meaningfully different widths so centering is actually tested.
        assert!((idle[0].1 - idle.last().unwrap().1).abs() > 20.0, "expected unequal wrapped line widths: {idle:?}");
        for (idx, ((cx_idle, _), (cx_hover, _))) in idle.iter().zip(&hovered).enumerate() {
            assert!((cx_idle - expected_cx).abs() < 1.5, "line {idx} at rest must be centered around {expected_cx}, got {cx_idle}");
            assert!((cx_hover - expected_cx).abs() < 1.5, "line {idx} while hovered must be centered around {expected_cx}, got {cx_hover}");
            assert!((cx_idle - cx_hover).abs() < 0.5, "line {idx} shifted horizontally on hover: rest={cx_idle}, hover={cx_hover}");
        }
    }

    #[test]
    fn wrapped_caption_does_not_shift_vertically_on_hover() {
        use super::EditorUi as _;

        let note = "This multi-line wrapped caption spans several lines so any line-height mismatch between idle, hovered and clickable states accumulates visibly on the final line.";
        for ppp in [1.0, 2.0] {
            for size in [11.0, 12.0] {
                let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
                let ctx = crate::framework::headless_context();
                ctx.set_pixels_per_point(ppp);
                crate::theme::apply(&ctx, crate::theme::Tokens::light());
                let font = crate::theme::regular(size);
                let mut run = |events: Vec<Event>| {
                    app.before_input(&ctx);
                    let mut caption_rect = egui::Rect::NOTHING;
                    let mut click_rect = egui::Rect::NOTHING;
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 500.0))),
                        events,
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(150.0);
                            caption_rect = ui.add(super::Caption::new(egui::RichText::new(note).font(font.clone())).wrap()).rect;
                            ui.add_space(8.0);
                            click_rect = ui.caption_with_sense(egui::RichText::new(note).font(font.clone()), egui::Sense::click()).rect;
                        });
                    });
                    out.textures_delta.clear();
                    (caption_rect, click_rect, out.shapes)
                };
                let _ = run(vec![]);
                let (rect, click_rect, idle_shapes) = run(vec![Event::PointerMoved(egui::pos2(390.0, 490.0))]);
                let (_, _, hovered_shapes) = run(vec![Event::PointerMoved(rect.center())]);

                let last_line_offsets = |shapes: &[egui::epaint::ClippedShape]| -> Vec<f32> {
                    painted(shapes, note)
                        .into_iter()
                        .map(|(_, galley, pos)| {
                            assert!(galley.rows.len() >= 4, "expected wrapped caption with at least 4 lines");
                            pos.y + galley.rows.last().unwrap().pos.y
                        })
                        .collect()
                };
                let idle_ys = last_line_offsets(&idle_shapes);
                let hovered_ys = last_line_offsets(&hovered_shapes);
                assert_eq!(idle_ys.len(), 2);
                assert_eq!(hovered_ys.len(), 2);
                assert!(
                    (idle_ys[0] - hovered_ys[0]).abs() < 0.01,
                    "ppp={ppp}, size={size}: wrapped caption last line shifted vertically on hover: rest={}, hover={}",
                    idle_ys[0],
                    hovered_ys[0]
                );
                let regular_rel = idle_ys[0] - rect.top();
                let clickable_rel = idle_ys[1] - click_rect.top();
                assert!(
                    (regular_rel - clickable_rel).abs() < 0.01,
                    "ppp={ppp}, size={size}: clickable wrapped caption must share the same line layout: regular={regular_rel}, clickable={clickable_rel}"
                );
            }
        }
    }

    #[test]
    fn long_variant_name_wraps_inside_narrow_choice_list() {
        use super::EditorUi as _;

        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let short_name = "Default";
        let long_name = "Size=Large, State=Hover, Type=Primary, Icon=True, Emphasis=High, Placement=Leading";
        let mut selected = 0usize;
        let list_w = 320.0;
        let mut run = |events: Vec<Event>| {
            app.before_input(&ctx);
            let mut short_rect = egui::Rect::NOTHING;
            let mut long_rect = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.set_max_width(list_w);
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    short_rect = ui.choose(&mut selected, 0, short_name).rect;
                    long_rect = ui.choose(&mut selected, 1, long_name).rect;
                });
            });
            out.textures_delta.clear();
            (short_rect, long_rect, out.shapes)
        };
        let _ = run(vec![]);
        let (short_rect, long_rect, shapes) = run(vec![]);
        assert!(long_rect.width() <= list_w + 0.5, "long variant choice must fit within {list_w} pt: {long_rect:?}");
        assert!(
            long_rect.height() > short_rect.height() + 4.0,
            "wrapped variant choice must grow taller than a single-line choice: short={short_rect:?}, long={long_rect:?}"
        );
        let shown = painted(&shapes, long_name);
        let [(_, galley, _)] = shown.as_slice() else { panic!("expected painted long variant label") };
        assert!(galley.rows.len() > 1, "long variant label must wrap onto multiple lines");
        assert!(!galley.elided, "wrapped variant label must not be truncated with an ellipsis");

        // Clicking the wrapped variant selects it.
        let pos = long_rect.center();
        run(vec![
            Event::PointerMoved(pos),
            Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        run(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        assert_eq!(selected, 1, "clicking a wrapped variant choice must select it");
    }

    #[test]
    fn non_selectable_caption_ignores_drag_selection_and_keeps_accesskit_text() {
        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let label = "Non-selectable table cell value";
        let mut run = |events: Vec<Event>| {
            app.before_input(&ctx);
            let mut rect = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 120.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                rect = ui.add(super::Caption::new(label).selectable(false)).rect;
            });
            out.textures_delta.clear();
            (rect, out)
        };
        let _ = run(vec![]);
        let (rect, out) = run(vec![]);
        let tree = out.platform_output.accesskit_update.expect("AccessKit tree");
        assert!(
            tree.nodes.iter().any(|(_, n)| n.label() == Some(label) || n.value() == Some(label)),
            "non-selectable caption must remain readable in AccessKit"
        );
        let from = egui::pos2(rect.left() + 4.0, rect.center().y);
        let to = egui::pos2(rect.right() - 4.0, rect.center().y);
        run(vec![Event::PointerMoved(from)]);
        run(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
        run(vec![Event::PointerMoved(to)]);
        run(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        let (_, copy_out) = run(vec![Event::Copy]);
        let copied: Vec<_> = copy_out
            .platform_output
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                OutputCommand::CopyText(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(copied.is_empty(), "dragging across a non-selectable caption must not select or copy text, got {copied:?}");
    }

    #[test]
    fn wrapped_note_in_justified_menu_keeps_glyph_positions_on_hover() {
        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let note = "Plays on this computer while the timer runs; others choose their own.";
        let mut run = |events: Vec<Event>| {
            app.before_input(&ctx);
            let mut rect = egui::Rect::NOTHING;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.allocate_ui_with_layout(egui::vec2(260.0, 160.0), egui::Layout::top_down_justified(egui::Align::LEFT), |ui| {
                    let t = crate::theme::Tokens::get(ui.ctx());
                    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(crate::widgets::PAD as i8, 6)).show(ui, |ui| {
                        rect = ui
                            .add(super::Caption::new(egui::RichText::new(note).font(crate::theme::regular(11.0)).color(t.text_secondary)).wrap())
                            .rect;
                    });
                });
            });
            out.textures_delta.clear();
            (rect, out.shapes)
        };
        let _ = run(vec![]);
        let (rect, idle_shapes) = run(vec![Event::PointerMoved(egui::pos2(390.0, 190.0))]);
        let (_, hovered_shapes) = run(vec![Event::PointerMoved(rect.center())]);

        let glyph_positions = |shapes: &[egui::epaint::ClippedShape]| -> Vec<(char, f32, f32)> {
            let shown = painted(shapes, note);
            let [(_, galley, pos)] = shown.as_slice() else { panic!("expected one painted note, got {}", shown.len()) };
            assert!(galley.rows.len() >= 2, "note must wrap onto multiple lines inside a 260 pt menu");
            let mut out = Vec::new();
            for row in &galley.rows {
                for g in &row.glyphs {
                    out.push((g.chr, pos.x + row.pos.x + g.pos.x, pos.y + row.pos.y + g.pos.y));
                }
            }
            out
        };
        let idle = glyph_positions(&idle_shapes);
        let hovered = glyph_positions(&hovered_shapes);
        assert_eq!(idle.len(), hovered.len());
        for (idx, ((c1, x1, y1), (c2, x2, y2))) in idle.iter().zip(&hovered).enumerate() {
            assert_eq!(c1, c2);
            assert!(
                (x1 - x2).abs() < 0.01 && (y1 - y2).abs() < 0.01,
                "glyph {idx} ({c1:?}) shifted in justified menu on hover: rest=({x1}, {y1}), hover=({x2}, {y2})"
            );
        }
    }

    #[test]
    fn releasing_a_slider_at_the_same_value_does_not_report_changed() {
        use egui::accesskit::Role;

        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let mut value = 1.0_f64;
        let mut time = 0.0_f64;
        let mut run = |events: Vec<Event>| {
            time += 1.0 / 60.0;
            app.before_input(&ctx);
            let mut changed = false;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 120.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.horizontal(|ui| {
                    changed = super::slider(ui, "Size", &mut value, 0.25..=4.0).changed();
                });
            });
            out.textures_delta.clear();
            (changed, value, out.platform_output.accesskit_update)
        };
        let _ = run(vec![]);
        let (_, _, tree) = run(vec![]);
        let tree = tree.expect("AccessKit tree");
        let (_, node) = tree.nodes.iter().find(|(_, n)| n.role() == Role::Slider && n.label() == Some("Size")).expect("Size slider");
        let b = node.bounds().unwrap();
        let track = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let p0 = egui::pos2(track.min.x + track.width() * 0.3, track.center().y);
        let p1 = egui::pos2(track.min.x + track.width() * 0.75, track.center().y);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };

        let _ = run(vec![Event::PointerMoved(p0)]);
        let _ = run(vec![button(p0, true)]);
        let (moved_changed, moved_val, _) = run(vec![Event::PointerMoved(p1)]);
        assert!(moved_changed, "dragging the slider to a new position must report changed()");
        assert!(moved_val > 1.5, "slider value should advance on drag: {moved_val}");

        // Releasing at the exact same pointer position must not report changed() a second time.
        let (release_changed, release_val, _) = run(vec![button(p1, false)]);
        assert_eq!(release_val, moved_val);
        assert!(!release_changed, "releasing a slider without changing its rounded value must not report changed()");
    }

    #[test]
    fn virtual_focus_pass_clamps_nested_scroll_targets_to_row_bounds() {
        use egui::accesskit::{Action as AkAction, ActionRequest, TreeId};

        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());

        let viewport_h = 200.0_f32;
        let row_rect_out = std::cell::Cell::new(egui::Rect::NOTHING);
        let h_target_y_out = std::cell::Cell::new(egui::Rangef::NOTHING);
        let mut time = 0.0_f64;

        let mut run = |outer_offset: Option<f32>, events: Vec<Event>| {
            time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, viewport_h))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let mut outer = egui::ScrollArea::vertical().id_salt("vfp_outer").auto_shrink([false, false]);
                if let Some(y) = outer_offset {
                    outer = outer.vertical_scroll_offset(y);
                }
                outer.show(ui, |ui| {
                    ui.set_width(240.0);
                    let scope = ui.scope_id();
                    let mut focus = super::VirtualFocusPass::begin(ui, scope.with("focus"));

                    // Row 0: a plain nested vertical ScrollArea (without show_nested_scroll_area)
                    // whose far-down button lies completely below the row's fallback_rect.
                    let start0 = focus.begin_row(ui);
                    let y0 = ui.cursor().min.y;
                    let x0 = ui.cursor().min.x;
                    egui::ScrollArea::vertical().id_salt("vfp_nested_v").max_height(80.0).show(ui, |ui| {
                        for idx in 0..24 {
                            let resp = ui.add(super::Action::new(format!("Nested item {idx}")).id(scope.with(("nested-v", idx))));
                            crate::a11y::button(&resp, &format!("Nested item {idx}"));
                        }
                    });
                    let rect0 = egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x0 + 240.0, ui.cursor().min.y));
                    row_rect_out.set(rect0);
                    focus.end_row(ui, 0, start0, rect0);

                    // Row 1: tall row containing a horizontally scrolled nested ScrollArea near its bottom.
                    let start1 = focus.begin_row(ui);
                    let y1 = ui.cursor().min.y;
                    ui.allocate_space(egui::vec2(240.0, 500.0));
                    egui::ScrollArea::horizontal().id_salt("vfp_nested_h").horizontal_scroll_offset(0.0).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.allocate_space(egui::vec2(600.0, 20.0));
                            let resp = ui.add(super::Action::new("Far right action").id(scope.with("nested-h-right")));
                            crate::a11y::button(&resp, "Far right action");
                            h_target_y_out.set(resp.rect.y_range());
                        });
                    });
                    let rect1 = egui::Rect::from_min_max(egui::pos2(x0, y1), egui::pos2(x0 + 240.0, ui.cursor().min.y));
                    focus.end_row(ui, 1, start1, rect1);

                    // Trailing space so an unclamped ScrollIntoView/Focus rect could scroll completely past Row 0.
                    ui.allocate_space(egui::vec2(240.0, 800.0));
                    focus.finish(ui);
                });
            });
            out.textures_delta.clear();
            out
        };

        let _ = run(Some(0.0), vec![]);
        let initial = run(Some(0.0), vec![]);
        let tree = initial.platform_output.accesskit_update.expect("initial tree");
        let deep_v_id = tree.nodes.iter().find(|(_, n)| n.label() == Some("Nested item 23")).expect("nested item 23").0;
        let far_h_id = tree.nodes.iter().find(|(_, n)| n.label() == Some("Far right action")).expect("far right action").0;

        // 1. ScrollIntoView on deep vertical item outside Row 0's fallback_rect must keep Row 0 visible (not scroll past it).
        let _ = run(
            None,
            vec![Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::ScrollIntoView,
                target_tree: TreeId::ROOT,
                target_node: deep_v_id,
                data: None,
            })],
        );
        let _ = run(None, vec![]);
        let _ = run(None, vec![]);
        let settled_row0 = row_rect_out.get();
        assert!(
            settled_row0.max.y > 0.0 && settled_row0.min.y < viewport_h,
            "ScrollIntoView on a vertically overflowing nested widget must keep its row visible in [0, {viewport_h}], got {settled_row0:?}"
        );

        // 2. Focus on deep vertical item must likewise clamp to Row 0 and never scroll past it.
        let _ = run(Some(0.0), vec![]);
        let _ = run(
            None,
            vec![Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::Focus,
                target_tree: TreeId::ROOT,
                target_node: deep_v_id,
                data: None,
            })],
        );
        let _ = run(None, vec![]);
        let _ = run(None, vec![]);
        let focused_row0 = row_rect_out.get();
        assert!(
            focused_row0.max.y > 0.0 && focused_row0.min.y < viewport_h,
            "Focus on a vertically overflowing nested widget must keep its row visible in [0, {viewport_h}], got {focused_row0:?}"
        );

        // 3. ScrollIntoView on a horizontally clipped widget inside tall Row 1 must preserve its Y range
        //    and scroll the outer pane to the bottom of Row 1 rather than falling back to the top of Row 1.
        let _ = run(Some(0.0), vec![]);
        let _ = run(
            None,
            vec![Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::ScrollIntoView,
                target_tree: TreeId::ROOT,
                target_node: far_h_id,
                data: None,
            })],
        );
        let _ = run(None, vec![]);
        let _ = run(None, vec![]);
        let h_y = h_target_y_out.get();
        assert!(
            h_y.min >= 0.0 && h_y.max <= viewport_h,
            "ScrollIntoView on a horizontally clipped widget must reveal its vertical band inside [0, {viewport_h}], got {h_y:?}"
        );
    }
}
