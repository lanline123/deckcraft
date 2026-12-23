use super::keys::keyboard;
use super::render::{fit, next_rect};
use super::zoom::{Zoom, paint_grid, scroll_grid, see_all_hit, slide_aspect, toggle_blank, zoom_frame};
use super::{Align2, Color32, CornerRadius, Presentation, Rect, RenderOpts, Sense, Show, Stroke, Ui, pos2, theme, vec2};
use crate::i18n::{ctx_locale, t_ctx, translate, translate_fmt};

pub(super) const NOTES_DEFAULT: f32 = 18.0;

pub(super) const NOTES_MIN: f32 = 12.0;

pub(super) const NOTES_MAX: f32 = 48.0;

pub(super) const NOTES_STEP: f32 = 4.0;

/// Presenter-view elapsed time. Pausing freezes the number; the show keeps playing.
#[derive(Clone, Copy)]
pub(super) struct PresenterTimer {
    origin: f64,
    frozen: f64,
    paused: bool,
}

impl PresenterTimer {
    pub(super) fn start(now: f64) -> Self {
        PresenterTimer { origin: finite_time(now), frozen: 0.0, paused: false }
    }

    pub(super) fn elapsed(self, now: f64) -> f64 {
        if self.paused {
            return finite_secs(self.frozen);
        }
        let dt = now - self.origin;
        finite_secs(self.frozen + if dt.is_finite() && dt > 0.0 { dt } else { 0.0 })
    }

    pub(super) fn paused(self) -> bool {
        self.paused
    }

    pub(super) fn toggle(&mut self, now: f64) {
        if self.paused {
            self.origin = finite_time(now);
            self.paused = false;
        } else {
            self.frozen = self.elapsed(now);
            self.paused = true;
        }
    }

    /// Zero the elapsed time. A paused timer stays paused at zero.
    pub(super) fn reset(&mut self, now: f64) {
        self.frozen = 0.0;
        self.origin = finite_time(now);
    }
}

fn finite_time(now: f64) -> f64 {
    if now.is_finite() { now } else { 0.0 }
}

fn finite_secs(n: f64) -> f64 {
    if n.is_finite() && n >= 0.0 { n } else { 0.0 }
}

