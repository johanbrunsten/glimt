//! UI-side state of one document: its worker, the reading view, the tile
//! cache and the password prompt.

use crate::bookmarks::{self, Renaming};
use crate::look::{self, Look, PageMode};
use crate::panel::Outline;
use crate::search::{Action, Mark, Search};
use crate::selection::{as_query, Drag, Selection, Unit};
use crate::state::StartZoom;
use crate::state::{file_version, Fingerprint};
use crate::strings;
use crate::texts::Texts;
use crate::tiles::{self, TileCache};
use crate::view::{Fit, Motion, Place, Placed, View, ACTUAL_SIZE};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, Sense, Shape,
    Stroke, Vec2,
};
use glimt_core::{
    Action as Target, Area, DocumentWorker, EngineError, Event, FileStamp, Input, Link,
    MuPdfEngine, Quad, RenderJob,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The keys that scroll.
const MOVING: [Key; 9] = [
    Key::Space,
    Key::PageUp,
    Key::PageDown,
    Key::ArrowUp,
    Key::ArrowDown,
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::Home,
    Key::End,
];

/// Whether to show changes step by step. Not if the system says otherwise.
pub fn animated(ctx: &egui::Context) -> bool {
    ctx.global_style().animation_time > 0.0
}

/// How long the zoom must be stable before pages are rendered for it.
/// Meanwhile the existing tiles are stretched.
const ZOOM_DEBOUNCE: Duration = Duration::from_millis(80);
/// Show a page as a blurry preview if it is not sharp within this time.
const PREVIEW_AFTER: Duration = Duration::from_millis(100);
/// Texture data handed to the GPU per frame, at least one tile.
const UPLOAD_PER_FRAME: usize = 24 * 1024 * 1024;
/// Previews are kept ready for this many pages in each direction.
const PREVIEW_PAGES: usize = 6;
/// Text and links are kept for this many pages around the screen.
const NEAR_PAGES: usize = 2;
/// Text and links are fetched when the view has stood still this long.
const STILL: Duration = Duration::from_millis(60);
/// Clicks closer than this belong together.
const MULTI_CLICK: f64 = 0.4;
/// Moving the pointer further than this is dragging, not clicking.
const CLICK_RADIUS: f32 = 4.0;
/// Amber, like the accent. Marks matches on the pages.
const MATCH: Color32 = Color32::from_rgb(0xE8, 0xA3, 0x3D);
/// Selected text. Not the accent colour, which marks matches.
const SELECTED: Color32 = Color32::from_rgba_unmultiplied_const(0x4A, 0x78, 0xB8, 0x55);
/// Points per press of an arrow key.
const ARROW_STEP: f64 = 80.0;
const SCROLLBAR: f32 = 10.0;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The time from "open" to the first page, by stage.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenTiming {
    pub open: Duration,
    /// From opened to ready to show.
    pub render: Duration,
}

pub struct PasswordPrompt {
    pub input: String,
    pub retry: bool,
    /// Submitted, waiting for the worker.
    pub submitted: bool,
    pub focus: bool,
}

/// How much of what is on screen has been rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Quality {
    /// Some page has nothing to show yet.
    Blank,
    /// Some page is shown as a preview or stretched.
    Blurry,
    Sharp,
}

/// The latest press of the button on the pages.
struct Press {
    at: egui::Pos2,
    time: f64,
    /// Clicks in a row, this one included.
    clicks: usize,
    moved: bool,
}

/// What is under a right click on the pages.
pub struct Spot {
    pub at: egui::Pos2,
    pub page: usize,
    /// The page has a bookmark.
    pub marked: bool,
    pub link: Option<Target>,
    /// It is on selected text.
    pub selected: bool,
    /// That text, if it is short enough to search for.
    pub query: Option<String>,
}

pub struct Document {
    /// Different for every document opened.
    pub id: u64,
    /// Only a name if it is read from memory: see [`Self::file`].
    pub path: PathBuf,
    in_memory: bool,
    pub name: String,
    pub requested: Instant,
    /// Its place among the tabs of the last session, if it comes from there.
    pub slot: Option<usize>,
    /// Tells this version of the file from others. Known once opened.
    pub stamp: Option<FileStamp>,
    /// Where the reader was the last time, in that version of the file.
    /// Until the reader moves, since page sizes may still change.
    /// The place last time, and which version of the file it was in.
    pub resume: Option<(Fingerprint, Place)>,
    /// The zoom if there is no such place.
    pub start_zoom: StartZoom,
    pub view: Option<View>,
    pub password: Option<PasswordPrompt>,
    pub timing: OpenTiming,
    pub quality: Quality,
    pub search: Search,
    /// The table of contents, once read.
    pub outline: Option<Outline>,
    pub selection: Option<Selection>,
    /// The pages with a bookmark, and its name if it has one.
    pub marks: BTreeMap<usize, String>,
    /// Names of those removed, if they are added again.
    pub old_names: HashMap<usize, String>,
    pub renaming: Option<Renaming>,
    /// An address the reader clicked; the app asks before opening it.
    pub leave: Option<String>,
    texts: Texts,
    links: HashMap<usize, Vec<Link>>,
    links_asked: Vec<usize>,
    press: Option<Press>,
    drag: Option<Drag>,
    /// Copy the selection as soon as all of its text is known.
    copying: bool,
    /// When the view last moved.
    moved: Instant,
    /// Another tab is shown.
    suspended: bool,
    /// Thumbnails that the side panel shows in this frame.
    thumbnails: Vec<RenderJob>,
    worker: DocumentWorker,
    opened: Option<Instant>,
    cache: TileCache,
    failed: HashSet<usize>,
    /// Pictures that are not to be inverted, on the pages that have any.
    pictures: HashMap<usize, Vec<Area>>,
    /// The jobs last sent to the worker.
    wanted: Vec<RenderJob>,
    /// Pixels per PDF point that tiles are rendered for. Follows the zoom
    /// with a delay.
    scale: Option<f32>,
    /// Tiles at this scale fill in until new ones are ready.
    old_scale: Option<f32>,
    /// A scale differing from `scale`, and since when.
    pending: Option<(f32, Instant)>,
    /// Distance left to scroll smoothly.
    glide: f64,
    /// A zoom on its way.
    motion: Option<Motion>,
    /// All of the window was sharp at `scale`.
    covered: bool,
    /// +1.0 when last scrolled down, -1.0 when up.
    direction: f64,
    last_y: f64,
    /// Scrollbar thumbs, to be painted on top of the pages.
    thumbs: Vec<(Rect, Color32)>,
}

