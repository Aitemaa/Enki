//! Window chrome: top bar, tool rail, filmstrip, dialogs, and status messages.

use enki_codec::ExportFormat;
use enki_core::actions::SHORTCUTS;
use enki_core::theme::Rgba8;

use crate::icons::Icon;
use crate::paint::{Area, FontWeight, Ui, WHITE};
use crate::panels::{cover, icon_for, title_for};
use crate::state::{DarkroomState, ExportScope, HitTarget, TextTarget};
use crate::widgets::Segment;
use crate::{FILM_ITEM_W, ToolCategory};

pub const STRIP_PAD: f32 = 12.0;
const SCRIM: Rgba8 = Rgba8::rgba(0, 0, 0, 150);
const GREEN: Rgba8 = Rgba8::rgb(0x3E, 0xA0, 0x5B);

fn top_icon(ui: &mut Ui<'_, '_>, x: f32, icon: Icon, on: bool, enabled: bool, target: HitTarget) {
    let pal = ui.pal;
    let a = Area::new(x, 6.0, 26.0, 26.0);
    let hov = enabled && ui.is_hovered(target);
    if on {
        ui.card(a, 7.0, pal.surface_2, pal.line_strong);
        ui.dot(a.cx(), a.bottom() - 2.0, 1.6, pal.red);
    } else if hov {
        ui.fill(a, 7.0, pal.surface_2);
    }
    let c = match (enabled, on || hov) {
        (false, _) => pal.faint,
        (_, true) => pal.text,
        _ => pal.muted,
    };
    ui.icon(icon, a.x + 5.0, a.y + 5.0, 16.0, c);
    if enabled {
        ui.hit(a, target);
    }
}

pub fn draw_top_bar(ui: &mut Ui<'_, '_>, st: &DarkroomState, w: f32, h: f32) {
    let pal = ui.pal;
    ui.rect(Area::new(0.0, 0.0, w, h), pal.panel);
    ui.hline(0.0, h - 1.0, w);
    ui.brand_mark(12.0, 8.0, 22.0);
    top_icon(ui, 42.0, Icon::FolderOpen, false, true, HitTarget::TopOpen);

    let mut x = w - 90.0;
    let export = Area::new(x, 6.0, 78.0, 26.0);
    let hot = ui.is_hovered(HitTarget::TopExport) || st.show_export_modal;
    let (bg, fg) = if hot {
        (pal.red, WHITE)
    } else {
        (pal.lit, pal.on_lit)
    };
    ui.fill(export, 8.0, bg);
    ui.icon(Icon::Export, x + 9.0, 12.0, 14.0, fg);
    ui.label("Export", x + 28.0, 23.0, FontWeight::Medium, 11.5, fg);
    ui.hit(export, HitTarget::TopExport);

    let open = st.working.is_some();
    x -= 34.0;
    top_icon(
        ui,
        x,
        Icon::Help,
        st.show_shortcuts,
        true,
        HitTarget::TopHelp,
    );
    x -= 29.0;
    top_icon(ui, x, Icon::Mat, false, true, HitTarget::TopMat);
    x -= 34.0;
    top_icon(
        ui,
        x,
        Icon::Redo,
        false,
        st.history.can_redo(),
        HitTarget::TopRedo,
    );
    x -= 28.0;
    top_icon(
        ui,
        x,
        Icon::Undo,
        false,
        st.history.can_undo(),
        HitTarget::TopUndo,
    );
    x -= 9.0;
    ui.rect(Area::new(x, 10.0, 1.0, 18.0), pal.line_strong);
    for (icon, on, target) in [
        (Icon::Clipping, st.show_clipping, HitTarget::TopClipping),
        (
            Icon::SplitWipe,
            st.split_wipe.is_some(),
            HitTarget::TopSplitWipe,
        ),
        (Icon::BeforeAfter, st.show_before, HitTarget::TopBeforeAfter),
    ] {
        x -= 31.0;
        top_icon(ui, x, icon, on, open, target);
    }
    x -= 82.0;
    if let Some((iw, ih)) = st.view_size().filter(|_| open) {
        let c = st.canvas_area;
        let z = st.viewport.effective_zoom(c.w, c.h, iw, ih) * 100.0;
        let label = if st.viewport.fit {
            format!("Fit · {z:.0}%")
        } else {
            format!("{z:.0}%")
        };
        let a = Area::new(x, 6.0, 74.0, 26.0);
        let hov = ui.is_hovered(HitTarget::TopZoomToggle);
        ui.card(
            a,
            8.0,
            if hov { pal.surface_2 } else { pal.surface },
            pal.line,
        );
        ui.label_center(&label, a.cx(), 22.8, FontWeight::Medium, 10.5, pal.text);
        ui.hit(a, HitTarget::TopZoomToggle);
    }

    let room = x - 88.0;
    if !st.has_photo() {
        let name = enki_core::APP_NAME;
        ui.label_fit(
            name,
            (78.0, 23.0),
            room,
            FontWeight::SemiBold,
            12.5,
            pal.text,
        );
        return;
    }
    let used = ui.label_fit(
        &st.display_name,
        (78.0, 23.0),
        room,
        FontWeight::SemiBold,
        12.5,
        pal.text,
    );
    let mut at = 78.0 + used + 12.0;
    if st.rating > 0 && at + 60.0 < x {
        for _ in 0..st.rating {
            ui.star(at + 4.0, 18.5, 4.6, pal.amber);
            at += 11.0;
        }
        at += 8.0;
    }
    if st.metadata.width > 0 && x - at > 120.0 {
        let line = st.metadata.summary_line();
        ui.label_fit(
            &line,
            (at, 22.5),
            x - at - 12.0,
            FontWeight::Regular,
            11.0,
            pal.muted,
        );
    }
}

