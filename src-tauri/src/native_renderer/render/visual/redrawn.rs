//! What's drawn again from nothing is as it was

use super::open;
use super::stage::Look;

/// Photos bigger than they show, which Vello and Skia don't take alike
const SCENE: &str = "scenes/pictures";

fn as_shown(vello: bool) {
    open(SCENE, vello, |open| {
        open.fresh(Look::new(0.0, 0.0, 0.487, (400, 351)));
        // With its tab's view, whatever others drew since
        let look = Look::new(0.0, 0.0, 0.487, (400, 351));
        open.start(look).still();
        let (shown, again) = open.stage.redrawn();
        let apart = again.apart(&shown, 6);
        println!("redrawn, by Vello {vello}: {apart}");
        assert_eq!(apart.pixels, 0, "what's drawn again isn't as it's shown, by Vello {vello}: {apart}");
    });
}

/// By the renderer in use, or anything Skia draws otherwise would seem out of
/// date
#[test]
fn by_vello() {
    as_shown(true);
}

#[test]
fn by_skia() {
    as_shown(false);
}
