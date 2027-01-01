//! What Figma draws over its canvas, selections, handles, guides and labels,
//! as it sent it while each was brought up (scripts/feel/states.py), drawn on
//! gray with no GPU

use crate::native_renderer::fast::HashMap;
use std::sync::OnceLock;

use super::super::super::overlay::{self, Decoder};
use super::super::super::tree::Frame;
use super::picture::Picture;
use super::{approved, data, fail, recorded, Fixture};

/// All of them once, as each frame of a recording goes on from what those
/// before it had
fn drawn() -> &'static HashMap<String, Result<Picture, String>> {
    static DRAWN: OnceLock<HashMap<String, Result<Picture, String>>> = OnceLock::new();
    DRAWN.get_or_init(|| {
        // Figma's own is Inter too, whose signs and narrow spaces its labels
        // have, which the site's goes without
        overlay::add_font("Inter", &std::fs::read(data().join("inter.ttf")).unwrap()).unwrap();
        let mut states = HashMap::default();
        for name in recorded("overlays") {
            states.extend(play(&Fixture::open(&data().join(format!("overlays/{name}.zip")))));
        }
        states
    })
}

fn play(fixture: &Fixture) -> HashMap<String, Result<Picture, String>> {
    let steps: Vec<(String, usize)> = serde_json::from_value(fixture.meta["steps"].clone()).unwrap();
    let mut decoder = Decoder::new().expect("a schema with the overlay's commands");
    let mut read = 0;
    let mut last = None;
    let mut states = HashMap::default();
    for (name, upto) in steps {
        let mut wrong = Vec::new();
        for index in read..upto {
            let frame = Frame::parse(fixture.frames[index].clone()).unwrap();
            let place = frame.place();
            let drawn = decoder.decode(frame.ui(), place, frame.header.guides.as_deref());
            wrong.extend(decoder.wrong().map(|wrong| format!("frame {index}: {wrong}")));
            last = Some((drawn, place.size));
        }
        read = upto;
        let (drawn, size) = last.as_ref().expect("frames");
        let picture = raster(drawn.as_ref(), *size);
        states.insert(name, if wrong.is_empty() { Ok(picture) } else { Err(wrong.join(", ")) });
    }
    states
}

fn raster(drawn: Option<&skia_safe::Picture>, (width, height): (f64, f64)) -> Picture {
    let (width, height) = (width.round() as u32, height.round() as u32);
    let mut surface = skia_safe::surfaces::raster_n32_premul((width as i32, height as i32)).unwrap();
    surface.canvas().clear(skia_safe::Color::from_rgb(230, 230, 230));
    if let Some(drawn) = drawn {
        surface.canvas().draw_picture(drawn, None, None);
    }
    let info = skia_safe::ImageInfo::new((width as i32, height as i32), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul, None);
    let mut rgba = vec![0; (width * height * 4) as usize];
    assert!(surface.read_pixels(&info, &mut rgba, width as usize * 4, (0, 0)));
    Picture { width, height, rgba }
}

fn looks_right(name: &str) {
    let test = format!("overlays::{name}");
    match &drawn()[name] {
        Ok(picture) => approved(&test, &format!("overlays/{name}"), picture),
        Err(wrong) => fail(&test, &[], wrong),
    }
}

macro_rules! overlays {
    ($($name:ident)+) => {
        $(#[test]
        fn $name() {
            looks_right(stringify!($name));
        })+

        #[test]
        fn every_overlay_is_tested() {
            let mut recorded: Vec<&str> = drawn().keys().map(String::as_str).collect();
            let mut tested = vec![$(stringify!($name)),+];
            recorded.sort();
            tested.sort();
            assert_eq!(recorded, tested, "tests/visual/overlays has others than the tests do");
        }
    };
}

overlays! {
    rest
    hover
    hover_text
    hover_turned
    hover_component
    select
    select_turned
    select_vector
    select_text
    select_arc
    select_star
    select_component
    select_instance
    select_section
    select_guides
    select_mask
    select_many
    select_even
    gradient
    gradient_edit
    measure
    row
    row_gap
    row_gap_2x
    row_padding
    row_child
    grid
    grid_hover
    grid_child
    grid_drag
    grid_drag_in
    grid_drag_onto
    grid_drag_two
    grid_drag_two_in
    row_gap_drag
    row_padding_drag
    rotate_drag
    arc_drag
    measure_child
    slice_tool
    drag
    resize
    marquee
    vector_edit
    vector_edit_all
    vector_edit_drag
    vector_edit_many
    text_edit
    crop
    vector_builder
    vector_lasso
    line_tool
    pen
    pen_curve
    rect_tool_drag
    prototype
    outlines
    pixel_preview
    layout_guides
    layout_guides_2x
    layout_guides_far
    layout_guides_more
    layout_guides_small
    layout_guides_big
    layout_guides_tiny
    rulers
    status
    status_select
    locked_select
    gradient_radial
    gradient_angular
    gradient_diamond
    wrap
    wrap_drag
    guides_auto
    prototype_kinds
    prototype_all
    prototype_overlay
    page_guides
    page_guide_hover
    text_edit_small
    text_edit_big
    text_edit_2x
    even_drag
    even_gap_drag
    snap_drag
    section_child_drag
    line_select
    zoomed_in
    zoomed_out
}
