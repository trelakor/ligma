//! Icons Figma's overlay places by name (its `Images`), each drawn into the
//! unit square its command's transform places. Ligma draws its own of each,
//! made to look as Figma's do

use skia_safe::{paint, Canvas, Color4f, Paint, PathBuilder, RRect, Rect};

/// Lines with rounded ends and corners
fn line(color: Color4f, width: f32) -> Paint {
    let mut paint = Paint::new(color, None);
    paint.set_anti_alias(true);
    paint.set_style(paint::Style::Stroke);
    paint.set_stroke_width(width);
    paint.set_stroke_join(paint::Join::Round);
    paint.set_stroke_cap(paint::Cap::Round);
    paint
}

/// Draws icon `name`, tinted or as it is, false for one Ligma doesn't have
pub fn draw(canvas: &Canvas, name: &str, tint: Option<Color4f>, opacity: f32) -> bool {
    let color = tint.unwrap_or(Color4f::new(0.0, 0.0, 0.0, 1.0));
    let color = Color4f::new(color.r, color.g, color.b, color.a * opacity);
    match name {
        "AI_SPARKLE_OUTLINE" | "AI_SPARKLE" | "AI_ASSISTANT_FILLED" => {
            // A star of four rounded points, a quarter at a time
            let mut path = PathBuilder::new();
            for (i, (x, y)) in [(0.0f32, -1.0f32), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)].into_iter().enumerate() {
                // A sixteenth out along this point, and toward the next
                let at = |out: f32, side: f32| ((8.0 + x * out - y * side) / 16.0, (8.0 + y * out + x * side) / 16.0);
                if i == 0 {
                    path.move_to(at(4.9, -0.8));
                } else {
                    path.line_to(at(4.9, -0.8));
                }
                path.quad_to(at(6.0, 0.0), at(4.9, 0.8));
                path.line_to(at(2.7, 1.6));
                path.quad_to(at(1.9, 1.9), at(1.6, 2.7));
            }
            path.close();
            let mut paint = Paint::new(color, None);
            paint.set_anti_alias(true);
            if name == "AI_SPARKLE_OUTLINE" {
                paint.set_style(paint::Style::Stroke);
                paint.set_stroke_width(1.0 / 16.0);
                paint.set_stroke_join(paint::Join::Round);
            }
            canvas.draw_path(&path.detach(), &paint);
            true
        }
        "READY_FOR_DEV" | "READY_FOR_DEV_MENU" => {
            // Angle brackets either side of a slash
            let mut path = PathBuilder::new();
            for side in [1.0, -1.0] {
                let x = |x: f32| (8.0 + x * side) / 16.0;
                path.move_to((x(-3.4), 5.2 / 16.0)).line_to((x(-6.1), 0.5)).line_to((x(-3.4), 10.8 / 16.0));
            }
            path.move_to((9.6 / 16.0, 2.7 / 16.0)).line_to((6.4 / 16.0, 13.3 / 16.0));
            canvas.draw_path(&path.detach(), &line(color, 1.0 / 16.0));
            true
        }
        "STATUS_COMPLETED" => {
            let mut path = PathBuilder::new();
            path.move_to((4.3 / 16.0, 8.1 / 16.0)).line_to((7.5 / 16.0, 11.3 / 16.0)).line_to((12.3 / 16.0, 4.0 / 16.0));
            canvas.draw_path(&path.detach(), &line(color, 1.0 / 16.0));
            true
        }
        "STATUS_PILL_CHEVRON" => {
            let mut path = PathBuilder::new();
            path.move_to((6.0 / 16.0, 7.1 / 16.0)).line_to((8.5 / 16.0, 9.5 / 16.0)).line_to((11.0 / 16.0, 7.1 / 16.0));
            canvas.draw_path(&path.detach(), &line(color, 1.0 / 16.0));
            true
        }
        "PLUS_SIGN" | "ICON_CLOSE" => {
            let mut paint = Paint::new(color, None);
            paint.set_anti_alias(true);
            paint.set_style(paint::Style::Stroke);
            paint.set_stroke_width(1.0 / 16.0);
            if name == "ICON_CLOSE" {
                canvas.draw_line((0.3, 0.3), (0.7, 0.7), &paint);
                canvas.draw_line((0.7, 0.3), (0.3, 0.7), &paint);
            } else {
                canvas.draw_line((0.5, 0.25), (0.5, 0.75), &paint);
                canvas.draw_line((0.25, 0.5), (0.75, 0.5), &paint);
            }
            true
        }
        "SPEC_ICON" => {
            // A page with lines of text and two dots at its top right
            let unit = 1.0 / 16.0;
            let mut paint = Paint::new(color, None);
            paint.set_anti_alias(true);
            paint.set_style(paint::Style::Stroke);
            paint.set_stroke_width(unit);
            let page = Rect::from_ltrb(3.5 * unit, 2.0 * unit, 12.5 * unit, 14.0 * unit);
            canvas.draw_round_rect(page, 1.5 * unit, 1.5 * unit, &paint);
            for y in [7.0, 9.25, 11.5] {
                canvas.draw_line((5.5 * unit, y * unit), (10.5 * unit, y * unit), &paint);
            }
            paint.set_style(paint::Style::Fill);
            canvas.draw_circle((8.25 * unit, 4.5 * unit), 0.6 * unit, &paint);
            canvas.draw_circle((10.25 * unit, 4.5 * unit), 0.6 * unit, &paint);
            true
        }
        _ => prototype(canvas, name, opacity),
    }
}