fn modified(st: &DarkroomState, t: ToolCategory) -> bool {
    let r = &st.recipe;
    match t {
        ToolCategory::Crop => !r.geometry.is_identity(),
        ToolCategory::Light => r.light != Default::default() || !r.curves.is_identity(),
        ToolCategory::Color => {
            r.color != Default::default()
                || !r.hsl.is_identity()
                || !r.grading.is_identity()
                || r.point_colors.iter().any(|p| !p.is_identity())
        }
        ToolCategory::Lut => r.lut.name.is_some(),
        ToolCategory::Effects => !r.effects.is_identity(),
        ToolCategory::Detail => !r.detail.is_identity(),
        ToolCategory::Optics => !r.optics.is_identity(),
        ToolCategory::Masking => !r.masks.is_empty(),
        ToolCategory::Heal => !r.heals.is_empty(),
        ToolCategory::Versions => !st.versions.is_empty(),
        ToolCategory::Auto | ToolCategory::Presets => false,
    }
}

pub fn draw_rail(ui: &mut Ui<'_, '_>, st: &DarkroomState, r: Area) {
    let pal = ui.pal;
    ui.rect(r, pal.panel);
    ui.rect(Area::new(r.x, r.y, 1.0, r.h), pal.line);
    let step = ((r.h - 12.0) / ToolCategory::ALL.len() as f32).min(38.0);
    let mut tip = None;
    for (i, t) in ToolCategory::ALL.into_iter().enumerate() {
        let a = Area::new(r.x, r.y + 8.0 + i as f32 * step, r.w, step);
        let target = HitTarget::ToolRail(t);
        let on = st.active_tool == t;
        let hov = ui.is_hovered(target);
        let tile = Area::new(
            a.x + 7.0,
            a.cy() - (step * 0.4).min(15.0),
            a.w - 13.0,
            (step * 0.8).min(30.0),
        );
        if on {
            ui.fill(Area::new(a.x + 2.0, a.cy() - 10.0, 2.5, 20.0), 1.2, pal.red);
            ui.fill(tile, 8.0, pal.surface);
        } else if hov {
            ui.fill(tile, 8.0, pal.surface_2);
        }
        let c = if on || hov { pal.text } else { pal.muted };
        let k = 17.0_f32.min(step - 4.0);
        ui.icon(icon_for(t), tile.cx() - k * 0.5, a.cy() - k * 0.5, k, c);
        if modified(st, t) {
            ui.dot(tile.right() - 4.5, tile.y + 5.0, 1.9, pal.red);
        }
        ui.hit(a, target);
        if hov && !on {
            tip = Some((title_for(t), a.cy()));
        }
    }
    if let Some((text, y)) = tip {
        let w = ui.measure(text, FontWeight::SemiBold, 9.8) + 20.0;
        let a = Area::new(r.x - w - 6.0, y - 12.0, w, 24.0);
        ui.card(a, 7.0, pal.lit, pal.lit);
        ui.label_center(
            text,
            a.cx(),
            a.cy() + 3.6,
            FontWeight::SemiBold,
            9.8,
            pal.on_lit,
        );
    }
}

