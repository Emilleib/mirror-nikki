//! How long a frame takes: cargo run --release --example speed [FIGURE.iki]
use mirror_nikki::{figure::motion::Chance, figure::stage::Figure};
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).unwrap_or("assets/nikki.iki".into());
    let mut figure = Figure::read(&std::fs::read_to_string(path).unwrap(), Some(438.0), 0.0, Chance(1)).unwrap();
    let (w, h) = ((438.0 * figure.aspect()) as usize, 438);
    let mut pixels = vec![0; w * h];
    let (mut move_, mut pose, mut draw) = (0.0, 0.0, 0.0);
    const N: usize = 1500;
    for i in 0..N {
        let t = Instant::now();
        figure.advance(i as f64 * 33.3);
        move_ += t.elapsed().as_secs_f64();
        let t = Instant::now();
        figure.body.pose(&figure.params);
        pose += t.elapsed().as_secs_f64();
        let t = Instant::now();
        figure.draw(figure.view(w, h), w, h, &mut pixels);
        draw += t.elapsed().as_secs_f64();
    }
    let us = |s: f64| s * 1e6 / N as f64;
    println!("{w}x{h}: motion {:.1} µs, pose {:.1} µs, drawing {:.1} µs", us(move_), us(pose), us(draw));
    // As the window does it: sixty looks a second, every other one passed over while she only drifts.
    for fast in [0.0, 0.1, 0.15, 0.2, 0.25, 0.35, 0.5] {
        let mut rested = true;
        let drawn = (0..3600).filter(|i| {
            let drawn = figure.moved(1e6 + *i as f64 * 1000.0 / 60.0, h, if rested { 0.02 } else { fast });
            if drawn {
                figure.show(w, h, &mut pixels);
            }
            rested = !drawn;
            drawn
        }).count();
        println!("every look from {fast} px: drawn {:.1} times a second", drawn as f64 / 60.0);
    }
}
