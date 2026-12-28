//! One stroke family shared by the panel, shortcut dock and status indicators.
use crate::model::Glyph;
use cairo::{Context, LineCap, LineJoin};
use std::f64::consts::{PI, TAU};

pub fn round(c: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.).min(h / 2.).max(0.);
    if r == 0. {
        c.rectangle(x, y, w, h);
        return;
    }
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -PI / 2., 0.);
    c.arc(x + w - r, y + h - r, r, 0., PI / 2.);
    c.arc(x + r, y + h - r, r, PI / 2., PI);
    c.arc(x + r, y + r, r, PI, PI * 1.5);
    c.close_path();
}

pub fn icon(c: &Context, g: Glyph, x: f64, y: f64, size: f64) -> cairo::Result<()> {
    use Glyph::*;
    c.save()?;
    c.translate(x, y);
    c.scale(size / 20., size / 20.);
    c.set_line_width(1.85);
    c.set_line_cap(LineCap::Round);
    c.set_line_join(LineJoin::Round);
    let circle = |x, y, r| {
        c.new_sub_path();
        c.arc(x, y, r, 0., TAU);
    };
    let line = |x, y, x1, y1| {
        c.move_to(x, y);
        c.line_to(x1, y1);
    };
    match g {
        Grid => {
            for i in [3., 11.] {
                for j in [3., 11.] {
                    round(c, i, j, 6., 6., 1.45)
                }
            }
            c.fill()?;
        }
        Picker => {
            for i in [4., 10., 16.] {
                for j in [4., 10., 16.] {
                    circle(i, j, 1.42)
                }
            }
            c.fill()?;
        }
        Diamond => {
            line(2., 10., 10., 2.);
            c.line_to(18., 10.);
            c.line_to(10., 18.);
            c.close_path();
            circle(10., 10., 2.);
            c.stroke()?;
        }
        Menu => {
            for y in [5., 10., 15.] {
                line(3., y, 17., y);
            }
            c.stroke()?;
        }
        Power => {
            c.arc(10., 10.5, 7., -0.94, PI + 0.94);
            line(10., 2., 10., 10.);
            c.stroke()?;
        }
        Cog => {
            for i in 0..8 {
                let a = i as f64 * PI / 4.;
                for (r, s) in [(6.4, -0.24), (8.3, -0.152), (8.3, 0.152), (6.4, 0.24)] {
                    let (x, y) = (10. + r * (a + s).cos(), 10. + r * (a + s).sin());
                    if !c.has_current_point()? {
                        c.move_to(x, y);
                    } else {
                        c.line_to(x, y);
                    }
                }
            }
            c.close_path();
            circle(10., 10., 2.7);
            c.set_line_width(1.55);
            c.stroke()?;
        }
        Clock => {
            circle(10., 10., 7.65);
            line(10., 5.6, 10., 10.2);
            c.line_to(13.4, 12.5);
            c.stroke()?;
        }
        Processor => {
            round(c, 4., 4., 12., 12., 2.5);
            round(c, 7., 7., 6., 6., 1.);
            for p in [7., 10., 13.] {
                line(p, 2., p, 4.);
                line(p, 16., p, 18.);
                line(2., p, 4., p);
                line(16., p, 18., p);
            }
            c.set_line_width(1.5);
            c.stroke()?;
        }
        Ram => {
            round(c, 1.8, 4.5, 16.4, 9.6, 1.6);
            for x in [5., 8.3, 11.6, 15.] {
                line(x, 8., x, 10.8);
                line(x, 14., x, 16.);
            }
            c.stroke()?;
        }
        Disk => {
            line(2., 12., 5., 4.3);
            c.line_to(15., 4.3);
            c.line_to(18., 12.);
            round(c, 2., 11., 16., 5.5, 1.75);
            line(5., 13.8, 6., 13.8);
            c.stroke()?;
        }
        Wired => {
            round(c, 2.5, 4., 15., 10., 1.5);
            line(10., 14., 10., 17.);
            line(6.5, 17., 13.5, 17.);
            c.stroke()?;
        }
        Display => {
            round(c, 2., 4., 16., 11., 1.6);
            line(5., 17.5, 15., 17.5);
            line(5., 11., 8., 8.);
            c.line_to(11., 11.);
            c.line_to(15., 7.);
            c.stroke()?;
        }
        Wifi => {
            for r in [6.2, 10., 13.9] {
                c.new_sub_path();
                c.arc(10., 18., r, -2.25, -PI + 2.25);
            }
            c.stroke()?;
            circle(10., 15.4, 1.35);
            c.fill()?;
        }
        Offline => {
            line(3., 3., 17., 17.);
            line(12., 4., 17., 4.);
            c.line_to(17., 10.);
            line(3., 9., 3., 14.);
            c.line_to(8., 14.);
            c.stroke()?;
        }
        Bluetooth => {
            line(5., 5.5, 15., 14.2);
            c.line_to(9.3, 18.4);
            c.line_to(9.3, 1.6);
            c.line_to(15., 5.9);
            c.line_to(5., 14.5);
            c.stroke()?;
        }
        Speaker | Mute => {
            line(2., 7.4, 5., 7.4);
            c.line_to(9.5, 3.8);
            c.line_to(9.5, 16.2);
            c.line_to(5., 12.6);
            c.line_to(2., 12.6);
            c.close_path();
            c.fill()?;
            if g == Speaker {
                for r in [5., 8.25] {
                    c.new_sub_path();
                    c.arc(9.3, 10., r, -0.74, 0.74);
                }
            } else {
                line(13., 7.8, 17.5, 12.2);
                line(17.5, 7.8, 13., 12.2);
            }
            c.stroke()?;
        }
        Battery => {
            round(c, 2., 5., 14., 10., 1.75);
            line(18.5, 9., 18.5, 11.);
            line(5., 8., 5., 12.);
            line(8., 8., 8., 12.);
            c.stroke()?;
        }
        Moon => {
            c.arc(10., 10., 8., 0.21, 4.5);
            c.curve_to(4., 9., 11., 16., 17.82, 11.67);
            c.close_path();
            c.stroke()?;
        }
        Cloud | Rain | Storm => {
            c.move_to(5., 13.);
            c.curve_to(0., 13., 0., 6., 5., 6.);
            c.curve_to(6., 0., 15., 0., 15., 7.);
            c.curve_to(20., 7., 20., 13., 15., 13.);
            c.close_path();
            if g == Rain {
                for x in [6., 10., 14.] {
                    line(x, 16., x - 1., 18.);
                }
            } else if g == Storm {
                c.move_to(11., 13.);
                c.line_to(8., 16.);
                c.line_to(12., 16.);
                c.line_to(9., 19.);
            }
            c.stroke()?;
        }
        Sun => {
            circle(10., 10., 4.);
            for n in 0..8 {
                let a = n as f64 * PI / 4.;
                let (dx, dy) = a.sin_cos();
                line(10. + dx * 7., 10. + dy * 7., 10. + dx * 8.5, 10. + dy * 8.5);
            }
            c.stroke()?;
        }
        Radio => {
            round(c, 2., 6., 16., 11., 2.);
            line(3., 6., 15., 2.);
            circle(7., 11.5, 2.5);
            line(12., 10., 15., 10.);
            line(12., 13., 15., 13.);
            c.stroke()?;
        }
        Music => {
            line(7., 14., 7., 4.4);
            c.line_to(16., 2.5);
            c.line_to(16., 12.5);
            c.stroke()?;
            circle(5., 14., 2.75);
            circle(14., 12.5, 2.75);
            c.fill()?;
        }
        Thermometer => {
            c.arc(10., 13.4, 4., -1., PI + 1.);
            c.line_to(7.8, 4.5);
            c.arc(10., 4.5, 2.2, PI, TAU);
            c.close_path();
            c.stroke()?;
            line(10., 9.5, 10., 13.);
            c.stroke()?;
        }
        Speed => {
            c.arc(10., 12., 7.6, PI - 0.48, TAU + 0.48);
            line(9., 13., 13., 8.);
            c.stroke()?;
            circle(9., 13., 1.5);
            c.fill()?;
        }
        Terminal => {
            round(c, 2., 3., 16., 14., 2.5);
            line(5., 7., 8., 10.);
            c.line_to(5., 13.);
            line(10., 13., 14., 13.);
            c.stroke()?;
        }
        Folder => {
            line(2., 16., 2., 4.);
            c.line_to(8., 4.);
            c.line_to(10., 6.);
            c.line_to(18., 6.);
            c.line_to(18., 16.);
            c.close_path();
            line(2., 9., 18., 9.);
            c.stroke()?;
        }
        Brush => {
            c.move_to(9., 17.5);
            c.curve_to(0., 17., 0., 4., 8., 2.5);
            c.curve_to(19., 0., 22., 12., 14., 12.);
            c.curve_to(8., 11., 16., 18., 9., 17.5);
            c.close_path();
            c.stroke()?;
            for (x, y) in [(5.5, 10.), (7.7, 6.), (12.1, 5.4), (14.8, 8.5)] {
                circle(x, y, 1.2);
            }
            c.fill()?;
        }
        Editor => {
            line(3., 17., 4., 12.5);
            c.line_to(14., 2.5);
            c.line_to(17.5, 6.);
            c.line_to(7.5, 16.);
            c.close_path();
            line(4., 12.5, 7.5, 16.);
            c.stroke()?;
        }
        Share => {
            round(c, 2., 3., 16., 11., 1.8);
            line(10., 18., 10., 8.);
            line(7., 11., 10., 8.);
            c.line_to(13., 11.);
            c.stroke()?;
        }
        Tray(..) => {
            circle(10., 10., 6.5);
            c.stroke()?;
            circle(10., 10., 2.5);
            c.fill()?;
        }
        None => {}
    }
    c.restore()
}