pub fn draw_filmstrip(ui: &mut Ui<'_, '_>, st: &DarkroomState, r: Area) {
    let pal = ui.pal;
    ui.rect(r, pal.panel);
    ui.hline(r.x, r.y, r.w);
    ui.hit(r, HitTarget::FilmstripArea);
    for i in st.visible_items() {
        let item = &st.filmstrip[i];
        let x = r.x + STRIP_PAD + i as f32 * FILM_ITEM_W - st.filmstrip_scroll;
        let a = Area::new(x, r.y + 9.0, FILM_ITEM_W - 8.0, 58.0);
        let target = HitTarget::FilmstripItem(i);
        ui.fill(a, 6.0, pal.surface_2);
        if let Some(t) = &item.thumb {
            let bounds = Area::new(r.x, r.y, r.w, r.h);
            cover(ui, &t.rgb, t.width, t.height, a.inset(1.0), bounds);
        }
        let shade = Area::new(a.x + 1.0, a.bottom() - 18.0, a.w - 2.0, 17.0);
        ui.rect(shade, Rgba8::rgba(0, 0, 0, 125));
        let stars = item.rating as f32 * 7.0;
        let name = item
            .label
            .rsplit_once('.')
            .map_or(item.label.as_str(), |(n, _)| n);
        let at = (a.x + 6.0, a.bottom() - 6.0);
        ui.label_fit(name, at, a.w - stars - 14.0, FontWeight::Medium, 9.4, WHITE);
        for s in 0..item.rating {
            let sx = a.right() - 7.5 - s as f32 * 7.0;
            ui.star(sx, a.bottom() - 9.5, 3.1, Rgba8::rgb(0xF2, 0xA9, 0x3B));
        }
        if item.flag != 0 {
            let f = Area::new(a.x + 5.0, a.y + 5.0, 14.0, 13.0);
            let (c, t) = if item.flag > 0 {
                (GREEN, "P")
            } else {
                (pal.red, "X")
            };
            ui.fill(f, 3.5, c);
            ui.label_center(t, f.cx(), f.cy() + 3.2, FontWeight::SemiBold, 8.6, WHITE);
            if item.flag < 0 && item.thumb.is_some() {
                ui.rect(a.inset(1.0), Rgba8::rgba(20, 20, 20, 120));
            }
        }
        if item.edited {
            ui.dot(a.right() - 8.0, a.y + 8.0, 3.6, Rgba8::rgba(0, 0, 0, 120));
            ui.dot(a.right() - 8.0, a.y + 8.0, 2.6, pal.red);
        }
        let ring = if st.filmstrip_index == Some(i) {
            Some((pal.lit, 2.0))
        } else if item.selected {
            Some((pal.amber, 2.0))
        } else if ui.is_hovered(target) {
            Some((pal.line_strong, 1.5))
        } else {
            None
        };
        if let Some((c, w)) = ring {
            ui.outline(a, 6.0, c, w);
        }
        ui.hit(a, target);
    }
}

fn modal(ui: &mut Ui<'_, '_>, w: f32, h: f32, card: (f32, f32), title: &str) -> Area {
    let pal = ui.pal;
    let full = Area::new(0.0, 0.0, w, h);
    ui.rect(full, SCRIM);
    ui.hit(full, HitTarget::CloseModal);
    let (cw, ch) = (card.0.min(w - 16.0), card.1.min(h - 16.0));
    let a = Area::new((w - cw) * 0.5, (h - ch) * 0.5, cw, ch);
    ui.card(a, 14.0, pal.panel, pal.line_strong);
    ui.hit(a, HitTarget::ModalBody);
    ui.fill(Area::new(a.x + 20.0, a.y + 22.0, 2.5, 14.0), 1.2, pal.red);
    ui.label(
        title,
        a.x + 30.0,
        a.y + 34.0,
        FontWeight::SemiBold,
        13.5,
        pal.text,
    );
    let close = Area::new(a.right() - 38.0, a.y + 17.0, 23.0, 23.0);
    ui.delete_button(close, HitTarget::CloseModal);
    Area::new(a.x + 20.0, a.y + 54.0, a.w - 40.0, a.h - 70.0)
}

