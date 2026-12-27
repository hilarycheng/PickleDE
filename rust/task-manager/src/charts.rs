use crate::{palette::Palette, samples::System};
use gtk::{
    cairo::{Context, FontSlant, FontWeight, LineCap, LineJoin},
    gdk::RGBA,
};
use std::collections::VecDeque;

pub const METRICS: [&str; 4] = ["CPU", "Memory", "Disk I/O", "Network"];

pub fn amount(mut value: f64) -> String {
    if value < 0. {
        return "—".into();
    }
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut unit = 0;
    while value >= 1024. && unit < units.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    if unit != 0 && value < 100. {
        format!("{value:.1} {}", units[unit])
    } else {
        format!("{value:.0} {}", units[unit])
    }
}

fn speed(value: f64) -> String {
    if value < 0. {
        "—".into()
    } else {
        format!("{}/s", amount(value))
    }
}

fn ink(ctx: &Context, color: RGBA, opacity: f64) {
    ctx.set_source_rgba(
        color.red().into(),
        color.green().into(),
        color.blue().into(),
        opacity,
    );
}

fn text(ctx: &Context, label: &str, x: f64, y: f64, size: f64, color: RGBA, bold: bool) {
    ctx.select_font_face(
        "Inter",
        FontSlant::Normal,
        if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        },
    );
    ctx.set_font_size(size);
    ink(ctx, color, 1.);
    let x = if x < 0. {
        -x - ctx.text_extents(label).map_or(0., |m| m.x_advance())
    } else {
        x
    };
    ctx.move_to(x, y);
    let _ = ctx.show_text(label);
}

fn trend(
    ctx: &Context,
    history: &VecDeque<System>,
    k: usize,
    theme: Palette,
    bounds: [f64; 4],
    large: bool,
) {
    let [x, y, w, h] = bounds;
    if w < 28. || h < 8. {
        return;
    }
    let channels = if k < 2 { 1 } else { 2 };
    let max = if k < 2 {
        100.
    } else {
        history
            .iter()
            .flat_map(|s| s.metrics[k])
            .fold(1024_f64, |peak, v| peak.max(v * 1.08))
    };
    if large {
        if k >= 2 && w > 228. {
            text(
                ctx,
                &format!("Scale   {}", speed(max)),
                -x - w,
                28.,
                12.,
                theme.muted,
                false,
            );
        }
        ink(ctx, theme.ink, 0.09);
        ctx.set_line_width(1.);
        for i in 0..=4 {
            let py = y + (h * i as f64 / 4.).floor() + 0.5;
            ctx.move_to(x, py);
            ctx.line_to(x + w, py);
        }
        for i in 0..=6 {
            let px = x + (w * i as f64 / 6.).floor() + 0.5;
            ctx.move_to(px, y);
            ctx.line_to(px, y + h);
        }
        let _ = ctx.stroke();
    }
    ctx.set_line_join(LineJoin::Round);
    ctx.set_line_cap(LineCap::Round);
    ctx.set_line_width(if large { 2. } else { 1.6 });
    for j in 0..channels {
        let color = if j == 0 { theme.accent } else { theme.second };
        let mut first = None;
        let mut last = 0.;
        let span = history.len().max(8);
        for i in 0..=history.len() {
            let value = history.get(i).map_or(-1., |s| s.metrics[k][j]);
            if value < 0. {
                if let Some(start) = first.take() {
                    ink(ctx, color, 0.95);
                    let _ = ctx.stroke_preserve();
                    ctx.line_to(last, y + h);
                    ctx.line_to(start, y + h);
                    ctx.close_path();
                    ink(ctx, color, if large { 0.11 } else { 0.18 });
                    let _ = ctx.fill();
                }
                continue;
            }
            let px = x + w * (span - history.len() + i) as f64 / (span - 1) as f64;
            let py = y + h - h * value / max;
            if first.is_none() {
                first = Some(px);
                ctx.move_to(px, py);
            }
            ctx.line_to(px, py);
            last = px;
        }
    }
}

pub fn draw(
    ctx: &Context,
    history: &VecDeque<System>,
    k: usize,
    theme: Palette,
    w: f64,
    h: f64,
    large: bool,
) {
    let Some(s) = history.back() else { return };
    let [a, b] = s.metrics[k];
    let primary = if a < 0. || k >= 2 && b < 0. {
        "—".into()
    } else if k < 2 {
        format!("{a:.1}%")
    } else {
        speed(a + b)
    };
    let compact = large && h < 160.;
    let pad = if large && !compact { 18. } else { 12. };
    text(
        ctx,
        METRICS[k],
        pad,
        pad + 9.,
        if large { 15. } else { 13. },
        if large { theme.ink } else { theme.muted },
        true,
    );
    let font = if compact {
        21.
    } else if large {
        28.
    } else if w < 160. && k >= 2 {
        15.
    } else {
        19.
    };
    text(
        ctx,
        &primary,
        pad,
        pad + if large && !compact { 44. } else { 35. },
        font,
        theme.ink,
        true,
    );
    if !large {
        let x = ctx
            .text_extents(&primary)
            .map_or(132., |ext| ext.x_advance() + pad * 2.);
        trend(
            ctx,
            history,
            k,
            theme,
            [x, 13., w - x - pad, h - 26.],
            false,
        );
        return;
    }
    trend(
        ctx,
        history,
        k,
        theme,
        if compact {
            [pad, 55., w - pad * 2., h - 92.]
        } else {
            [pad, 78., w - pad * 2., h - 124.]
        },
        true,
    );
    let (left, right) = match k {
        0 => (format!("{} logical processors", s.cores), "0 – 100%".into()),
        1 if a >= 0. => {
            let swap = if s.swap > 0 && s.free_swap <= s.swap {
                format!(
                    "Swap   {} of {}",
                    amount((s.swap - s.free_swap) as f64),
                    amount(s.swap as f64)
                )
            } else {
                "Swap off".into()
            };
            if w >= 300. {
                text(ctx, &swap, pad - w, 28., 12., theme.muted, false);
            }
            (
                format!(
                    "{} of {} used",
                    amount((s.total - s.available) as f64),
                    amount(s.total as f64)
                ),
                format!("{} available", amount(s.available as f64)),
            )
        }
        1 => ("Unavailable".into(), String::new()),
        2 => (
            format!("Read   {}", speed(a)),
            format!("Write   {}", speed(b)),
        ),
        _ => (
            format!("Receive   {}", speed(a)),
            format!("Send   {}", speed(b)),
        ),
    };
    text(ctx, &left, pad, h - 17., 13., theme.accent, false);
    let width = |s: &str| ctx.text_extents(s).map_or(0., |t| t.x_advance());
    if width(&left) + width(&right) + 3. * pad < w {
        text(
            ctx,
            &right,
            pad - w,
            h - 17.,
            13.,
            if k >= 2 { theme.second } else { theme.muted },
            false,
        );
    }
}

pub fn icon(ctx: &Context, theme: Palette) {
    ink(ctx, theme.accent, 1.);
    ctx.set_line_width(2.);
    ctx.set_line_join(LineJoin::Round);
    ctx.set_line_cap(LineCap::Round);
    ctx.move_to(1., 12.);
    for (x, y) in [(6., 12.), (9., 4.), (13., 18.), (16., 10.), (21., 10.)] {
        ctx.line_to(x, y);
    }
    let _ = ctx.stroke();
}
