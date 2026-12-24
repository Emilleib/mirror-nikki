//! Frames as raw RGBA, for looking at: strip FIGURE.iki CUT WIDTH HEIGHT SHRINK(1 or 0) OUT MOMENT_MS...
use mirror_nikki::{figure::motion::Chance, figure::stage::Figure};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (usize, usize) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let text = std::fs::read_to_string(&a[0]).unwrap();
    let mut figure = Figure::read(&text, (a[4] == "1").then_some(h as f64), a[1].parse().unwrap(), Chance(12345)).unwrap();
    let mut out = Vec::new();
    let mut now = 0.0;
    for until in a[6..].iter().map(|v| v.parse::<f64>().unwrap()) {
        while now <= until {
            figure.moved(now, h, 0.2);
            now += 16.7;
        }
        let mut pixels = vec![0; w * h];
        figure.show(w, h, &mut pixels);
        out.extend(pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]));
    }
    std::fs::write(&a[5], out).unwrap();
}
