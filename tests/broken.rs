//! A file that is damaged or asks for something unknown is refused with a reason, and never crashes her.
use mirror_nikki::{figure::motion::Chance, figure::stage::Figure};

fn why(text: &str) -> String {
    Figure::read(text, Some(400.0), 0.0, Chance(1)).err().expect("it was accepted").to_string()
}

#[test]
fn broken_files_are_refused() {
    let good = include_str!("../assets/nikki.iki");
    for (from, to, says) in [
        ("\"parent\":\"bodyWarp\"", "\"parent\":\"headDeformer\"", "circle"),
        ("\"parent\":\"bodyWarp\"", "\"parent\":\"nobody\"", "there is no deformer nobody"),
        ("data:image/png;base64,iVBOR", "data:image/png;base64,iVBOS", ""),
        ("data:image/png", "https://example.com/a.png", "texture"),
    ] {
        assert!(good.contains(from), "the test looks for {from}");
        let said = why(&good.replacen(from, to, 1));
        assert!(said.contains(says), "{said}");
    }
    why("");
    why("{}");
    // Every cut and many small damages: an error or a figure, never a panic.
    let mut chance = Chance(9);
    for i in 0..60 {
        let mut bytes = good.as_bytes().to_vec();
        if i % 2 == 0 {
            bytes.truncate((chance.next() * bytes.len() as f64) as usize);
        } else {
            for _ in 0..4 {
                let at = (chance.next() * bytes.len() as f64) as usize;
                bytes[at] = b"0123456789.-,[]"[(chance.next() * 15.0) as usize];
            }
        }
        if let Ok(mut figure) = Figure::read(&String::from_utf8(bytes).unwrap(), Some(400.0), 0.0, Chance(1)) {
            let mut pixels = vec![0; 240 * 400];
            figure.moved(0.0, 400, 0.2);
            figure.moved(16.0, 400, 0.2);
            figure.show(240, 400, &mut pixels);
        }
    }
}