/// Those on a prototype's connections, 24 units wide, black where they're
/// on the light color of one that isn't picked
fn prototype(canvas: &Canvas, name: &str, opacity: f32) -> bool {
    let kind = name.trim_end_matches("_UI3");
    let light = kind.trim_end_matches("_DARK");
    let white = if light.len() < kind.len() { 0.0 } else { 1.0 };
    let mut path = PathBuilder::new();
    let window = |path: &mut PathBuilder| {
        path.add_rrect(RRect::new_rect_xy(Rect::from_ltrb(6.5, 6.5, 17.5, 17.5), 1.0, 1.0), None, None);
    };
    match light {
        // A window with a play button in it
        "STARTING_FRAME_PREVIEW" => {
            window(&mut path);
            path.move_to((6.5, 8.6)).line_to((17.5, 8.6));
            path.move_to((10.6, 11.2)).line_to((14.4, 13.2)).line_to((10.6, 15.2)).close();
        }
        // One with another added over its corner
        "OPEN_OVERLAY" => {
            path.move_to((17.0, 11.0)).line_to((17.0, 8.0)).quad_to((17.0, 6.5), (15.5, 6.5)).line_to((8.0, 6.5)).quad_to((6.5, 6.5), (6.5, 8.0));
            path.line_to((6.5, 15.5)).quad_to((6.5, 17.0), (8.0, 17.0)).line_to((12.0, 17.0));
            path.add_circle((15.2, 15.2), 3.4, None);
            path.move_to((13.5, 15.2)).line_to((16.9, 15.2)).move_to((15.2, 13.5)).line_to((15.2, 16.9));
        }
        "CONNECTION_BACK" => {
            path.move_to((14.0, 16.5)).line_to((15.5, 16.5)).cubic_to((19.5, 16.5), (19.5, 10.5), (15.5, 10.5)).line_to((5.8, 10.5));
            path.move_to((8.6, 7.6)).line_to((5.5, 10.5)).line_to((8.6, 13.4));
        }
        "CONNECTION_CLOSE" => {
            window(&mut path);
            path.move_to((10.0, 10.0)).line_to((14.0, 14.0)).move_to((14.0, 10.0)).line_to((10.0, 14.0));
        }
        // Two links of a chain
        "CONNECTION_URL" => {
            path.move_to((11.0, 8.5)).line_to((12.0, 7.5)).cubic_to((15.0, 4.5), (19.5, 9.0), (16.5, 12.0)).line_to((15.5, 13.0));
            path.move_to((13.0, 15.5)).line_to((12.0, 16.5)).cubic_to((9.0, 19.5), (4.5, 15.0), (7.5, 12.0)).line_to((8.5, 11.0));
            path.move_to((10.0, 14.0)).line_to((14.0, 10.0));
        }
        // A variable's hexagon
        "CONNECTION_SET_VARIABLE" | "CONNECTION_SET_VARIABLE_MODE" | "CONNECTION_BIND" => {
            path.move_to((12.0, 6.2)).line_to((17.0, 9.1)).line_to((17.0, 14.9)).line_to((12.0, 17.8)).line_to((7.0, 14.9)).line_to((7.0, 9.1)).close();
            path.add_circle((12.0, 12.0), 1.8, None);
        }
        // One way or the other
        "CONNECTION_CONDITIONAL" => {
            path.move_to((6.5, 12.0)).line_to((10.0, 12.0)).line_to((14.0, 8.0)).line_to((17.0, 8.0)).move_to((10.0, 12.0)).line_to((14.0, 16.0)).line_to((17.0, 16.0));
            path.move_to((15.2, 6.0)).line_to((17.2, 8.0)).line_to((15.2, 10.0)).move_to((15.2, 14.0)).line_to((17.2, 16.0)).line_to((15.2, 18.0));
        }
        "CONNECTION_UPDATE_MEDIA_PLAY" => {
            path.move_to((9.0, 7.0)).line_to((17.0, 12.0)).line_to((9.0, 17.0)).close();
        }
        "CONNECTION_UPDATE_MEDIA_SKIP" => {
            path.move_to((8.0, 7.5)).line_to((15.0, 12.0)).line_to((8.0, 16.5)).close().move_to((17.0, 7.5)).line_to((17.0, 16.5));
        }
        "CONNECTION_UPDATE_MEDIA_MUTE" => {
            path.move_to((6.5, 10.0)).line_to((9.0, 10.0)).line_to((12.0, 7.0)).line_to((12.0, 17.0)).line_to((9.0, 14.0)).line_to((6.5, 14.0)).close();
            path.move_to((14.5, 10.3)).line_to((17.9, 13.7)).move_to((17.9, 10.3)).line_to((14.5, 13.7));
        }
        _ => return false,
    }
    canvas.save();
    canvas.scale((1.0 / 24.0, 1.0 / 24.0));
    canvas.draw_path(&path.detach(), &line(Color4f::new(white, white, white, opacity), 1.0));
    canvas.restore();
    true
}