pub fn draw_export(ui: &mut Ui<'_, '_>, st: &DarkroomState, w: f32, h: f32) {
    let pal = ui.pal;
    let o = &st.export_options;
    let jpeg = o.format == ExportFormat::Jpeg;
    let b = modal(ui, w, h, (452.0, 478.0), "Export");
    let mut y = b.y;
    let row = |ui: &mut Ui<'_, '_>, y: &mut f32, title: &str, items: &[Segment<'_>]| {
        ui.heading(title, b.x, *y);
        ui.segments(Area::new(b.x, *y + 16.0, b.w, 27.0), items);
        *y += 54.0;
    };

    let (all, picked, chosen) = (st.filmstrip.len(), st.picked_count(), st.selected_count());
    let labels = [
        "This photo".to_string(),
        format!("Folder ({all})"),
        format!("Picks ({picked})"),
        format!("Selected ({chosen})"),
    ];
    let scopes = [
        ExportScope::CurrentPhoto,
        ExportScope::AllInFolder,
        ExportScope::PickedOnly,
        ExportScope::Selected,
    ];
    let items: Vec<_> = labels
        .iter()
        .zip(scopes)
        .map(|(l, s)| Segment::new(l, HitTarget::ExportScope(s), st.export_scope == s))
        .collect();
    row(ui, &mut y, "PHOTOS", &items);

    let items = ExportFormat::ALL
        .map(|f| Segment::new(f.label(), HitTarget::ExportFormat(f), o.format == f));
    row(ui, &mut y, "FORMAT", &items);

    if jpeg {
        ui.heading("QUALITY", b.x, y);
        let value = o.quality.to_string();
        ui.label_right(
            &value,
            b.right(),
            y + 9.0,
            FontWeight::Medium,
            11.0,
            pal.text,
        );
        let track = Area::new(b.x, y + 27.0, b.w, 3.0);
        let t = (o.quality as f32 - 50.0) / 50.0;
        ui.fill(track, 1.5, pal.surface_2);
        ui.fill(Area::new(b.x, track.y, b.w * t, 3.0), 1.5, pal.lit);
        ui.dot(b.x + b.w * t, track.cy(), 6.0, pal.lit);
        ui.hit(
            Area::new(b.x, y + 16.0, b.w, 25.0),
            HitTarget::ExportQualitySlider,
        );
        y += 48.0;
    } else {
        let deep = o.format.supports_16_bit();
        let note = if deep {
            "16-bit keeps smooth gradients for further editing."
        } else {
            "WebP is saved without quality loss."
        };
        ui.heading("DEPTH", b.x, y);
        ui.note(note, b.x + 52.0, y - 1.0);
        if deep {
            let items = [
                Segment::new("8-bit", HitTarget::ExportSixteen(false), !o.sixteen_bit),
                Segment::new("16-bit", HitTarget::ExportSixteen(true), o.sixteen_bit),
            ];
            ui.segments(Area::new(b.x, y + 16.0, b.w, 27.0), &items);
        }
        y += 48.0;
    }

    ui.heading("LONG EDGE", b.x, y);
    if let Some((ew, eh)) = st.export_size() {
        let size = format!("{ew} × {eh} px");
        ui.label_right(
            &size,
            b.right(),
            y + 9.0,
            FontWeight::Medium,
            10.6,
            pal.muted,
        );
    }
    let edges = [
        ("Full", None),
        ("4096", Some(4096)),
        ("2048", Some(2048)),
        ("1080", Some(1080)),
    ];
    let custom = !edges.iter().any(|e| e.1 == o.max_long_edge);
    let items =
        edges.map(|(l, e)| Segment::new(l, HitTarget::ExportLongEdge(e), o.max_long_edge == e));
    ui.segments(Area::new(b.x, y + 16.0, b.w - 92.0, 27.0), &items);
    let value = match o.max_long_edge {
        Some(e) if custom => e.to_string(),
        _ => "Custom".to_string(),
    };
    let field = Area::new(b.right() - 86.0, y + 16.0, 86.0, 27.0);
    ui.field(field, &value, st, TextTarget::ExportEdge);
    y += 54.0;

    ui.heading("COLOR SPACE", b.x, y);
    if jpeg {
        ui.heading("COLOR DETAIL", b.x + b.w * 0.5 + 3.0, y);
    }
    let half = (b.w - 6.0) * 0.5;
    let items = [
        Segment::new("sRGB", HitTarget::ExportP3(false), !o.display_p3),
        Segment::new("Display P3", HitTarget::ExportP3(true), o.display_p3),
    ];
    ui.segments(
        Area::new(b.x, y + 16.0, if jpeg { half } else { b.w }, 27.0),
        &items,
    );
    if jpeg {
        let items = [
            Segment::new("Full 4:4:4", HitTarget::ExportChroma(true), o.full_chroma),
            Segment::new(
                "Small 4:2:0",
                HitTarget::ExportChroma(false),
                !o.full_chroma,
            ),
        ];
        ui.segments(Area::new(b.x + half + 6.0, y + 16.0, half, 27.0), &items);
    }
    y += 54.0;

    ui.heading("FILE NAME", b.x, y);
    let help = "{name} {seq} {w} {h} {rating}";
    ui.label_right(
        help,
        b.right(),
        y + 9.0,
        FontWeight::Regular,
        10.0,
        pal.muted,
    );
    let field = Area::new(b.x, y + 16.0, b.w, 28.0);
    ui.field(field, &o.name_template, st, TextTarget::ExportTemplate);
    let sample = format!("Example: {}", st.export_name_preview());
    let at = (b.x + 1.0, y + 59.0);
    ui.label_fit(&sample, at, b.w, FontWeight::Regular, 10.3, pal.muted);
    y += 70.0;

    let keep = Area::new(b.x, y, b.w, 22.0);
    ui.toggle(
        keep,
        "Keep camera details (EXIF)",
        o.keep_exif,
        HitTarget::ExportKeepExif,
    );
    y += 34.0;

    let go = Area::new(b.x, y, b.w, 36.0);
    let hot = ui.is_hovered(HitTarget::ExportConfirm);
    let (bg, fg) = if hot {
        (pal.red, WHITE)
    } else {
        (pal.lit, pal.on_lit)
    };
    ui.fill(go, 10.0, bg);
    let n = match st.export_scope {
        ExportScope::CurrentPhoto => 1,
        ExportScope::AllInFolder => all,
        ExportScope::PickedOnly => picked,
        ExportScope::Selected => chosen,
    };
    let label = match (st.export_scope, n) {
        (ExportScope::CurrentPhoto, _) => "Choose Name and Export…".to_string(),
        (_, 1) => "Choose Folder and Export 1 Photo…".to_string(),
        _ => format!("Choose Folder and Export {n} Photos…"),
    };
    ui.label_center(
        &label,
        go.cx(),
        go.cy() + 4.3,
        FontWeight::SemiBold,
        11.8,
        fg,
    );
    ui.hit(go, HitTarget::ExportConfirm);
}