impl Document {
    /// Starts opening `file` in the background.
    pub fn open(file: PathBuf, ctx: &egui::Context) -> std::io::Result<Self> {
        Self::start(file.clone(), file.into(), ctx)
    }

    /// Starts opening an attachment that only exists in memory.
    pub fn open_attachment(
        name: &str,
        contents: Vec<u8>,
        ctx: &egui::Context,
    ) -> std::io::Result<Self> {
        let mut doc = Self::start(name.into(), Input::Memory(contents), ctx)?;
        doc.in_memory = true;
        Ok(doc)
    }

    /// The file it is read from, if any.
    pub fn file(&self) -> Option<&Path> {
        (!self.in_memory).then_some(&*self.path)
    }

    /// Where the document can be opened again. `None` for an attachment.
    pub fn saved_at(&self) -> Option<&Path> {
        self.file().filter(|path| !crate::drops::is_temporary(path))
    }

    fn start(path: PathBuf, input: Input, ctx: &egui::Context) -> std::io::Result<Self> {
        let requested = Instant::now();
        let ctx = ctx.clone();
        let worker = DocumentWorker::spawn(MuPdfEngine, input, move || ctx.request_repaint())?;
        Ok(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            name: file_name(&path),
            path,
            in_memory: false,
            requested,
            slot: None,
            stamp: None,
            resume: None,
            start_zoom: StartZoom::Width,
            view: None,
            password: None,
            timing: OpenTiming::default(),
            quality: Quality::Blank,
            search: Search::default(),
            outline: None,
            selection: None,
            marks: BTreeMap::new(),
            old_names: HashMap::new(),
            renaming: None,
            leave: None,
            texts: Texts::default(),
            links: HashMap::new(),
            links_asked: Vec::new(),
            press: None,
            drag: None,
            copying: false,
            moved: requested,
            suspended: false,
            thumbnails: Vec::new(),
            worker,
            opened: None,
            cache: TileCache::default(),
            failed: HashSet::new(),
            pictures: HashMap::new(),
            wanted: Vec::new(),
            scale: None,
            old_scale: None,
            pending: None,
            glide: 0.0,
            motion: None,
            covered: false,
            direction: 1.0,
            last_y: 0.0,
            thumbs: Vec::new(),
        })
    }

    /// The pages for a printer, also after the tab has been closed.
    pub fn printer(&self) -> std::io::Result<glimt_core::PagePrinter> {
        self.worker.printer()
    }

    /// Handles worker events. `Err` means the document could not be opened.
    pub fn poll(&mut self, ctx: &egui::Context) -> Result<(), EngineError> {
        self.copy_when_known(ctx);
        let mut uploaded = 0;
        while uploaded < UPLOAD_PER_FRAME {
            let Some(event) = self.worker.try_event() else {
                return Ok(());
            };
            match event {
                Event::NeedsPassword { retry } => {
                    self.password = Some(PasswordPrompt {
                        input: String::new(),
                        retry,
                        submitted: false,
                        focus: true,
                    });
                }
                Event::Opened {
                    page_count,
                    first_size,
                    took,
                    stamp,
                } => {
                    self.password = None;
                    self.opened = Some(Instant::now());
                    self.timing.open = took;
                    self.stamp = stamp;
                    // A changed file starts from the beginning.
                    let version = self
                        .path
                        .to_str()
                        .zip(stamp)
                        .map(|(p, s)| file_version(p, s));
                    self.resume = self.resume.filter(|(v, _)| Some(*v) == version);
                    let view = self.view.insert(View::new(page_count, first_size));
                    view.room = crate::view::ROOM;
                    if let Some((_, place)) = self.resume {
                        view.restore(place);
                    } else {
                        match self.start_zoom {
                            StartZoom::Width => {}
                            StartZoom::Page => view.set_fit(Fit::Page),
                            StartZoom::Actual => view.zoom_to_start(),
                        }
                    }
                }
                Event::Sizes { first, sizes } => {
                    if let Some(view) = &mut self.view {
                        view.set_sizes(first, &sizes);
                        if let Some((_, place)) = self.resume {
                            view.restore(place);
                            // The sizes that matter are known now.
                            if place.page < first + sizes.len() {
                                self.resume = None;
                            }
                        }
                    }
                }
                Event::Rendered { job, image, .. } => {
                    uploaded += tiles::bytes(&job);
                    self.cache.insert(ctx, job, &image);
                }
                Event::Pictures { page, areas } => {
                    if let Some(view) = &self.view {
                        let areas = look::keep_pictures(areas, view.size(page));
                        if !areas.is_empty() {
                            self.pictures.insert(page, areas);
                        }
                    }
                }
                Event::PageFailed { page, error } => {
                    eprintln!(
                        "glimt: page {} of {}: {error}",
                        page + 1,
                        self.path.display()
                    );
                    self.failed.insert(page);
                }
                Event::Text { page, text } => self.texts.receive(page, text),
                Event::Links { page, links } => {
                    self.links_asked.retain(|p| *p != page);
                    self.links.insert(page, links);
                }
                Event::Outline { items, .. } => self.outline = Some(Outline::new(items)),
                Event::Indexed { text, .. } => self.search.indexed = Some(text),
                Event::Search(progress) => {
                    let pages = self.page_count();
                    self.search.receive(progress, pages);
                }
                Event::Failed(error) => return Err(error),
            }
        }
        // More may be waiting.
        ctx.request_repaint();
        Ok(())
    }

    pub fn page_count(&self) -> usize {
        self.view.as_ref().map_or(0, View::page_count)
    }

    /// Whether to show the document: when its first screen is sharp, or
    /// blurry if sharp takes too long.
    pub fn is_ready(&mut self, ctx: &egui::Context) -> bool {
        let Some(opened) = self.opened else {
            return false;
        };
        let waited = opened.elapsed();
        let ready = match self.quality {
            Quality::Sharp => true,
            Quality::Blurry => waited >= PREVIEW_AFTER,
            Quality::Blank => false,
        };
        if ready {
            self.timing.render = waited;
        } else if let Some(wait) = PREVIEW_AFTER.checked_sub(waited) {
            ctx.request_repaint_after(wait);
        }
        ready
    }

    pub fn submit_password(&mut self) {
        if let Some(prompt) = &mut self.password {
            prompt.submitted = true;
            self.worker
                .submit_password(std::mem::take(&mut prompt.input));
        }
    }

    /// Texture memory in use.
    pub fn texture_bytes(&self) -> usize {
        self.cache.bytes()
    }

    /// Pictures on a page that keep their colours when it is inverted.
    pub fn pictures(&self, page: usize) -> &[Area] {
        self.pictures.get(&page).map_or(&[], Vec::as_slice)
    }

    /// Ends a zoom that is on its way.
    fn settle(&mut self) {
        if let (Some(motion), Some(view)) = (self.motion.take(), &mut self.view) {
            view.set_position(motion.end);
        }
    }

    /// Changes the zoom, to be shown step by step.
    fn glide_zoom(&mut self, change: impl FnOnce(&mut View)) {
        self.resume = None;
        let Some(view) = &mut self.view else { return };
        let shown = view.position();
        // The next step counts from where the last one ends.
        let before = self.motion.take();
        if let Some(motion) = &before {
            view.set_position(motion.end);
        }
        change(view);
        if view.position() != shown {
            self.motion = Some(view.motion_from(shown, before));
            // What is sharp now fills in on the way.
            if self.covered {
                self.old_scale = self.scale;
            }
        }
    }

    /// Scrolls to the next or previous page.
    pub fn turn_page(&mut self, down: bool) {
        self.settle();
        self.resume = None;
        if let Some(view) = &self.view {
            self.glide = view.page_step(self.glide, down);
        }
    }

    /// The zoom, or the one it is on its way to.
    pub fn zoom(&self) -> Option<f64> {
        let view = self.view.as_ref()?;
        Some(self.motion.map_or(view.zoom(), |m| m.end.zoom))
    }

    pub fn go_to_page(&mut self, page: usize) {
        self.settle();
        self.glide = 0.0;
        self.resume = None;
        if let Some(view) = &mut self.view {
            view.go_to_page(page);
        }
    }

    pub fn set_fit(&mut self, fit: Fit) {
        self.glide_zoom(|view| view.set_fit(fit));
    }

    /// Opens the search panel, or moves the keyboard back to it.
    pub fn open_search(&mut self) {
        let reopened = !std::mem::replace(&mut self.search.open, true);
        self.search.focus = true;
        if reopened {
            // The last query is still in the field.
            self.search_action(Action::Changed);
        }
    }

    pub fn search_action(&mut self, action: Action) {
        match action {
            Action::Changed => {
                let page = self.view.as_ref().map_or(0, View::current_page);
                self.search.start(&self.worker, page);
            }
            Action::Next => self.search.step(true),
            Action::Previous => self.search.step(false),
            Action::Choose(number) => self.search.choose_clicked(number),
            Action::Close => self.search.close(&self.worker),
            // For the app.
            Action::Everywhere(_) => {}
        }
    }

    /// Goes to the chosen match when its place is known.
    fn reveal_match(&mut self) {
        if self.view.is_none() {
            return;
        }
        let Some((page, quads)) = self.search.take_reveal(&self.texts) else {
            return;
        };
        self.settle();
        let Some(view) = &mut self.view else { return };
        self.glide = 0.0;
        self.resume = None;
        let all = quads
            .iter()
            .map(Quad::bounds)
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        match all {
            Some(area) => view.show_area(page, area),
            None => view.go_to_page(page),
        }
    }

    pub fn follow(&mut self, target: Target) {
        match target {
            Target::Page { page, y: None } => self.go_to_page(page),
            Target::Page { page, y: Some(y) } => {
                self.settle();
                self.glide = 0.0;
                self.resume = None;
                if let Some(view) = &mut self.view {
                    view.go_to_place(page, y);
                }
            }
            Target::Uri(uri) => self.leave = Some(uri),
        }
    }

    /// Goes to an entry in the table of contents.
    pub fn go_to_entry(&mut self, number: usize) {
        let target = self.outline.as_ref().and_then(|o| o.target(number));
        if let Some(target) = target {
            self.follow(target);
        }
    }

    /// Asks for text and links where they are needed.
    fn want_details(&mut self, ctx: &egui::Context) {
        let Some(view) = &self.view else { return };
        let visible = view.visible();
        let near = visible.start.saturating_sub(NEAR_PAGES)
            ..(visible.end + NEAR_PAGES).min(view.page_count());
        let still = match STILL.checked_sub(self.moved.elapsed()) {
            Some(wait) if !wait.is_zero() => {
                ctx.request_repaint_after(wait);
                false
            }
            _ => self.pending.is_none(),
        };

        let reveal = self.search.reveal.map(|(page, _)| page);
        let mut texts: Vec<usize> = reveal.into_iter().collect();
        texts.extend(near.clone().filter(|page| {
            let needed = self.search.open && self.search.has_hits(*page)
                || self.selection.is_some() && visible.contains(page)
                || still && visible.contains(page);
            needed && Some(*page) != reveal
        }));
        self.texts
            .want(&self.worker, texts, |page| near.contains(&page));

        self.links.retain(|page, _| near.contains(page));
        if still {
            let links: Vec<usize> = visible.filter(|p| !self.links.contains_key(p)).collect();
            if links != self.links_asked {
                self.links_asked.clone_from(&links);
                self.worker.want_links(links);
            }
        }
    }

    fn link_at(&self, (page, point): (usize, (f32, f32))) -> Option<&Link> {
        let links = self.links.get(&page)?;
        links.iter().rev().find(|l| l.contains(point))
    }

    /// Where the pages were clicked with the right button, if they were.
    pub fn right_click(&self, ui: &egui::Ui, area: Rect) -> Option<Spot> {
        let response = pages(ui, area);
        let clicked =
            response.secondary_clicked() || response.clicked() && ui.input(is_right_click);
        let at = response.interact_pointer_pos().filter(|_| clicked)?;
        let place = self.view.as_ref()?.page_point(at - area.min);
        let selected = self.is_selected(place);
        Some(Spot {
            at,
            page: place.0,
            marked: self.marks.contains_key(&place.0),
            link: self.link_at(place).map(|l| l.action.clone()),
            selected,
            query: self.selected_text().filter(|_| selected),
        })
    }

    fn is_selected(&self, (page, (x, y)): (usize, (f32, f32))) -> bool {
        let range = self.selection.and_then(|s| s.on_page(page));
        let (Some(range), Some(text)) = (range, self.texts.get(page)) else {
            return false;
        };
        text.quads(range).iter().any(|quad| {
            let (left, top, right, bottom) = quad.bounds();
            // Between two lines is also on them.
            let slack = (bottom - top).min(right - left) * 0.4;
            (left - slack..=right + slack).contains(&x)
                && (top - slack..=bottom + slack).contains(&y)
        })
    }

    /// The selected text as a query. Matches are never on two pages.
    fn selected_text(&self) -> Option<String> {
        let selection = self.selection?;
        let page = *selection.pages().start();
        if *selection.pages().end() != page {
            return None;
        }
        as_query(selection.part(page, &self.texts.get(page)?.text))
    }

    /// Selecting text and following links with the pointer.
    fn point(&mut self, ui: &mut egui::Ui, area: Rect) {
        let response = pages(ui, area);
        let (pressed, at, shift, time, dt) = ui.input(|i| {
            (
                i.pointer.primary_pressed() && !is_right_click(i),
                i.pointer.latest_pos(),
                i.modifiers.shift,
                i.time,
                i.stable_dt.min(0.1),
            )
        });
        let Some(at) = at else { return };
        let Some(view) = &mut self.view else { return };
        let down = response.is_pointer_button_down_on();

        // A quick click can begin and end in the same frame.
        if pressed && (down || response.clicked()) {
            let from = view.page_point(at - area.min);
            let clicks = match &self.press {
                Some(p) if time - p.time < MULTI_CLICK && p.at.distance(at) < CLICK_RADIUS => {
                    p.clicks + 1
                }
                _ => 1,
            };
            self.press = Some(Press {
                at,
                time,
                clicks,
                moved: false,
            });
            self.drag = Some(match self.selection {
                Some(old) if shift => Drag::extend(old.anchor, from),
                _ => Drag::new(from, Unit::of_clicks(clicks)),
            });
            if !shift {
                self.selection = None;
            }
        }

        if let (Some(drag), Some(press)) = (&mut self.drag, &mut self.press) {
            press.moved |= press.at.distance(at) > CLICK_RADIUS;
            if down && press.moved {
                // Outside the window the pages scroll, faster further away.
                let beyond = (at.y - area.max.y).max(0.0) - (area.min.y - at.y).max(0.0);
                if beyond != 0.0 {
                    self.glide = 0.0;
                    view.scroll_by(f64::from((beyond * 12.0).clamp(-4000.0, 4000.0) * dt));
                    ui.ctx().request_repaint();
                }
            }
            if press.moved || shift || drag.unit != Unit::Character {
                let inside = area.clamp(at);
                let to = view.page_point(inside - area.min);
                let texts = &self.texts;
                if let Some(selection) = drag.select(to, |page| texts.get(page)) {
                    self.selection = Some(selection).filter(|s| !s.is_empty());
                }
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            if !down {
                let clicked = response.clicked() && !press.moved && press.clicks == 1 && !shift;
                let from = drag.from;
                self.drag = None;
                if clicked {
                    if let Some(target) = self.link_at(from).map(|l| l.action.clone()) {
                        self.follow(target);
                    }
                }
            }
        } else if response.hovered() {
            let to = view.page_point(at - area.min);
            if let Some(link) = self.link_at(to) {
                let hint = match &link.action {
                    Target::Page { page, .. } => strings::page_number(page + 1),
                    Target::Uri(uri) => uri.chars().take(200).collect(),
                };
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                response.on_hover_text_at_pointer(hint);
            } else if self.texts.get(to.0).is_some_and(|t| t.is_text(to.1)) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
        }
    }

    #[cfg(test)]
    pub fn knows_text(&self, page: usize) -> bool {
        self.texts.get(page).is_some()
    }

    /// The first line of text on a page and its place.
    #[cfg(test)]
    pub fn first_line(&self, page: usize) -> Option<((f32, f32, f32, f32), String)> {
        let text = self.texts.get(page)?;
        let end = text.text.find('\n')?;
        let quad = *text.quads(0..u32::try_from(end).ok()?).first()?;
        Some((quad.bounds(), text.text[..end].into()))
    }

    #[cfg(test)]
    pub fn link_count(&self, page: usize) -> usize {
        self.links.get(&page).map_or(0, Vec::len)
    }

    #[cfg(test)]
    pub fn marks(&self, page: usize) -> Vec<(Quad, Mark)> {
        self.search.marks(page, &self.texts)
    }

    pub fn select_all(&mut self) {
        self.drag = None;
        self.selection = Some(Selection::all(self.page_count()));
    }

    /// Copies the selected text. If some of it is not read yet, it is copied
    /// when it is.
    pub fn copy(&mut self, ctx: &egui::Context) {
        self.copying = self.selection.is_some();
        self.copy_when_known(ctx);
    }

    fn copy_when_known(&mut self, ctx: &egui::Context) {
        let Some(selection) = self.selection.filter(|_| self.copying) else {
            self.copying = false;
            return;
        };
        let mut copied = String::new();
        for page in selection.pages() {
            if let Some(text) = self.texts.get(page) {
                copied.push_str(selection.part(page, &text.text));
            } else if let Some(text) = self.worker.indexed(page) {
                copied.push_str(selection.part(page, text.text()));
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
        }
        self.copying = false;
        let copied = copied.trim_end_matches('\n');
        if !copied.is_empty() {
            ctx.copy_text(copied.to_owned());
        }
    }

    /// The thumbnail of a page in the side panel, at most `side` pixels
    /// large. Rendered if it is missing.
    pub fn thumbnail(&mut self, page: usize, side: f32) -> Option<egui::TextureId> {
        let size = self.view.as_ref()?.size(page);
        if self.failed.contains(&page) {
            return None;
        }
        let job = tiles::thumbnail(page, size, side);
        self.thumbnails.push(job);
        self.cache.texture(&job)
    }

    /// Gives back memory and stops rendering while another tab is shown.
    /// Reading the text goes on.
    pub fn suspend(&mut self) {
        self.settle();
        let Some(view) = &self.view else { return };
        // Something to show at once when the reader comes back: a preview of
        // each page on screen, or its tiles if there is no preview yet.
        let visible = view.visible();
        let previews: HashMap<usize, RenderJob> = visible
            .clone()
            .map(|page| tiles::preview(page, view.size(page)))
            .filter(|job| self.cache.texture(job).is_some())
            .map(|job| (job.page, job))
            .collect();
        self.cache.retain(|job| match previews.get(&job.page) {
            Some(preview) => job == preview,
            None => visible.contains(&job.page),
        });
        self.quality = Quality::Blurry;
        self.glide = 0.0;
        self.drag = None;
        self.pending = None;
        self.old_scale = None;
        self.thumbnails.clear();
        self.wanted.clear();
        self.worker.want(Vec::new());
        self.worker.set_background(true);
        self.suspended = true;
    }

    /// Zooms around the middle of the window.
    pub fn zoom_to(&mut self, zoom: f64) {
        self.glide_zoom(|view| view.zoom_at(zoom, view.viewport() / 2.0));
    }

    pub fn zoom_step(&mut self, larger: bool) {
        self.glide_zoom(|view| view.zoom_at(view.step(larger), view.viewport() / 2.0));
    }

    pub fn zoom_to_actual_size(&mut self) {
        self.zoom_to(ACTUAL_SIZE);
    }

    /// Applies wheel, trackpad, scrollbar and (if `keys`) keyboard input.
    pub fn interact(&mut self, ui: &mut egui::Ui, area: Rect, keys: bool) {
        if keys {
            self.point(ui, area);
        }
        if self.view.is_none() {
            return;
        }
        let (hover, scroll, zoom, dt) = ui.input(|i| {
            (
                i.pointer.hover_pos().filter(|p| area.contains(*p)),
                i.smooth_scroll_delta(),
                i.zoom_delta(),
                f64::from(i.stable_dt).min(0.1),
            )
        });
        let turned = hover.is_some() && (zoom != 1.0 || scroll != Vec2::ZERO);
        let pressed = ui.input(|i| MOVING.iter().any(|key| i.key_pressed(*key)));
        if keys && (turned || (pressed && !ui.ctx().egui_wants_keyboard_input())) {
            self.settle();
        }
        let Some(view) = &mut self.view else { return };
        let before = view.y();
        if let Some(pointer) = hover.filter(|_| keys) {
            if zoom != 1.0 {
                view.zoom_at(view.zoom() * f64::from(zoom), pointer - area.min);
            }
            if scroll != Vec2::ZERO {
                self.glide = 0.0;
                view.scroll_by(-f64::from(scroll.y));
                view.pan_by(-f64::from(scroll.x));
            }
        }

        if keys && !ui.ctx().egui_wants_keyboard_input() {
            let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
            let none = Modifiers::NONE;
            let mut glide = 0.0;
            if pressed(Modifiers::SHIFT, Key::Space) || pressed(none, Key::PageUp) {
                glide -= view.screen_step(view.y() + self.glide.min(0.0), false);
            }
            if pressed(none, Key::Space) || pressed(none, Key::PageDown) {
                glide += view.screen_step(view.y() + self.glide.max(0.0), true);
            }
            if pressed(none, Key::ArrowUp) {
                glide -= ARROW_STEP;
            }
            if pressed(none, Key::ArrowDown) {
                glide += ARROW_STEP;
            }
            if pressed(none, Key::ArrowLeft) {
                view.pan_by(-ARROW_STEP);
            }
            if pressed(none, Key::ArrowRight) {
                view.pan_by(ARROW_STEP);
            }
            if glide != 0.0 {
                // Turning around takes effect at once.
                if glide.signum() != self.glide.signum() {
                    self.glide = 0.0;
                }
                self.glide += glide;
            }
            if pressed(none, Key::Home) {
                self.glide = 0.0;
                view.scroll_to(0.0);
            }
            if pressed(none, Key::End) {
                self.glide = 0.0;
                view.scroll_to(view.max_y());
            }
        }
        if self.glide != 0.0 {
            // Covers 95 % of the distance in about 150 ms.
            let step = self.glide * (1.0 - (-20.0 * dt).exp());
            let step = if self.glide.abs() < 0.5 || !animated(ui.ctx()) {
                self.glide
            } else {
                step
            };
            self.glide -= step;
            view.scroll_by(step);
            ui.ctx().request_repaint();
        }

        self.thumbs.clear();
        let thumbs = &mut self.thumbs;
        if let Some(y) = scrollbar(ui, area, true, view.y(), view.max_y(), thumbs) {
            self.motion = None;
            self.glide = 0.0;
            view.scroll_to(y);
        }
        if let Some(x) = scrollbar(ui, area, false, view.x(), view.max_x(), thumbs) {
            self.motion = None;
            view.scroll_to_x(x);
        }
        if view.y() != before {
            self.resume = None;
        }
    }

    /// Lays out for `area` and asks the worker for what is missing.
    pub fn update(&mut self, ctx: &egui::Context, area: Rect) {
        if self
            .view
            .as_ref()
            .is_some_and(|v| v.viewport() != area.size())
        {
            self.settle();
        }
        let Some(view) = &mut self.view else { return };
        view.resize(area.size());
        if let Some(motion) = &mut self.motion {
            let dt = ctx.input(|i| f64::from(i.stable_dt)).min(1.0 / 30.0);
            if motion.advance(dt) && animated(ctx) {
                view.move_along(motion);
                ctx.request_repaint();
            } else {
                view.set_position(motion.end);
                self.motion = None;
            }
        }
        if std::mem::take(&mut self.suspended) {
            self.worker.set_background(false);
        }
        self.reveal_match();
        let Some(view) = &self.view else { return };
        let y = view.y();
        if y != self.last_y {
            self.direction = (y - self.last_y).signum();
            self.last_y = y;
            self.moved = Instant::now();
        }

        let ppp = f64::from(ctx.pixels_per_point());
        // Sharp pages are made for where a zoom ends, not for the way there.
        let zoom = self.motion.map_or(view.zoom(), |m| m.end.zoom);
        let exact = (zoom * ppp) as f32;
        match (self.scale, self.pending) {
            (Some(scale), _) if scale == exact => self.pending = None,
            (None, _) => self.scale = Some(exact),
            (Some(_), Some((scale, since))) if scale == exact => {
                match ZOOM_DEBOUNCE.checked_sub(since.elapsed()) {
                    Some(wait) if !wait.is_zero() => ctx.request_repaint_after(wait),
                    _ => {
                        // What fills in must cover the window: not a scale
                        // that was left before it was done.
                        let last = self.scale.replace(exact);
                        if self.covered || self.old_scale.is_none() {
                            self.old_scale = last;
                        }
                        self.covered = false;
                        self.pending = None;
                    }
                }
            }
            _ => {
                self.pending = Some((exact, Instant::now()));
                ctx.request_repaint_after(ZOOM_DEBOUNCE);
            }
        }
        self.want_details(ctx);
        self.plan();
        self.thumbnails.clear();
    }

    /// Lists everything wanted, most urgent first, and measures `quality`.
    fn plan(&mut self) {
        let (Some(view), Some(scale)) = (&self.view, self.scale) else {
            return;
        };
        let steady = self.pending.is_none();
        let (cache, failed) = (&mut self.cache, &self.failed);
        let height = f64::from(view.viewport().y);
        let width = f64::from(view.viewport().x);
        let visible = view.visible();

        // What fills in while sharp tiles are missing.
        let mut previews = Vec::new();
        let mut sharp = Vec::new();
        let mut on_screen = HashSet::new();
        let mut blank = false;
        let mut used = 0;
        // Tiles of one page in the strip of `above`/`below` points around the
        // window, with their distance from its middle.
        let strip = |page: usize, above: f64, below: f64, scale: f32| {
            let p = view.place(page);
            // Pixels of the page at `scale` per UI point on screen.
            let k = f64::from(scale) / view.zoom();
            let whole = view.size(page).pixels(scale);
            let x = (-p.x * k, (width - p.x) * k);
            let y = ((-above - p.y) * k, (height + below - p.y) * k);
            tiles::grid(whole, x, y).map(move |area| {
                let middle = p.y + f64::from(area.y + area.height / 2) / k;
                let distance = (middle - height / 2.0).abs();
                (distance, RenderJob::new(page, scale, area))
            })
        };

        for page in visible.clone().filter(|p| !failed.contains(p)) {
            let preview = tiles::preview(page, view.size(page));
            let has_preview = cache.touch(&preview);
            if !has_preview && scale > preview.scale() {
                previews.push(preview);
            }
            used += tiles::bytes(&preview);
            if let Some(old) = self.old_scale {
                for (_, job) in strip(page, 0.0, 0.0, old) {
                    cache.touch(&job);
                }
            }
            let mut complete = true;
            for (distance, job) in strip(page, 0.0, 0.0, scale) {
                used += tiles::bytes(&job);
                on_screen.insert(job);
                if !cache.touch(&job) {
                    complete = false;
                    sharp.push((distance, job));
                }
            }
            blank |= !has_preview && !complete;
        }
        self.covered = sharp.is_empty() && !blank;
        self.quality = if blank {
            Quality::Blank
        } else if !steady || !sharp.is_empty() {
            Quality::Blurry
        } else {
            self.worker.first_view_done();
            Quality::Sharp
        };

        let by_distance = |list: &mut Vec<(f64, RenderJob)>| {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
        };
        let mut jobs = previews;
        // While the zoom changes, sharp tiles would be outdated when done.
        if steady {
            by_distance(&mut sharp);
            jobs.extend(sharp.iter().map(|(_, job)| *job));
        }
        for job in &self.thumbnails {
            used += tiles::bytes(job);
            if !cache.touch(job) {
                jobs.push(*job);
            }
        }
        if steady {
            // One window ahead, half a window behind.
            let (above, below) = if self.direction > 0.0 {
                (height / 2.0, height)
            } else {
                (height, height / 2.0)
            };
            let mut ahead = Vec::new();
            for page in view.within(above, below) {
                if !failed.contains(&page) {
                    ahead.extend(strip(page, above, below, scale));
                }
            }
            by_distance(&mut ahead);
            for (_, job) in ahead {
                if on_screen.contains(&job) {
                    continue;
                }
                used += tiles::bytes(&job);
                if used > tiles::BUDGET {
                    break;
                }
                if !cache.touch(&job) {
                    jobs.push(job);
                }
            }
        }
        for distance in 1..=PREVIEW_PAGES {
            let below = visible.end - 1 + distance;
            let above = visible.start.checked_sub(distance);
            for page in [Some(below), above].into_iter().flatten() {
                if page < view.page_count() && !failed.contains(&page) {
                    let job = tiles::preview(page, view.size(page));
                    if !cache.touch(&job) {
                        jobs.push(job);
                    }
                }
            }
        }
        cache.end_frame(tiles::BUDGET);
        if jobs != self.wanted {
            self.wanted.clone_from(&jobs);
            self.worker.want(jobs);
        }
    }

    /// Paints the visible pages in `area`.
    pub fn paint(&self, ui: &egui::Ui, area: Rect, look: &Look) {
        let (Some(view), Some(scale)) = (&self.view, self.scale) else {
            return;
        };
        let ppp = f64::from(ui.ctx().pixels_per_point());
        let painter = ui.painter_at(area);
        // Texels meet pixels only where a zoom has come to rest.
        let resting = self.motion.is_none();
        let steady = self.pending.is_none() && resting;
        let texture = |job: &RenderJob| self.cache.texture(job).filter(|t| look.has(*t));
        let edge = if ui.visuals().dark_mode {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        } else {
            Color32::from_black_alpha(48)
        };

        for page in view.visible() {
            let size = view.size(page);
            let placed = view.place(page);
            let frame = page_frame(area, placed, resting.then_some(ppp));
            painter.rect_filled(frame.expand(1.0), 0.0, edge);
            painter.rect_filled(frame, 0.0, look.paper());
            if self.failed.contains(&page) {
                painter.text(
                    frame.intersect(area).center(),
                    Align2::CENTER_CENTER,
                    strings::PAGE_FAILED,
                    FontId::proportional(14.0),
                    Color32::from_gray(if look.mode == PageMode::Inverted {
                        170
                    } else {
                        90
                    }),
                );
                continue;
            }

            let layer = |scale: f32| {
                let whole = size.pixels(scale);
                let k = f64::from(scale) / view.zoom();
                let x = (-placed.x * k, (f64::from(area.width()) - placed.x) * k);
                let y = (-placed.y * k, (f64::from(area.height()) - placed.y) * k);
                tiles::grid(whole, x, y).map(move |t| (whole, RenderJob::new(page, scale, t)))
            };
            let complete = steady && layer(scale).all(|(_, j)| texture(&j).is_some());
            let mut layers = Vec::new();
            if !complete {
                let preview = tiles::preview(page, size);
                layers.push((preview.area, preview));
            }
            // On the way the old tiles stay on top, and all the new ones show
            // at once at the end. Otherwise the text would flicker.
            if !resting {
                layers.extend(layer(scale));
            }
            if !complete {
                layers.extend(self.old_scale.into_iter().flat_map(&layer));
            }
            if resting {
                layers.extend(layer(scale));
            }
            let mut tiles = Vec::new();
            for (whole, job) in layers {
                if let Some(texture) = texture(&job) {
                    let exact = steady && job.scale() == scale;
                    let rect = tile_rect(frame, whole, job.area, exact.then_some(ppp));
                    tiles.push((texture, rect));
                } else if self.cache.texture(&job).is_some() {
                    // Uploaded after this frame.
                    ui.ctx().request_repaint();
                }
            }
            let (pictures, zoom) = (self.pictures(page), view.zoom() as f32);
            look.draw(&painter, &tiles, frame, pictures, zoom);
            let painter = painter.with_clip_rect(frame.intersect(area));
            self.paint_marks(&painter, page, frame.min, look.mode);
            if self.marks.contains_key(&page) {
                let corner = frame.right_top() - vec2(20.0, 0.0);
                let dark = look.mode == PageMode::Inverted;
                bookmarks::ribbon(&painter, corner, vec2(13.0, 21.0), dark);
            }
        }
        for (thumb, color) in &self.thumbs {
            painter.rect_filled(*thumb, CornerRadius::same(4), *color);
        }
    }
}

impl Document {
    /// Marks the selection and the matches on a page whose corner is at
    /// `corner`.
    fn paint_marks(
        &self,
        painter: &egui::Painter,
        page: usize,
        corner: egui::Pos2,
        mode: PageMode,
    ) {
        let Some(view) = &self.view else { return };
        let zoom = view.zoom() as f32;
        let selected = self.selection.and_then(|s| s.on_page(page));
        if let (Some(range), Some(text)) = (selected, self.texts.get(page)) {
            for quad in text.quads(range) {
                let points = quad.0.map(|(x, y)| corner + vec2(x, y) * zoom).to_vec();
                painter.add(Shape::convex_polygon(points, SELECTED, Stroke::NONE));
            }
        }
        for (quad, mark) in self.search.marks(page, &self.texts) {
            let points = quad.0.map(|(x, y)| corner + vec2(x, y) * zoom).to_vec();
            // Faint enough that the text keeps its contrast.
            let edge = if mode == PageMode::Inverted {
                MATCH
            } else {
                Color32::from_rgb(0x9A, 0x5B, 0x00)
            };
            let (fill, stroke) = match mark {
                Mark::Chosen => (MATCH.gamma_multiply(0.4), Stroke::new(2.0, edge)),
                Mark::Exact => (MATCH.gamma_multiply(0.3), Stroke::NONE),
                // An outline, not only a weaker colour.
                // Thinner on small pages, or it would stand out the most.
                Mark::Similar => {
                    let edge = Stroke::new(zoom.clamp(0.4, 1.0), edge.gamma_multiply(0.6));
                    (MATCH.gamma_multiply(0.1), edge)
                }
            };
            painter.add(Shape::convex_polygon(points, fill, stroke));
        }
    }
}

/// Where the pages take clicks.
fn pages(ui: &egui::Ui, area: Rect) -> egui::Response {
    // Not focusable with Tab: the keys that scroll work anyway.
    let id = ui.scope_id().with("pages");
    ui.interact(area, id, Sense::CLICK | Sense::DRAG)
}

/// On macOS a click with Ctrl held is one with the right button.
fn is_right_click(input: &egui::InputState) -> bool {
    cfg!(target_os = "macos") && input.modifiers.ctrl
}

/// The page's rectangle on screen. Starts on a whole physical pixel, given
/// their number per point: not while it moves, which would make it shake.
fn page_frame(area: Rect, p: Placed, ppp: Option<f64>) -> Rect {
    let snap = |v: f64| ppp.map_or(v, |ppp| (v * ppp).round() / ppp) as f32;
    let min = pos2(
        snap(f64::from(area.min.x) + p.x),
        snap(f64::from(area.min.y) + p.y),
    );
    Rect::from_min_size(min, vec2(p.width as f32, p.height as f32))
}

/// Where a tile of a page `whole` pixels large goes in `frame`. With
/// `exact` pixels per point its texels map 1:1 to the screen's pixels.
fn tile_rect(
    frame: Rect,
    whole: glimt_core::PixelRect,
    tile: glimt_core::PixelRect,
    exact: Option<f64>,
) -> Rect {
    let (kx, ky) = match exact {
        Some(ppp) => (1.0 / ppp, 1.0 / ppp),
        None => (
            f64::from(frame.width()) / f64::from(whole.width),
            f64::from(frame.height()) / f64::from(whole.height),
        ),
    };
    let corner = |x: u32, y: u32| {
        pos2(
            (f64::from(frame.min.x) + f64::from(x) * kx) as f32,
            (f64::from(frame.min.y) + f64::from(y) * ky) as f32,
        )
    };
    Rect::from_min_max(
        corner(tile.x, tile.y),
        corner(tile.x + tile.width, tile.y + tile.height),
    )
}

/// A scrollbar over the edge of `area`. Returns the new position if it was
/// dragged or clicked, and adds the thumb to `thumbs`.
fn scrollbar(
    ui: &mut egui::Ui,
    area: Rect,
    vertical: bool,
    at: f64,
    max: f64,
    thumbs: &mut Vec<(Rect, Color32)>,
) -> Option<f64> {
    if max < 1.0 {
        return None;
    }
    let track = if vertical {
        Rect::from_min_max(pos2(area.max.x - SCROLLBAR, area.min.y), area.max)
    } else {
        let end = vec2(SCROLLBAR, 0.0);
        Rect::from_min_max(pos2(area.min.x, area.max.y - SCROLLBAR), area.max - end)
    };
    let length = f64::from(if vertical {
        track.height()
    } else {
        track.width()
    });
    let thumb = (length * length / (length + max)).max(32.0).min(length);
    let free = (length - thumb).max(1.0);

    let id = ui.scope_id().with(("scrollbar", vertical));
    let response = ui.interact(track, id, Sense::click_and_drag());
    let pointer = response.interact_pointer_pos().map(|p| {
        f64::from(if vertical {
            p.y - track.min.y
        } else {
            p.x - track.min.x
        })
    });
    let mut offset = (at / max).clamp(0.0, 1.0) * free;
    let mut moved = None;
    if let Some(pointer) = pointer {
        // Where in the thumb it was grabbed; a press beside it centres it.
        let grab = ui.ctx().data_mut(|d| {
            let grab = d.get_temp_mut_or_insert_with(id, || {
                let inside = pointer - offset;
                if (0.0..thumb).contains(&inside) {
                    inside
                } else {
                    thumb / 2.0
                }
            });
            *grab
        });
        offset = (pointer - grab).clamp(0.0, free);
        moved = Some(offset / free * max);
    } else {
        ui.ctx().data_mut(|d| d.remove_temp::<f64>(id));
    }

    let active = response.hovered() || response.dragged();
    let (from, to) = (offset as f32, (offset + thumb) as f32);
    let inset = if active { 2.0 } else { 3.0 };
    let rect = if vertical {
        Rect::from_min_max(
            pos2(track.min.x + inset, track.min.y + from),
            pos2(track.max.x - inset, track.min.y + to),
        )
    } else {
        Rect::from_min_max(
            pos2(track.min.x + from, track.min.y + inset),
            pos2(track.min.x + to, track.max.y - inset),
        )
    };
    // Over both white pages and the background, so grey in either theme.
    let color = Color32::from_rgba_unmultiplied(120, 120, 120, if active { 220 } else { 140 });
    thumbs.push((rect, color));
    moved
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glimt_core::{PageSize, PixelRect};

    #[test]
    fn exact_tiles_land_on_whole_pixels() {
        let ppp = 2.0;
        let area = Rect::from_min_size(pos2(0.0, 40.0), vec2(800.0, 560.0));
        let placed = Placed {
            x: 16.3,
            y: -733.21,
            width: 768.0,
            height: 1086.8,
        };
        let frame = page_frame(area, placed, Some(ppp));
        let scale = (768.0 / 595.0 * ppp) as f32;
        let whole = PageSize::A4.pixels(scale);
        let mut right = None;
        for tile in tiles::grid(whole, (0.0, 1e9), (0.0, 1e9)) {
            let r = tile_rect(frame, whole, tile, Some(ppp)) * ppp as f32;
            assert!((r.min - r.min.round()).length() < 1e-3, "{r:?}");
            assert!((r.width() - tile.width as f32).abs() < 1e-2);
            if tile.x > 0 {
                assert_eq!(right, Some(r.min.x), "no seam");
            }
            right = Some(r.max.x);
        }
    }

    #[test]
    fn stretched_tiles_fill_the_frame() {
        let frame = Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 400.0));
        let whole = PixelRect {
            x: 0,
            y: 0,
            width: 512,
            height: 700,
        };
        assert_eq!(tile_rect(frame, whole, whole, None), frame);
    }
}
