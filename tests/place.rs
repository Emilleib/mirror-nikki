use mirror_nikki::system::place::{Area, Spot, beside, left_side, nearest, overlap, place, settle};

const DESK: Area = Area { x: 0, y: 32, width: 1920, height: 1048 };

#[test]
fn she_starts_in_the_corner_and_stays_on_the_screen() {
    let at = place(None, 0.6, DESK, 440.0);
    assert_eq!(at, Area { x: 1920 - 264, y: 1080 - 440, width: 264, height: 440 });
    let off = Spot { x: 5000, y: -90, ..Spot::default() };
    let at = place(Some(&off), 0.6, DESK, 440.0);
    assert_eq!((at.x, at.y), (1920 - 264, 32));
    let tiny = place(None, 3.0, Area { x: 0, y: 0, width: 300, height: 900 }, 440.0);
    assert_eq!((tiny.width, tiny.height), (300, 100));
}

#[test]
fn an_edge_is_remembered_as_an_edge() {
    let spot = settle(place(None, 0.6, DESK, 440.0), DESK);
    assert_eq!((spot.wall.as_str(), spot.floor), ("right", true));
    let wider = Area { width: 2560, height: 1400, ..DESK };
    let at = place(Some(&spot), 0.6, wider, 588.0);
    assert_eq!((at.x + at.width, at.y + at.height), (2560, 1432));
    let free = Spot { x: 300, y: 200, ..Spot::default() };
    let at = place(Some(&free), 0.6, DESK, 440.0);
    assert_eq!(settle(at, DESK), free);
}

#[test]
fn screens_and_sides() {
    let second = Area { x: 1920, y: 0, width: 1280, height: 1024 };
    assert_eq!(nearest(&[DESK, second], 2000, 500), second);
    assert_eq!(nearest(&[DESK, second], -50, 2000), DESK);
    assert_eq!(overlap(second, Area { x: 0, y: 32, width: 3200, height: 1000 }), Some(Area { x: 1920, y: 32, width: 1280, height: 992 }));
    assert_eq!(overlap(DESK, second), None);
    let her = Area { x: 1656, y: 640, width: 264, height: 440 };
    assert_eq!(beside(her, (380, 600), DESK), Area { x: 1268, y: 480, width: 380, height: 600 });
    let her = Area { x: 0, y: 32, ..her };
    assert_eq!(beside(her, (380, 2000), DESK), Area { x: 272, y: 32, width: 380, height: 1048 });
    assert!(left_side(Area { x: 1600, y: 0, width: 264, height: 440 }, DESK));
    assert!(!left_side(Area { x: 20, y: 0, width: 264, height: 440 }, DESK));
}