pub fn draw_shortcuts(ui: &mut Ui<'_, '_>, w: f32, h: f32) {
    let pal = ui.pal;
    let rows = SHORTCUTS.len().div_ceil(2);
    let size = (680.0, 68.0 + rows as f32 * 25.0);
    let b = modal(ui, w, h, size, "Keyboard Shortcuts");
    let col = b.w * 0.5;
    for (i, s) in SHORTCUTS.iter().enumerate() {
        let x = b.x + (i / rows) as f32 * (col + 8.0);
        let y = b.y + (i % rows) as f32 * 25.0;
        let kw = ui.measure(s.keys, FontWeight::Medium, 10.4) + 14.0;
        ui.card(Area::new(x, y, kw, 19.0), 5.0, pal.surface, pal.line_strong);
        ui.label(
            s.keys,
            x + 7.0,
            y + 13.2,
            FontWeight::Medium,
            10.4,
            pal.text,
        );
        let at = (x + 134.0_f32.max(kw + 8.0), y + 13.4);
        ui.label_fit(
            s.description,
            at,
            col - 140.0,
            FontWeight::Regular,
            11.0,
            pal.muted,
        );
    }
}

pub fn draw_status(ui: &mut Ui<'_, '_>, st: &DarkroomState) {
    let pal = ui.pal;
    let c = st.canvas_area;
    let mut y = c.bottom() - 54.0;
    if let Some(run) = &st.export_run {
        let a = Area::new(c.cx() - 150.0, y - 8.0, 300.0, 46.0);
        ui.card(a, 11.0, pal.panel, pal.line_strong);
        ui.hit(a, HitTarget::ModalBody);
        let label = if run.total == 1 {
            "Exporting…".to_string()
        } else {
            format!(
                "Exporting {} of {}…",
                (run.done + 1).min(run.total),
                run.total
            )
        };
        ui.label(
            &label,
            a.x + 14.0,
            a.y + 19.0,
            FontWeight::Medium,
            11.3,
            pal.text,
        );
        let bar = Area::new(a.x + 14.0, a.y + 30.0, a.w - 28.0, 3.0);
        ui.fill(bar, 1.5, pal.surface_2);
        let t = (run.done as f32 / run.total.max(1) as f32).max(0.04);
        ui.fill(Area::new(bar.x, bar.y, bar.w * t, 3.0), 1.5, pal.red);
        if run.total > 1 {
            let stop = Area::new(a.right() - 58.0, a.y + 6.0, 46.0, 19.0);
            let hov = ui.is_hovered(HitTarget::ExportCancelRun);
            let ink = if hov { pal.text } else { pal.muted };
            ui.label_right(
                "Stop",
                stop.right() - 2.0,
                a.y + 19.0,
                FontWeight::Medium,
                11.0,
                ink,
            );
            ui.hit(stop, HitTarget::ExportCancelRun);
        }
        y -= 54.0;
    }
    if let Some(t) = &st.toast {
        let w = (ui.measure(&t.message, FontWeight::Medium, 11.5) + 32.0).min(c.w - 24.0);
        let a = Area::new(c.cx() - w * 0.5, y, w, 32.0);
        ui.card(a, 10.0, pal.lit, pal.lit);
        let at = (a.x + 16.0, a.cy() + 4.1);
        ui.label_fit(
            &t.message,
            at,
            a.w - 30.0,
            FontWeight::Medium,
            11.5,
            pal.on_lit,
        );
    }
    if let Some(e) = &st.error_message {
        let lines = wrap(ui, e, 330.0);
        let h = 88.0 + lines.len() as f32 * 17.0;
        let a = Area::new(c.cx() - 190.0, c.cy() - h * 0.5, 380.0, h);
        ui.card(a, 14.0, pal.panel, pal.line_strong);
        ui.hit(a, HitTarget::ModalBody);
        ui.fill(Area::new(a.x + 22.0, a.y + 22.0, 2.5, 14.0), 1.2, pal.red);
        let head = if st.display_name.is_empty() {
            "Cannot open that"
        } else {
            "Cannot open this photo"
        };
        ui.label(
            head,
            a.x + 32.0,
            a.y + 34.0,
            FontWeight::SemiBold,
            12.8,
            pal.text,
        );
        for (i, l) in lines.iter().enumerate() {
            let ly = a.y + 57.0 + i as f32 * 17.0;
            ui.label(l, a.x + 22.0, ly, FontWeight::Regular, 11.3, pal.muted);
        }
        let ok = Area::new(a.right() - 88.0, a.bottom() - 38.0, 68.0, 26.0);
        ui.button(ok, "OK", HitTarget::DismissError, false);
    }
}

fn wrap(ui: &Ui<'_, '_>, text: &str, width: f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let last = lines.last_mut().expect("starts with one line");
        let next = if last.is_empty() {
            word.to_string()
        } else {
            format!("{last} {word}")
        };
        if last.is_empty() || ui.measure(&next, FontWeight::Regular, 11.3) <= width {
            *last = next;
        } else {
            lines.push(word.to_string());
        }
    }
    lines.truncate(8);
    lines
}