pub(super) fn format_elapsed(secs: f64) -> String {
    let s = finite_secs(secs) as u64;
    let s = s.min(99 * 3600 + 59 * 60 + 59);
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// Local wall clock for presenter view. `--:--` where there is no clock (wasm).
pub(super) fn wall_clock() -> String {
    match deckcraft_text::datetime::DateTime::now_local() {
        Some(t) if t.hour < 24 && t.minute < 60 => format!("{:02}:{:02}", t.hour, t.minute),
        _ => "--:--".to_string(),
    }
}

/// The Presenter View's preview of slide `n`, `size` pixels.
fn render_preview(doc: &Presentation, n: usize, size: (u32, u32), threads: u16) -> egui::ColorImage {
    let opts = RenderOpts { scale: size.0 as f64 / doc.slide_size.width.max(1.0), size: Some(size), threads, ..Default::default() };
    crate::textures::to_color_image(&deckcraft_render::render_slide(doc, n, &opts), false)
}

/// Render the presenter window and set `keep` false when the user ends or closes the show.
pub(super) fn presenter_window(ctx: &egui::Context, show: &mut Show, doc: &std::sync::Arc<Presentation>, now: f64, keep: &mut bool) {
    let cur = show.state.slide;
    let next = show.state.peek_next(doc);
    let cur_tex = show.tex.as_ref().map(|(_, t)| t.clone());
    // The preview wanted: slide `n` of this presentation (an edit replaces it).
    let is = |d: &std::sync::Arc<Presentation>, k: usize, n: usize| std::sync::Arc::ptr_eq(d, doc) && k == n;
    if let Some(n) = next
        && show.next_tex.as_ref().is_none_or(|(d, k, _)| !is(d, *k, n))
    {
        // A very tall slide shape would otherwise ask for a picture taller than the GPU's limit.
        let next_size = crate::textures::fit_size(
            (480, (480.0 * doc.slide_size.height / doc.slide_size.width.max(1.0)).clamp(1.0, 1e9) as u32),
            crate::textures::max_side(ctx),
        );
        // Rendered on another thread, so turning the page doesn't wait for the preview (#964). One
        // render at a time: paging faster than it renders asks for the newest preview once it is
        // done, and a finished one no longer wanted is dropped.
        if let Some((d, k, rx)) = show.next_job.take() {
            match rx.try_recv() {
                Ok(ci) if is(&d, k, n) => show.next_tex = Some((d, k, crate::textures::upload(ctx, "presenter-next", ci))),
                Ok(_) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => show.next_job = Some((d, k, rx)),
                // The worker died: render this one here, as before, rather than start another.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    show.next_tex = Some((doc.clone(), n, crate::textures::upload(ctx, "presenter-next", render_preview(doc, n, next_size, 0))));
                }
            }
        }
        if show.next_job.is_none() && show.next_tex.as_ref().is_none_or(|(d, k, _)| !is(d, *k, n)) {
            let (tx, rx) = std::sync::mpsc::channel();
            let worker_doc = doc.clone();
            // The web has no threads: render it here.
            let spawned = !cfg!(target_arch = "wasm32")
                && std::thread::Builder::new()
                    .name("show-next-preview".into())
                    .spawn(move || {
                        let _ = tx.send(render_preview(&worker_doc, n, next_size, 1));
                    })
                    .is_ok();
            if spawned {
                #[cfg(test)]
                {
                    show.preview_spawns += 1;
                }
                show.next_job = Some((doc.clone(), n, rx));
            } else {
                show.next_tex = Some((doc.clone(), n, crate::textures::upload(ctx, "presenter-next", render_preview(doc, n, next_size, 0))));
            }
        }
        if show.next_job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
    let next_tex = show.next_tex.as_ref().filter(|(d, k, _)| next.is_some_and(|n| is(d, *k, n))).map(|(_, _, t)| t.clone());
    let no_notes = deckcraft_model::text::TextBody::default();
    let notes = doc.slides.get(cur).map_or(&no_notes, |s| &s.notes);
    let clock = wall_clock();
    // The presenter clock only moves when this window is drawn again.
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
    let mut actions = vec![];
    // The presenter window is dark; default buttons draw dark text on it (#221).
    let button = |ui: &mut Ui, s: &str| {
        ui.add(egui::Button::new(egui::RichText::new(s).size(15.0).color(Color32::WHITE)).fill(Color32::from_gray(60)).min_size(vec2(0.0, 30.0)))
    };
    // The window names the feature, in the host's interface language, rather than the
    // application that happens to be providing it.
    let locale = ctx_locale(ctx);
    let mut builder = egui::ViewportBuilder::default().with_title(translate(locale, "Presenter View")).with_inner_size([1100.0, 700.0]);
    if let Some(place) = show.presenter_pos {
        // The host arranged the displays for this show: seed the builder with
        // the target corner in the target display's points so the window is
        // born near it. This alone is NOT exact across displays with
        // different scale factors — egui-winit converts builder points back
        // to pixels with the created window's own pixels-per-point — so the
        // callback below corrects to the physical corner once, from inside
        // this window, where that conversion factor is known. The builder
        // is rebuilt identically every frame, so its position lands at
        // creation and never fights a later drag.
        builder = builder.with_position(place.approx_points);
    }
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("deckcraft_presenter"),
        builder,
        |ui, _| {
            // One-shot exact placement (see the builder seed above): until
            // this window is observed on the host-chosen physical corner,
            // ask for it in this window's own points — the integration
            // multiplies by this window's pixels-per-point, landing on
            // exactly the physical corner whatever display (and scale) the
            // window was created on. Once observed there, stop asking: a
            // later drag is the user's.
            if let Some(place) = show.presenter_pos
                && !show.presenter_placed
            {
                let outer_min = ui.input(|i| i.viewport().outer_rect).map(|r| r.min);
                let ppp = ui.ctx().pixels_per_point();
                match presenter_outer_position(place.physical, ppp, outer_min) {
                    Some(target) => {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::OuterPosition(target));
                    }
                    // `None` with a degenerate ppp means "cannot ask
                    // yet", not "landed": only an observed landing
                    // (valid ppp) ends the correction.
                    None if ppp.is_finite() && ppp > 0.0 => show.presenter_placed = true,
                    None => {}
                }
            }
            if !keyboard(ui.ctx(), show, doc, now, true) {
                *keep = false;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            let tr = |en: &'static str| translate(locale, en);
            let tf = |en: &str, args: &[&str]| translate_fmt(locale, en, args);
            let elapsed = show.timer.elapsed(now);
            let paused = show.timer.paused();
            let slide_label = tf("Slide {} of {}", &[(cur + 1).to_string().as_str(), doc.slides.len().to_string().as_str()]);
            // How far into this slide's animation sequence the show is, so the speaker can tell a
            // click that plays the next animation from one that turns the page.
            let steps = show.timeline(doc).steps();
            let played = show.state.step.min(steps);
            let anim_label = (steps > 0).then(|| tf("Animations {} of {}", &[played.to_string().as_str(), steps.to_string().as_str()]));
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(Color32::from_gray(24)).inner_margin(egui::Margin::same(16))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(format_elapsed(elapsed)).size(22.0).color(if paused {
                        Color32::from_gray(160)
                    } else {
                        Color32::WHITE
                    }));
                    ui.add_space(12.0);
                    ui.label(egui::RichText::new(clock.clone()).size(16.0).color(Color32::from_gray(200)));
                    ui.add_space(20.0);
                    ui.label(egui::RichText::new(slide_label).size(16.0).color(Color32::from_gray(200)));
                    if let Some(anim) = &anim_label {
                        ui.add_space(14.0);
                        // Dim once every step has played: the next click turns the page.
                        let done = played >= steps;
                        ui.label(egui::RichText::new(anim.clone()).size(16.0).color(if done {
                            Color32::from_gray(140)
                        } else {
                            Color32::WHITE
                        }));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if button(ui, tr("End Show")).clicked() {
                            *keep = false;
                        }
                        if button(ui, tr("Next ▶")).clicked() {
                            actions.push(show.state.next(doc));
                        }
                        if button(ui, tr("◀ Previous")).clicked() {
                            actions.push(show.state.prev(doc));
                        }
                    });
                });
                ui.horizontal(|ui| {
                    if button(ui, if paused { tr("Resume") } else { tr("Pause") })
                        .on_hover_text(tr("Pause stops the timer only; the show keeps playing. To hold auto-advance, open All slides."))
                        .clicked()
                    {
                        show.timer.toggle(now);
                    }
                    if button(ui, tr("Reset")).clicked() {
                        show.timer.reset(now);
                    }
                    if button(ui, if show.blank == Some(Color32::BLACK) { tr("Black on") } else { tr("Black") }).clicked() {
                        toggle_blank(show, Color32::BLACK);
                    }
                    if button(ui, if show.blank == Some(Color32::WHITE) { tr("White on") } else { tr("White") }).clicked() {
                        toggle_blank(show, Color32::WHITE);
                    }
                    if button(ui, if show.presenter_grid { tr("All slides on") } else { tr("All slides") }).clicked() {
                        show.presenter_grid = !show.presenter_grid;
                        show.grid_scroll = 0.0;
                    }
                    if button(ui, tr(show.zoom_label())).clicked() {
                        show.zoom_key();
                    }
                });
                ui.add_space(8.0);
                let avail = ui.available_rect_before_wrap();
                if show.presenter_grid {
                    // The grid fills this window; the audience keeps seeing the current slide.
                    // Scrolled before it is hit-tested, so a click lands on the cell drawn there.
                    scroll_grid(ui.ctx(), show, avail, doc.slides.len(), slide_aspect(doc));
                    paint_grid(ui.painter(), ui.ctx(), show, doc, avail);
                    let hit = ui.interact(avail, ui.scope_id().with("presenter_grid"), Sense::click());
                    if hit.clicked()
                        && let Some(p) = hit.interact_pointer_pos()
                        && let Some(i) = see_all_hit(avail, doc.slides.len(), slide_aspect(doc), show.grid_scroll, p)
                    {
                        show.presenter_grid = false;
                        show.grid_scroll = 0.0;
                        show.blank = None;
                        show.zoom = None;
                        show.zoom_arm = false;
                        actions.push(show.state.goto(doc, i));
                    }
                    return;
                }
                let left = Rect::from_min_max(avail.min, pos2(avail.min.x + avail.width() * 0.62, avail.max.y));
                let right = Rect::from_min_max(pos2(left.max.x + 16.0, avail.min.y), avail.max);
                let cr = fit(Rect::from_min_max(left.min, pos2(left.max.x, left.min.y + left.height())), doc);
                let cr = Rect::from_min_size(left.min, cr.size());
                if let Some(t) = &cur_tex {
                    ui.painter().image(t.id(), cr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                if let Some(z) = show.zoom {
                    let mark = zoom_frame(cr, z.uv());
                    ui.painter().rect_stroke(mark, CornerRadius::ZERO, Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Inside);
                }
                if show.zoom_arm {
                    let hit = ui.interact(cr, ui.scope_id().with("presenter_zoom"), Sense::click());
                    hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Zoom"));
                    if hit.clicked()
                        && let Some(p) = hit.interact_pointer_pos()
                        && cr.width() > 1.0
                        && cr.height() > 1.0
                    {
                        show.zoom = Some(Zoom::at((p.x - cr.min.x) / cr.width(), (p.y - cr.min.y) / cr.height()));
                        show.zoom_arm = false;
                    }
                }
                if let Some(c) = show.blank {
                    ui.painter().rect_filled(cr, CornerRadius::ZERO, c);
                }
                let nr = next_rect(right, doc);
                ui.painter().text(right.min, Align2::LEFT_TOP, tr("Next"), theme::font(13.0), Color32::from_gray(170));
                match &next_tex {
                    Some(t) => {
                        ui.painter().image(t.id(), nr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        ui.painter().rect_filled(nr, CornerRadius::ZERO, Color32::from_gray(40));
                        // A next slide whose preview is still on its way is not the end.
                        if next.is_none() {
                            ui.painter().text(nr.center(), Align2::CENTER_CENTER, tr("End of slide show"), theme::font(13.0), Color32::from_gray(170));
                        }
                    }
                }
                let notes_head = Rect::from_min_size(pos2(right.min.x, nr.max.y + 12.0), vec2(right.width(), 28.0));
                let mut head = ui.new_child(egui::UiBuilder::new().max_rect(notes_head));
                head.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr("Notes")).size(13.0).color(Color32::from_gray(170)));
                    if ui.button("A-").clicked() {
                        show.nudge_notes(-NOTES_STEP);
                    }
                    ui.label(egui::RichText::new(format!("{}", show.notes_px as i32)).size(13.0).color(Color32::from_gray(200)));
                    if ui.button("A+").clicked() {
                        show.nudge_notes(NOTES_STEP);
                    }
                });
                let notes_rect = Rect::from_min_max(pos2(right.min.x, notes_head.max.y + 4.0), right.max);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(notes_rect));
                egui::ScrollArea::vertical().show(&mut child, |ui| {
                    presenter_notes(ui, notes, show.notes_px);
                });
                // The typed go-to number echoes in this window too, not only
                // over the audience slide: the digits are typed here, so the
                // presenter must see them before Enter (same pill as
                // draw_pen_and_hints in ui.rs, anchored to this window's
                // content area instead of the full slide).
                if !show.goto.is_empty() {
                    let label = tf("Go to slide {}", &[show.goto.as_str()]);
                    let w = (28.0 + label.len() as f32 * 10.0).clamp(160.0, avail.width() - 32.0);
                    let r = Rect::from_min_size(pos2(avail.min.x + 16.0, avail.max.y - 96.0), vec2(w, 36.0));
                    ui.painter().rect_filled(r, CornerRadius::same(6), Color32::from_black_alpha(190));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, theme::font(18.0), Color32::WHITE);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
            });
            if ui.input(|i| i.viewport().close_requested()) {
                show.presenter = false;
                show.presenter_placed = false;
                // A grid left open in the closed window would hold auto-advance for the rest of the show.
                show.presenter_grid = false;
            }
        },
    );
    for a in actions {
        if !show.apply(a, doc, now) {
            *keep = false;
        }
    }
}

