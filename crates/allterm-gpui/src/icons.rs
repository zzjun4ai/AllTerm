use gpui::{canvas, div, point, prelude::*, px, Bounds, Hsla, PathBuilder, Pixels};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Terminal,
    Activity,
    Folder,
    Settings,
    PanelLeft,
    Search,
    Plus,
    Split,
    ChevronDown,
    ChevronRight,
    Edit,
    Copy,
    Trash,
    Refresh,
    Pin,
    Close,
    Shield,
    Server,
}

/// Renders a crisp, unified linear vector icon on a 24x24 virtual grid.
pub fn icon(kind: Icon, size_px: f32, color: Hsla) -> impl IntoElement {
    let stroke_w = (size_px * 0.095).clamp(1.25, 2.0);
    div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds: Bounds<Pixels>, _, window, _cx| {
                    let ox = f32::from(bounds.origin.x);
                    let oy = f32::from(bounds.origin.y);
                    let sx = f32::from(bounds.size.width) / 24.0;
                    let sy = f32::from(bounds.size.height) / 24.0;
                    let pt = |x: f32, y: f32| point(px(ox + x * sx), px(oy + y * sy));

                    let stroke_poly = |pts: &[(f32, f32)], close: bool, w: &mut gpui::Window| {
                        if pts.len() < 2 {
                            return;
                        }
                        let mut b = PathBuilder::stroke(px(stroke_w));
                        b.move_to(pt(pts[0].0, pts[0].1));
                        for &(x, y) in &pts[1..] {
                            b.line_to(pt(x, y));
                        }
                        if close {
                            b.close();
                        }
                        if let Ok(path) = b.build() {
                            w.paint_path(path, color);
                        }
                    };

                    let stroke_rect = |x: f32, y: f32, rw: f32, rh: f32, w: &mut gpui::Window| {
                        stroke_poly(
                            &[(x, y), (x + rw, y), (x + rw, y + rh), (x, y + rh)],
                            true,
                            w,
                        );
                    };

                    let stroke_circle = |cx: f32, cy: f32, r: f32, w: &mut gpui::Window| {
                        let segs = 16;
                        let mut pts = Vec::with_capacity(segs);
                        for i in 0..segs {
                            let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
                            pts.push((cx + r * a.cos(), cy + r * a.sin()));
                        }
                        stroke_poly(&pts, true, w);
                    };

                    match kind {
                        Icon::Terminal => {
                            // Outer terminal frame
                            stroke_rect(3.0, 4.0, 18.0, 16.0, window);
                            // Prompt chevron >
                            stroke_poly(&[(7.0, 9.5), (10.5, 12.5), (7.0, 15.5)], false, window);
                            // Underscore cursor _
                            stroke_poly(&[(12.5, 15.5), (17.0, 15.5)], false, window);
                        }
                        Icon::Activity => {
                            // Server pulse waveform
                            stroke_poly(
                                &[
                                    (2.5, 12.5),
                                    (6.5, 12.5),
                                    (9.5, 5.0),
                                    (14.5, 19.0),
                                    (17.5, 12.5),
                                    (21.5, 12.5),
                                ],
                                false,
                                window,
                            );
                        }
                        Icon::Folder => {
                            stroke_poly(
                                &[
                                    (3.0, 6.0),
                                    (9.5, 6.0),
                                    (11.5, 8.5),
                                    (21.0, 8.5),
                                    (21.0, 19.0),
                                    (3.0, 19.0),
                                ],
                                true,
                                window,
                            );
                        }
                        Icon::Settings => {
                            // Clean sliders / gear representation
                            stroke_circle(12.0, 12.0, 3.2, window);
                            stroke_circle(12.0, 12.0, 7.2, window);
                            for i in 0..8 {
                                let a = (i as f32 / 8.0) * std::f32::consts::TAU;
                                let x1 = 12.0 + 7.2 * a.cos();
                                let y1 = 12.0 + 7.2 * a.sin();
                                let x2 = 12.0 + 9.8 * a.cos();
                                let y2 = 12.0 + 9.8 * a.sin();
                                stroke_poly(&[(x1, y1), (x2, y2)], false, window);
                            }
                        }
                        Icon::PanelLeft => {
                            stroke_rect(3.0, 4.0, 18.0, 16.0, window);
                            stroke_poly(&[(9.0, 4.0), (9.0, 20.0)], false, window);
                        }
                        Icon::Search => {
                            stroke_circle(10.5, 10.5, 6.2, window);
                            stroke_poly(&[(15.2, 15.2), (20.5, 20.5)], false, window);
                        }
                        Icon::Plus => {
                            stroke_poly(&[(12.0, 5.0), (12.0, 19.0)], false, window);
                            stroke_poly(&[(5.0, 12.0), (19.0, 12.0)], false, window);
                        }
                        Icon::Split => {
                            stroke_rect(3.0, 4.0, 18.0, 16.0, window);
                            stroke_poly(&[(12.0, 4.0), (12.0, 20.0)], false, window);
                        }
                        Icon::ChevronDown => {
                            stroke_poly(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)], false, window);
                        }
                        Icon::ChevronRight => {
                            stroke_poly(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)], false, window);
                        }
                        Icon::Edit => {
                            stroke_poly(
                                &[
                                    (4.0, 20.0),
                                    (5.5, 15.0),
                                    (16.0, 4.5),
                                    (19.5, 8.0),
                                    (9.0, 18.5),
                                ],
                                true,
                                window,
                            );
                        }
                        Icon::Copy => {
                            stroke_rect(9.0, 9.0, 11.0, 11.0, window);
                            stroke_poly(
                                &[(6.0, 15.0), (4.0, 15.0), (4.0, 4.0), (15.0, 4.0), (15.0, 6.0)],
                                false,
                                window,
                            );
                        }
                        Icon::Trash => {
                            stroke_poly(&[(4.0, 7.0), (20.0, 7.0)], false, window);
                            stroke_poly(&[(9.0, 7.0), (9.0, 4.5), (15.0, 4.5), (15.0, 7.0)], false, window);
                            stroke_poly(
                                &[(6.0, 7.0), (7.0, 20.0), (17.0, 20.0), (18.0, 7.0)],
                                false,
                                window,
                            );
                            stroke_poly(&[(10.0, 11.0), (10.0, 16.5)], false, window);
                            stroke_poly(&[(14.0, 11.0), (14.0, 16.5)], false, window);
                        }
                        Icon::Refresh => {
                            let mut pts = Vec::new();
                            for i in 0..=12 {
                                let a = -0.3 + (i as f32 / 12.0) * 4.8;
                                pts.push((12.0 + 7.2 * a.cos(), 12.0 + 7.2 * a.sin()));
                            }
                            stroke_poly(&pts, false, window);
                            stroke_poly(&[(18.8, 5.5), (19.0, 10.0), (14.6, 9.8)], false, window);
                        }
                        Icon::Pin => {
                            stroke_poly(
                                &[(9.0, 4.0), (15.0, 4.0), (14.0, 11.0), (17.0, 14.0), (7.0, 14.0), (10.0, 11.0)],
                                true,
                                window,
                            );
                            stroke_poly(&[(12.0, 14.0), (12.0, 20.5)], false, window);
                        }
                        Icon::Close => {
                            stroke_poly(&[(6.0, 6.0), (18.0, 18.0)], false, window);
                            stroke_poly(&[(18.0, 6.0), (6.0, 18.0)], false, window);
                        }
                        Icon::Shield => {
                            stroke_poly(
                                &[
                                    (12.0, 3.0),
                                    (19.0, 6.0),
                                    (19.0, 12.0),
                                    (12.0, 21.0),
                                    (5.0, 12.0),
                                    (5.0, 6.0),
                                ],
                                true,
                                window,
                            );
                        }
                        Icon::Server => {
                            stroke_rect(3.5, 4.0, 17.0, 6.5, window);
                            stroke_rect(3.5, 13.5, 17.0, 6.5, window);
                            stroke_poly(&[(7.0, 7.2), (8.2, 7.2)], false, window);
                            stroke_poly(&[(7.0, 16.7), (8.2, 16.7)], false, window);
                        }
                    }
                },
            )
            .size_full(),
        )
}
