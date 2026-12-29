use mirror_nikki::system::aside::{Aside, Next};
use mirror_nikki::system::place::Area;
use std::time::Duration;

const AT: Area = Area { x: 100, y: 100, width: 200, height: 300 };

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn back_when_the_pointer_has_left() {
    let mut aside = Aside::new(ms(0));
    let mut at = |n, p| aside.known(ms(n), Some(p), AT) == Next::Back;
    assert!(!at(100, (150, 150)));
    assert!(!at(600_000, (150, 150)), "reading what lies behind takes as long as it takes");
    assert!(!at(600_100, (99, 150)));
    assert!(!at(600_500, (150, 150)), "it only slipped out");
    assert!(!at(601_000, (300, 150)), "the right edge is not part of the place");
    assert!(!at(601_500, (900, 900)));
    assert!(at(601_600, (900, 900)));
    assert_eq!(aside.known(ms(900_000), None, AT), Next::Stay, "as while the screen is locked");
}

#[test]
fn it_feels_for_a_pointer_that_is_not_known() {
    let mut aside = Aside::new(ms(0));
    assert_eq!(aside.unknown(ms(500)), Next::Stay);
    assert_eq!(aside.unknown(ms(600)), Next::Feel);
    assert_eq!((aside.unknown(ms(700)), aside.wait(ms(700))), (Next::Stay, ms(50)));
    assert!(aside.felt(ms(710), (5, 5)) && !aside.felt(ms(711), (5, 6)), "once is enough");
    assert_eq!(aside.unknown(ms(1310)), Next::Stay);
    assert_eq!(aside.unknown(ms(1311)), Next::Feel);
    assert!(aside.felt(ms(1320), (5, 6)));
    assert_eq!((aside.unknown(ms(2000)), aside.unknown(ms(2520))), (Next::Stay, Next::Feel), "it rests, so less often");
    assert!(aside.felt(ms(2530), (5, 6)));
    assert_eq!(aside.wait(ms(2530)), ms(1800));
    assert_eq!(aside.unknown(ms(4330)), Next::Feel);
    assert_eq!(aside.unknown(ms(4479)), Next::Stay);
    assert_eq!(aside.unknown(ms(4480)), Next::Back, "nothing is there");
}