/// The current slide's notes in the presenter's notes pane, `px` for 12 pt text.
pub(super) fn presenter_notes(ui: &mut Ui, notes: &deckcraft_model::text::TextBody, px: f32) -> egui::Response {
    let color = Color32::from_gray(230);
    if notes.text().is_empty() {
        ui.label(egui::RichText::new(t_ctx(ui.ctx(), "No notes.")).size(px).color(color))
    } else {
        crate::notes::view(ui, notes, &crate::notes::Look { size: px, color: Some(color) })
    }
}

/// The `OuterPosition` (in this window's egui points) that lands the
/// presenter window's outer top-left on `physical` pixels, or `None`
/// when it is already there (within rounding) and placement is done.
///
/// `pixels_per_point` is this window's own — the same factor the
/// integration multiplies the command by — so the product is the
/// physical corner exactly, on any display at any scale. An unknown
/// current position (`outer_min` is `None`, e.g. the creation frame)
/// still asks: asking again next frame is harmless, and the observed
/// landing is what stops the asking.
fn presenter_outer_position(
    physical: egui::Pos2,
    pixels_per_point: f32,
    outer_min: Option<egui::Pos2>,
) -> Option<egui::Pos2> {
    if !pixels_per_point.is_finite() || pixels_per_point <= 0.0 {
        return None;
    }
    if let Some(min) = outer_min {
        let landed = pos2(min.x * pixels_per_point, min.y * pixels_per_point);
        if (landed - physical).length() <= 2.0 {
            return None;
        }
    }
    Some(pos2(physical.x / pixels_per_point, physical.y / pixels_per_point))
}

