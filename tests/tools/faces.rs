//! Every face of a model in a row, as raw RGBA, for looking at: faces FIGURE.iki HEIGHT STRENGTH MOMENT_MS MOUTH(0 to 1, above 0 is speaking) OUT
use mirror_nikki::{figure::motion::Chance, figure::stage::Figure};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [h, strength, moment, mouth] = [1, 2, 3, 4].map(|i| a[i].parse::<f64>().unwrap());
    let text = std::fs::read_to_string(&a[0]).unwrap();
    let read = || Figure::read(&text, Some(h), 0.0, Chance(12345)).unwrap();
    let [faces, _] = read().motion.faces.names();
    let (h, w) = (h as usize, (h * read().aspect()) as usize);
    let mut out = Vec::new();
    for name in std::iter::once("none").chain(faces.iter().map(|f| f.0.as_str())) {
        let mut figure = read();
        (figure.mouth, figure.motion.speaking) = (mouth, mouth > 0.0);
        let mut now = 0.0;
        while now < 400.0 + moment {
            if now > 400.0 {
                figure.motion.faces.wear(Some(name), strength);
            }
            figure.moved(now, h, 0.2);
            now += 16.7;
        }
        let mut pixels = vec![0; w * h];
        figure.show(w, h, &mut pixels);
        out.extend(pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]));
    }
    println!("{w} {h} none {}", faces.iter().map(|f| f.0.clone()).collect::<Vec<_>>().join(" "));
    std::fs::write(&a[5], out).unwrap();
}
