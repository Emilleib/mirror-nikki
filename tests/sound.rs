//! Real sound, where SOUND is set: a sound system whose speaker is also its microphone, so that she hears herself.
use mirror_nikki::sound::{Clip, Speaker, play, record, wav};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tone(seconds: f32) -> Vec<i16> {
    (0..(16_000.0 * seconds) as i32).map(|i| ((i as f32 * 0.17).sin() * 9000.0) as i16).collect()
}

#[test]
fn said_and_heard() {
    if std::env::var("SOUND").is_err() {
        return;
    }
    // It ends by itself after silence.
    let ears = std::thread::spawn(|| (record(None, None, &AtomicBool::new(false)).unwrap(), Instant::now()));
    std::thread::sleep(Duration::from_millis(500));
    let mut open = 0;
    let begun = Instant::now();
    play(Clip::read(&wav(&tone(1.5))).unwrap(), |mouth| { open += (mouth > 0.3) as i32; true }).unwrap();
    let took = begun.elapsed().as_secs_f32();
    let (heard, end) = ears.join().unwrap();
    let heard = heard.expect("something was heard");
    let loud = heard.iter().filter(|s| s.abs() > 2000).count() as f32 / 16_000.0;
    println!("played {took:.2} s, mouth open {open} times, heard {:.2} s with {loud:.2} s loud, ended {:.2} s after", heard.len() as f32 / 16_000.0, (end - begun).as_secs_f32() - took);
    assert!((1.4..2.2).contains(&took) && open > 30 && (1.0..1.6).contains(&loud));

    // Two sentences in order; a stop ends the second at once and nothing comes after it.
    let asked = Arc::new(Mutex::new(Vec::new()));
    let made = asked.clone();
    let speaker = Speaker::new(Box::new(move |text| { made.lock().unwrap().push(text.to_string()); Ok(wav(&tone(if text == "a" { 0.4 } else { 3.0 }))) }), Arc::new(|| ()));
    ["a", "b", "c", "d"].iter().for_each(|t| speaker.say(t.to_string(), Vec::new()));
    std::thread::sleep(Duration::from_millis(1100));
    assert!(speaker.busy() && speaker.mouth() > 0.3, "{}", speaker.mouth());
    speaker.stop();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!speaker.busy() && speaker.mouth() == 0.0);
    assert_eq!(*asked.lock().unwrap(), ["a", "b", "c"], "one ahead, no more");

    // Silence is nothing.
    let over = Arc::new(AtomicBool::new(false));
    let (end, ears) = (over.clone(), std::thread::spawn(move || record(None, None, &over).unwrap()));
    std::thread::sleep(Duration::from_millis(500));
    end.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(ears.join().unwrap().is_none());

    let speaker = Speaker::new(Box::new(|_| Err("no such voice".into())), Arc::new(|| ()));
    speaker.say("x".into(), Vec::new());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((speaker.trouble().as_deref(), speaker.busy()), (Some("no such voice"), false));
}