#[cfg(test)]
mod placement_tests {
    use super::presenter_outer_position;
    use egui::pos2;

    #[test]
    fn correction_lands_on_the_physical_corner_at_any_scale() {
        // Screen 2 at physical x=1920, 150% scale, 40-point inset:
        // physical corner (1980, 60). Created on a 100% primary, the
        // window's ppp is 1.0, so the command is the physical corner
        // itself; created on screen 2 (ppp 1.5) it is the corner in
        // that display's points. Either way ppp * command == physical.
        let physical = pos2(1980.0, 60.0);
        for ppp in [1.0, 1.25, 1.5, 2.0] {
            let target = presenter_outer_position(physical, ppp, Some(pos2(0.0, 0.0)))
                .expect("not landed yet");
            assert!((target.x * ppp - physical.x).abs() < 0.01);
            assert!((target.y * ppp - physical.y).abs() < 0.01);
        }
        // Negative virtual-desktop coordinates (screen 2 left of primary).
        let physical = pos2(-1860.0, 60.0);
        let target = presenter_outer_position(physical, 1.5, None).expect("asks when unknown");
        assert!((target.x * 1.5 - physical.x).abs() < 0.01);
    }

    #[test]
    fn observed_landing_stops_the_correction() {
        // Outer rect reported in points: physical (1980, 60) at ppp 1.5
        // reads back as (1320, 40) points — placed, no more commands,
        // so a user drag afterwards is never fought.
        assert_eq!(
            presenter_outer_position(pos2(1980.0, 60.0), 1.5, Some(pos2(1320.0, 40.0))),
            None
        );
        // A degenerate ppp never produces a command.
        assert_eq!(presenter_outer_position(pos2(1980.0, 60.0), 0.0, None), None);
    }
}
