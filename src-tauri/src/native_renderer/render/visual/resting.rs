//! What a view at rest between whole pixels shows

use super::super::TILE;
use super::bursts::{Cards, ACROSS, APART, GRAY};
use super::picture::Picture;
use super::stage::{Look, Stage};

const SIZE: (u32, u32) = (900, 500);
/// Cards' edges are between whole pixels at it, wherever the view is
const SCALE: f64 = 0.61;

/// Opened at `look`
fn stage(look: Look) -> Stage {
    super::close();
    let mut cards = Cards::new();
    let group = cards.group(300, 0, GRAY, 0);
    cards.show(&[group]);
    let mut stage = Stage::open(&cards.fixture, true, None);
    stage.tab("resting").send(&cards.page.whole(), |header| look.put(header));
    stage.still();
    stage
}

/// How many of the cards' left edges are over more than the pixel they're in,
/// of how many
fn soft(shown: &Picture, look: Look) -> (usize, usize) {
    let at = |x: f64, y: f64| shown.at(x as u32, y as u32);
    let (mut soft, mut edges) = (0, 0);
    for row in 0..12 {
        for column in 0..ACROSS {
            let [x, y] = [(column as f64 * APART as f64 - look.x) * SCALE, (row as f64 * APART as f64 + 4.0 - look.y) * SCALE];
            if x < 4.0 || y < 4.0 || x > SIZE.0 as f64 - 8.0 || y > SIZE.1 as f64 - 8.0 {
                continue;
            }
            edges += 1;
            let off = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).any(|(a, b)| a.abs_diff(b) > 3);
            soft += (off(at(x - 1.0, y), at(x - 3.0, y)) || off(at(x + 1.0, y), at(x + 2.0, y))) as usize;
        }
    }
    (soft, edges)
}

/// Where the view ends just where a tile does, as anywhere else
#[test]
fn sharp_to_the_edge_of_a_tile() {
    // The view's drawn 2 pixels wider than it is
    let [x, y] = [(SIZE.0, 2), (SIZE.1, 1)].map(|(size, tiles)| (tiles * TILE - 2 - size as i32) as f64 / SCALE);
    let whole = Look::new(x, y, SCALE, SIZE);
    let mut stage = stage(whole.moved(-9.0, 0.0));
    let look = whole.moved(0.37, 0.41);
    stage.look(look);
    let (soft, edges) = soft(&stage.still(), look);
    println!("edges soft: {soft} of {edges}");
    assert!(edges > 60);
    assert_eq!(soft, 0, "of {edges}");
}
