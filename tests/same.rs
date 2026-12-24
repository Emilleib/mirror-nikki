//! Is she the same as in the original engine? Needs its answers: see tests/tools/original_engine.js.
//!   REFERENCE=FOLDER FIGURE=FILE.iki cargo test --release -- --nocapture
use mirror_nikki::figure::motion::Chance;
use mirror_nikki::figure::stage::Figure;
use serde_json::Value;

const W: usize = 312;
const H: usize = 438;

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect()
}

#[test]
fn same_as_the_original() {
    let (Ok(folder), Ok(file)) = (std::env::var("REFERENCE"), std::env::var("FIGURE")) else {
        println!("skipped: no REFERENCE and FIGURE");
        return;
    };
    let text = std::fs::read_to_string(file).unwrap();
    let made: Value = serde_json::from_str(&std::fs::read_to_string(format!("{folder}/values.json")).unwrap()).unwrap();
    let ids: Vec<&str> = made["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    let mut patches_ok = true;
    for sharp in [true, false] {
        let mut figure = Figure::read(&text, (!sharp).then_some(H as f64), 0.0, Chance(12345)).unwrap();
        let b = figure.bounds;
        for (name, mine) in [("x", b.x), ("y", b.y), ("width", b.width), ("height", b.height)] {
            let theirs = made["bounds"][name].as_f64().unwrap();
            assert!((mine - theirs).abs() < 3.0, "bounds {name}: {mine} and {theirs}");
        }
        // Drawn with the original's own bounds, so that a half pixel there does not count here.
        figure.bounds = mirror_nikki::figure::stage::View { x: made["bounds"]["x"].as_f64().unwrap(), y: made["bounds"]["y"].as_f64().unwrap(), width: made["bounds"]["width"].as_f64().unwrap(), height: made["bounds"]["height"].as_f64().unwrap() };
        let mut worst = (0.0, "", 0);
        let mut far: f64 = 0.0;
        let mut shot = 0;
        let mut worst_patch: f64 = 0.0;
        let mut pixels = vec![0u32; W * H];
        let mut look = |figure: &mut Figure, landed: &Value, far: &mut f64| {
            figure.body.pose(&figure.params);
            for piece in figure.body.pieces.iter().filter(|p| p.opacity > 0.0) {
                for (mine, theirs) in piece.points.iter().zip(numbers(&landed["parts"][&piece.id])) {
                    *far = far.max((*mine as f64 - theirs).abs());
                }
            }
            figure.draw(figure.view(W, H), W, H, &mut pixels);
            let theirs = std::fs::read(format!("{folder}/{shot}.rgba")).unwrap();
            let (mut sum, mut over, mut most) = (0u64, 0, 0);
            // By patches of 13 by 13 pixels as well: a broken mouth is lost in the average of a whole figure.
            let mut patches = vec![0u32; W.div_ceil(13) * H.div_ceil(13)];
            for (i, &p) in pixels.iter().enumerate() {
                let at = (H - 1 - i / W) * W + i % W;
                let t = &theirs[at * 4..at * 4 + 4];
                let m = [p >> 16 & 255, p >> 8 & 255, p & 255, p >> 24];
                let d = (0..4).map(|c| (m[c] as i32 - t[c] as i32).unsigned_abs()).max().unwrap();
                sum += d as u64;
                patches[i / W / 13 * W.div_ceil(13) + i % W / 13] += d;
                over += (d > 16) as u32;
                most = most.max(d);
            }
            let (patch, bad) = patches.iter().enumerate().max_by_key(|p| p.1).unwrap();
            let bad = *bad as f64 / 169.0;
            println!("  frame {shot}: worst patch {bad:.1} near ({}, {})", patch % W.div_ceil(13) * 13, patch / W.div_ceil(13) * 13);
            worst_patch = worst_patch.max(bad);
            println!("  frame {shot}: mean difference {:.3} of 255, {:.2} % of pixels differ by more than 16, most {most}", sum as f64 / (W * H) as f64, over as f64 * 100.0 / (W * H) as f64);
            if let Ok(out) = std::env::var("OUT") {
                let raw: Vec<u8> = pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
                std::fs::write(format!("{out}/{}-{shot}.rgba", if sharp { "full" } else { "half" }), raw).unwrap();
            }
            shot += 1;
        };
        println!("{}", if sharp { "textures as they are:" } else { "textures shrunk, as the app does:" });
        let landed = made["landed"].as_array().unwrap();
        for (i, moment) in made["values"].as_array().unwrap().iter().enumerate() {
            figure.advance(1000.0 + i as f64 * 16.7);
            for (k, theirs) in numbers(moment).into_iter().enumerate() {
                let d = (figure.params.value[figure.params.find(ids[k]).unwrap()] - theirs).abs();
                if d > worst.0 {
                    worst = (d, ids[k], i);
                }
            }
            if let Some(l) = landed.iter().find(|l| l["at"].as_u64() == Some(i as u64)) {
                look(&mut figure, l, &mut far);
            }
        }
        for l in landed.iter().filter(|l| l["set"].is_object()) {
            figure.params.value = figure.params.rest.clone();
            for (id, v) in l["set"].as_object().unwrap() {
                let at = figure.params.find(id);
                figure.params.set(at, v.as_f64().unwrap());
            }
            look(&mut figure, l, &mut far);
        }
        println!("  largest difference: parameters {:.2e} ({} at {}), vertices {far:.2e} model units", worst.0, worst.1, worst.2);
        assert!(worst.0 < 1e-6 && far < 0.01);
        println!("  worst patch of all: {worst_patch:.1}");
        patches_ok &= worst_patch < if sharp { 10.0 } else { 16.0 };
    }
    assert!(patches_ok, "some patch does not look like the original");
}
