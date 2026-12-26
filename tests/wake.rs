//! The wake word. No test opens a microphone unless SOUND is set, as in sound.rs.
mod hand;
mod service;
use hand::Hand;
use mirror_nikki::panel::desk::Desk;
use mirror_nikki::sound::{Clip, play};
use serde_json::json;
use service::{pretend, say};
use std::sync::Arc;
use std::time::{Duration, Instant};
use mirror_nikki::wake::ear::{Ear, Finder, Phrase, STEP, WARM, take};

/// Against the original network: WAKE_CHECK has check.pcm and what onnxruntime makes of it, check.f32.
#[test]
fn as_the_original() {
    let Ok(folder) = std::env::var("WAKE_CHECK") else { return };
    let read = |name: &str| std::fs::read(format!("{folder}/{name}")).unwrap();
    let sound: Vec<i16> = read("check.pcm").chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let want: Vec<f32> = read("check.f32").chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let begun = std::time::Instant::now();
    let mut ear = Ear::default();
    let marks: Vec<_> = sound.chunks(700).flat_map(|c| ear.hear(c)).collect();
    let took = begun.elapsed().as_secs_f64();
    println!("{} marks; {:.2} % of one core", marks.len(), took / (sound.len() as f64 / 16_000.0) * 100.0);
    let far = marks.iter().flatten().zip(&want[(WARM - 9) * 96..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    println!("farthest number: {far}");
    assert!(marks.len() > 80 && far < 0.5); // of numbers up to 80: the weights have 16 bits
}

/// On made-up voices, where WAKE_SOUNDS has them as VOICE+PHRASE+e0..e2 (to learn from), +t0..t3 (to find) and VOICE+neg+n0..n13.
#[test]
fn finds_it() {
    let Ok(folder) = std::env::var("WAKE_SOUNDS") else { return };
    let read = &|name: &str| -> Vec<i16> { std::fs::read(format!("{folder}/{name}.pcm")).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() };
    let names: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    let mut both: Vec<(&str, &str)> = names.iter().filter_map(|n| n.strip_suffix("+e0.pcm")?.split_once('+')).collect();
    both.sort_by_key(|b| b.1);
    let strict = std::env::var("STRICT").map_or(6.6, |s| s.parse().unwrap());
    let music = &read("music");
    let hears = &|phrase: &Arc<Phrase>, strict: f32, sound: &[i16]| -> Option<f32> {
        let mut finder = Finder::new(phrase.clone(), strict);
        sound.chunks(480).position(|c| finder.hear(c)).map(|at| at as f32 * 0.03)
    };
    let all: Vec<_> = std::thread::scope(|s| both.iter().map(|&(voice, phrase)| s.spawn(move || {
        let takes: Vec<_> = (0..3).map(|i| take(&read(&format!("{voice}+{phrase}+e{i}")))).collect();
        if let Some(wrong) = takes.iter().find_map(|t| t.as_ref().err()) {
            return (phrase, 0, 0, 0, 9.0, format!("{voice} {wrong:?}"));
        }
        let takes: Vec<_> = takes.into_iter().map(|t| t.unwrap().0).collect();
        let known = Arc::new(Phrase::new(&takes));
        let found = (0..4).filter_map(|i| hears(&known, strict, &read(&format!("{voice}+{phrase}+t{i}")))).collect::<Vec<_>>();
        let near = (0..14).filter(|i| hears(&known, strict, &read(&format!("{voice}+neg+n{i}"))).is_some()).count();
        (phrase, found.len(), near, hears(&known, strict, &music[..16_000 * 120]).is_some() as usize, known.apart(), String::new())
    })).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    for phrases in all.chunk_by(|a, b| a.0 == b.0) {
        let sum = |f: fn(&(&str, usize, usize, usize, f32, String)) -> usize| phrases.iter().map(f).sum::<usize>();
        println!("{:14} found {}/{}, taken for it {}/{}, in music {}, farthest apart {:.2} {}", phrases[0].0, sum(|p| p.1), phrases.len() * 4, sum(|p| p.2), phrases.len() * 14, sum(|p| p.3), phrases.iter().map(|p| p.4).fold(0.0, f32::max), phrases.iter().map(|p| p.5.as_str()).collect::<String>());
    }
    assert!(all.iter().filter(|a| a.0 == "Hey_Nikki").map(|a| a.1).sum::<usize>() >= 26);
}

fn with_it(h: &mut Hand, url: &str) {
    std::fs::create_dir_all(&h.folder).unwrap();
    std::fs::write(h.folder.join("llm.json"), json!({"url": url, "model": "pretend", "ears": {"model": "keen"}}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": "", "listening": "", "wake": ""}, "tab": "wake"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
}

#[test]
fn its_page() {
    let mut h = Hand::new("wake-page");
    with_it(&mut h, "http://localhost:9/v1");
    assert!(h.sees("Say a phrase 3 times, such as “Hey Nikki”.") && h.sees("Record 1 of 3") && !h.sees("Forget it"), "{:?}", h.texts());
    h.picture("wake-new");
    // Without Listening there is none.
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": "", "wake": ""}, "tab": "wake"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    assert!(!h.sees("Record 1 of 3"));
}

/// All of it with real sound: said three times to the page, then once with a question.
#[test]
fn said_and_woken() {
    let (Ok(folder), Ok(_)) = (std::env::var("WAKE_SOUNDS"), std::env::var("SOUND")) else { return };
    let voice = std::env::var("WAKE_VOICE").unwrap_or("af_heart+Hey_Nikki".into());
    let read = |name: &str| -> Vec<i16> { std::fs::read(format!("{folder}/{voice}+{name}.pcm")).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() };
    let out_loud = |samples: Vec<i16>| play(Clip { channels: 1, rate: 16_000, samples }, |_| true).unwrap();
    let mut h = Hand::new("wake-sound");
    let service = pretend(vec![(200, json!({"text": "What is next?"}).to_string()), say("Tea.")]);
    with_it(&mut h, &service.url);
    for i in 0..3 {
        h.click(&format!("Record {} of 3", i + 1));
        h.wait("Say it now…");
        out_loud(read(&format!("e{i}"))[16_000..].to_vec());
        h.until("it is learned", |h| !h.sees("Say it now…"));
        assert!(h.sees(if i == 2 { "Ready" } else { "Record" }) && !h.sees("I heard") && !h.sees("different"), "{:?}", h.texts());
    }
    h.picture("wake-ready");
    if let Ok(to) = std::env::var("WAKE_KEEP") { // for a try of the whole program
        std::fs::copy(h.folder.join("kept/wake.json"), format!("{to}.json")).unwrap();
    }
    std::thread::sleep(Duration::from_millis(500));
    let said = std::thread::spawn({ let sound = read("t0"); move || { let begun = Instant::now(); play(Clip { channels: 1, rate: 16_000, samples: sound }, |_| true).unwrap(); begun } });
    h.until("it woke", |h| h.desk.talk.is_listening());
    assert!(h.desk.just_woken() && !h.desk.just_woken());
    let woke = Instant::now();
    println!("woke {:.2} s after the clip began (it begins with 1.5 s of nothing)", (woke - said.join().unwrap()).as_secs_f32());
    h.click("Chat");
    h.wait("Tea.");
    println!("answered {:.2} s after that", woke.elapsed().as_secs_f32());
    assert!(h.sees("What is next?"));
    if let Ok(to) = std::env::var("WAKE_KEEP") {
        std::fs::write(to, &service.heard.lock().unwrap()[0].raw).unwrap(); // what the service was sent
    }
    // Only the phrase, and then nothing: nobody has to press anything, and nothing is sent.
    std::thread::sleep(Duration::from_millis(500));
    let sound = read("t1");
    let said = std::thread::spawn(move || play(Clip { channels: 1, rate: 16_000, samples: sound }, |_| true).unwrap());
    h.until("it woke again", |h| h.desk.talk.is_listening());
    said.join().unwrap();
    h.until("it gave up", |h| !h.desk.talk.is_listening());
    assert_eq!((h.desk.talk.ear().as_str(), service.heard.lock().unwrap().len()), ("I heard nothing", 2));
    // The same with a voice: she asks for the question, and does not take her own word for it. The sound is letters, as the service sends text.
    let yes = "RIFF    WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0    \x02\0\x10\0data\x7f\x7f\x7f\x7f".to_string() + &(0..4800).map(|i| if i / 10 % 2 == 0 { "\0\x30" } else { "\0\0" }).collect::<String>();
    let service = pretend(vec![(200, yes.clone()), (200, json!({"text": "What is next?"}).to_string()), say("Rope."), (200, yes)]);
    std::fs::write(h.folder.join("llm.json"), json!({"url": service.url, "model": "pretend", "ears": {"model": "keen"}, "voice": {"model": "clear", "voice": "x"}}).to_string()).unwrap();
    std::fs::write(h.folder.join("settings.json"), json!({"on": {"llm": "", "chat": "", "listening": "", "wake": "", "voice": ""}, "tab": "chat"}).to_string()).unwrap();
    h.desk = Desk::new(&h.folder, Arc::new(|| ()));
    h.give(vec![]);
    std::thread::sleep(Duration::from_millis(700));
    let sound = read("t1");
    let said = std::thread::spawn(move || play(Clip { channels: 1, rate: 16_000, samples: sound }, |_| true).unwrap());
    h.until("it woke with a voice", |h| h.desk.talk.is_listening());
    let woke = Instant::now();
    h.until("she says a word", |h| h.desk.talk.mouth() > 0.1);
    println!("her word came {:.2} s after waking", woke.elapsed().as_secs_f32());
    assert!((0.9..1.8).contains(&woke.elapsed().as_secs_f32()));
    said.join().unwrap();
    h.until("she is done", |h| h.desk.talk.mouth() == 0.0);
    std::thread::sleep(Duration::from_millis(900));
    let question: Vec<i16> = (0..12_000).map(|i| ((i as f32 * 0.35).sin() * 9000.0) as i16).collect();
    out_loud(question);
    h.wait("Rope.");
    let heard = service.heard.lock().unwrap();
    let all = String::from_utf8_lossy(&heard[0].raw).into_owned();
    assert!(["Yes?", "I'm listening.", "Go ahead."].iter().any(|w| all.contains(w)), "{all}");
    let raw = &heard[1].raw;
    let at = raw.windows(4).position(|w| w == b"RIFF").unwrap();
    let sent = Clip::read(&raw[at..]).unwrap().samples;
    let loud: Vec<usize> = sent.chunks(160).enumerate().filter(|(_, c)| c.iter().any(|x| x.abs() > 2500)).map(|(i, _)| i).collect();
    println!("sent {:.2} s, of it {:.2} s loud, from {:.2} s on", sent.len() as f32 / 16_000.0, loud.len() as f32 / 100.0, loud[0] as f32 / 100.0);
    assert!((65..90).contains(&loud.len()) && loud[loud.len() - 1] - loud[0] < 90 && loud[0] > 30, "only the question, nothing of hers");
    drop(heard);
    h.until("she has answered", |h| h.desk.talk.rests());
    // It forgets.
    h.click("Wake word");
    h.click("Forget it");
    assert!(h.sees("Record 1 of 3") && h.desk.talk.rests());
}

/// How often other sound is taken for the phrase: WAKE_SOUNDS has an hour or so of it as test.pcm.
#[test]
fn left_alone() {
    let Ok(folder) = std::env::var("WAKE_SOUNDS") else { return };
    let read = |name: &str| -> Vec<i16> { std::fs::read(format!("{folder}/{name}.pcm")).unwrap().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() };
    let other = &read("test");
    let hours = other.len() as f32 / 16_000.0 / 3600.0;
    let voices = std::env::var("WAKE_VOICES").unwrap_or("af_heart,af_sky,am_adam,am_michael,bf_isabella,bm_george,bm_lewis".into());
    let stricts = [5.4, 6.0, 6.6, 7.2, 7.8];
    for phrase in ["Hey_Nikki", "Nikki"] {
        let all: Vec<Vec<(f32, usize)>> = std::thread::scope(|s| voices.split(',').map(|v| { let read = &read; s.spawn(move || {
            let known = Arc::new(Phrase::new(&(0..3).map(|i| take(&read(&format!("{v}+{phrase}+e{i}"))).unwrap().0).collect::<Vec<_>>()));
            let mut finder = Finder::new(known.clone(), 0.0);
            let near: Vec<f32> = other.chunks(STEP).map(|c| { finder.hear(c); finder.nearest }).collect();
            let hits: Vec<f32> = (0..4).map(|i| { let mut f = Finder::new(known.clone(), 0.0); read(&format!("{v}+{phrase}+t{i}")).chunks(STEP).map(|c| { f.hear(c); f.nearest }).fold(9.0, f32::min) }).collect();
            stricts.map(|k| {
                let limit = known.limit(k);
                let (mut last, mut wrong) = (usize::MAX / 2, 0);
                near.iter().enumerate().filter(|n| *n.1 < limit).for_each(|(i, _)| { wrong += (i.abs_diff(last) > 25) as usize; last = i; });
                (wrong as f32 / hours, hits.iter().filter(|h| **h < limit).count())
            }).to_vec()
        }) }).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
        for (i, k) in stricts.iter().enumerate() {
            let wrong: Vec<f32> = all.iter().map(|a| a[i].0).collect();
            println!("{phrase:10} strict {k}: wrongly {:.2} an hour, worst {:.2}; found {}/{}", wrong.iter().sum::<f32>() / wrong.len() as f32, wrong.iter().copied().fold(0.0, f32::max), all.iter().map(|a| a[i].1).sum::<usize>(), all.len() * 4);
        }
    }
}
