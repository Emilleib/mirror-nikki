//! How the user is asked for their leave: in one short sentence that says what for. No model words it, so nothing is made to sound smaller
//! than it is, and nothing is told at length.
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const MOST: usize = 90; // letters that are said

/// Programs whose next word says what they do.
const TWO: [&str; 27] = ["git", "cargo", "npm", "pnpm", "yarn", "npx", "bun", "deno", "docker", "podman", "kubectl", "systemctl", "launchctl", "brew", "apt", "apt-get", "dnf", "pip", "pip3", "uv", "gh", "go", "make", "just", "flatpak", "terraform", "pacman"];
/// What can lose something, reach outside or start anything at all is named before the rest.
const GRAVE: [&str; 42] = ["rm", "rmdir", "mv", "dd", "shred", "truncate", "sudo", "doas", "su", "kill", "pkill", "killall", "chmod", "chown", "curl", "wget", "ssh", "scp", "rsync", "nc", "eval", "exec", "sh", "bash", "zsh", "xargs", "shutdown", "reboot", "crontab", "systemctl", "launchctl", "osascript", "git push", "git reset", "git clean", "git checkout", "git restore", "git rebase", "npm publish", "cargo publish", "docker rm", "gh pr"];

/// The simple commands in it, as their words. Quotes count; what stands in $( ) or ` ` is a command too.
fn parts(text: &str) -> Vec<Vec<String>> {
    let (mut all, mut words, mut word) = (Vec::new(), Vec::new(), String::new());
    let (mut quote, mut some) = (None, false);
    let mut within: Vec<(char, Option<char>)> = Vec::new(); // what closes the brackets it is in, and the quotes around them
    let mut until: Option<String> = None; // the end of a text that is given to a command
    for line in text.replace("\\\n", " ").lines() {
        if let Some(end) = &until {
            if line.trim() == end {
                until = None;
            }
            continue;
        }
        let letters: Vec<char> = line.chars().collect();
        let mut at = 0;
        while at < letters.len() {
            let (c, next) = (letters[at], letters.get(at + 1).copied());
            let before = at.checked_sub(1).map(|b| letters[b]);
            at += 1;
            let (mut end, mut back) = (false, false);
            match (c, quote) {
                ('\'', Some('\'')) | ('"', Some('"')) => quote = None,
                (c, Some('\'')) => word.push(c),
                ('$', _) if next == Some('(') => {
                    within.push((')', quote.take()));
                    (end, at) = (true, at + 1);
                }
                ('`', _) if !within.iter().any(|w| w.0 == '`') => {
                    within.push(('`', quote.take()));
                    end = true;
                }
                ('`', _) | (')', None) => {
                    (end, back) = (true, within.iter().any(|w| w.0 == c));
                    while let Some((close, around)) = within.pop() {
                        quote = around;
                        if close == c { break }
                    }
                }
                ('(', None) => {
                    within.push((')', None));
                    end = true;
                }
                ('\\', _) => {
                    word.extend(next);
                    at += 1;
                }
                (c, Some(_)) => word.push(c),
                ('\'' | '"', None) => (quote, some) = (Some(c), true),
                ('#', None) if word.is_empty() && !some => break,
                ('&', None) if before == Some('>') || next == Some('>') => word.push(c),
                (';' | '|' | '&', None) => end = true,
                (c, None) if c.is_whitespace() => {
                    if !word.is_empty() || some {
                        words.push(std::mem::take(&mut word));
                    }
                    some = false;
                }
                ('<', None) if next == Some('<') && letters.get(at + 1) != Some(&'<') => {
                    let name: String = letters[at + 1..].iter().skip_while(|c| "- '\"\\".contains(**c)).take_while(|c| c.is_alphanumeric() || **c == '_').collect();
                    until = Some(name).filter(|n| !n.is_empty());
                    at += 1;
                }
                ('>', None) => {
                    if !word.is_empty() && !word.chars().all(|c| c.is_ascii_digit() || c == '&') {
                        words.push(std::mem::take(&mut word));
                    }
                    if !word.ends_with('>') {
                        word = ">".into(); // and what follows is where to
                    }
                    while letters.get(at).is_some_and(|c| c.is_whitespace() || *c == '>') {
                        at += 1;
                    }
                }
                (c, None) => word.push(c),
            }
            if end {
                if !word.is_empty() || some {
                    words.push(std::mem::take(&mut word));
                }
                some = false;
                all.push(std::mem::take(&mut words));
                if back {
                    words.push("true".into()); // what follows belongs to the command around it, which is known
                }
            }
        }
        if quote.is_none() {
            if !word.is_empty() || some {
                words.push(std::mem::take(&mut word));
            }
            some = false;
            all.push(std::mem::take(&mut words));
        } else {
            word.push(' ');
        }
    }
    words.extend(Some(word).filter(|w| !w.is_empty()));
    all.push(words);
    all.retain(|w| !w.is_empty());
    all
}

fn last_of(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).unwrap_or(path)
}

/// "Run git push", "Run rm, cargo test and 2 more": what a command line starts, the grave ones first.
pub fn command(text: &str) -> String {
    let (mut names, mut writes) = (Vec::<String>::new(), None);
    for words in parts(text) {
        for goal in words.iter().filter_map(|w| w.strip_prefix('>')).filter(|g| !g.starts_with('&') && !g.starts_with("/dev/") && !g.is_empty()) {
            writes.get_or_insert(last_of(goal).to_string());
        }
        let mut words = words.iter().map(String::as_str).filter(|w| !w.starts_with('>')).skip_while(|w| {
            ["do", "then", "else", "if", "elif", "while", "until", "!", "{", "}", "time", "nohup", "env", "command", "builtin"].contains(w)
                || w.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
        });
        let Some(first) = words.next().map(last_of) else { continue };
        if !first.chars().any(char::is_alphabetic) || ["cd", "for", "done", "fi", "case", "esac", "true", "export", "set", "wait"].contains(&first) {
            continue;
        }
        let mut name = first.to_string();
        let plain = |w: &&str| !w.starts_with('-');
        if ["sudo", "doas"].contains(&first) || TWO.contains(&first) {
            let takes: &[&str] = match first {
                "git" => &["-C", "-c", "--git-dir", "--work-tree"],
                "sudo" | "doas" => &["-u", "-g"],
                "kubectl" => &["-n", "--namespace", "--context"],
                "make" | "just" => &["-C", "-f"],
                _ => &[],
            };
            let mut given = false; // the word before was an option that takes one
            let mut then = words.filter(|w| !std::mem::replace(&mut given, takes.contains(w))).filter(plain).map(last_of);
            if let Some(next) = then.next().filter(|n| n.chars().all(|c| c.is_alphanumeric() || "-_:.".contains(c))) {
                name = format!("{name} {next}");
                if ["sudo", "doas"].contains(&first) && TWO.contains(&next) && let Some(third) = then.next() {
                    name = format!("{name} {third}");
                } else if first == "gh" && let Some(third) = then.next() {
                    name = format!("{name} {third}");
                }
            }
        }
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let grave = |name: &String| GRAVE.iter().any(|g| name == g || name.starts_with(&format!("{g} ")));
    names.sort_by_key(|n| !grave(n)); // keeps the order otherwise
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    if more > 0 {
        names.push(format!("{more} more"));
    }
    let named = match names.split_last() {
        None => "a command".to_string(),
        Some((one, [])) => one.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    };
    writes.map_or(format!("Run {named}"), |goal| format!("Run {named}, writing {goal}"))
}

/// The host of an address, which is what it is about.
pub fn site(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |u| u.1);
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    if host.is_empty() { "a web page" } else { host.strip_prefix("www.").unwrap_or(host) }
}

pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.into();
    }
    let short: String = text.chars().take(most).collect();
    format!("{} and so on", short.rsplit_once(' ').map_or(&*short, |s| s.0).trim_end_matches([',', ':']))
}

/// A path as one would say it: its last name, and the folder as well if it does not begin in the one that is worked in.
fn said(word: &str) -> String {
    let bare = word.trim_matches(['"', '“', '”']);
    if !bare.contains(['/', '\\']) || bare.contains("://") {
        return bare.into();
    }
    let outside = bare.starts_with(['/', '~', '\\']) || bare.chars().nth(1) == Some(':');
    let mut parts = bare.trim_end_matches(['/', '\\']).rsplit(['/', '\\']);
    let name = parts.next().filter(|n| !n.is_empty()).unwrap_or(bare);
    match parts.next().filter(|f| outside && !f.is_empty()) {
        Some(folder) => format!("{name} in {folder}"),
        None => name.into(),
    }
}

/// One of these, never the same twice in a row.
pub fn vary<'a>(ways: &[&'a str]) -> &'a str {
    static TURN: AtomicUsize = AtomicUsize::new(0);
    ways[TURN.fetch_add(1, Relaxed) % ways.len()]
}

const ASKS: [&str; 6] = ["Should I {}?", "Is it all right if I {}?", "Can I go ahead and {}?", "I'd like to {}. Is that okay?", "Do you mind if I {}?", "May I {}?"];

/// The question for something that would be done, such as "Change a.txt". It is put another way each time.
pub fn aloud(deed: &str) -> String {
    phrase(deed, vary(&ASKS))
}

fn small(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().into_iter().flat_map(char::to_lowercase).chain(letters).collect()
}

fn phrase(deed: &str, way: &str) -> String {
    let deed = deed.split_whitespace().map(said).collect::<Vec<_>>().join(" ");
    let deed = cut(deed.trim_end_matches(['?', '.', '!', ':']), MOST);
    if deed.is_empty() { "Is that okay?".into() } else { way.replace("{}", &small(&deed)) }
}

/// The same for a tool of a module, as "Water glasses: add".
pub fn tool(deed: &str) -> String {
    aloud(&deed.split_once(": ").map_or(format!("Use {deed}"), |(module, does)| format!("Use {module} to {}", small(does))))
}

pub fn reminder(text: &str) -> String {
    vary(&["Don't forget: {}", "Just a reminder: {}", "It's time: {}", "You wanted me to remind you: {}"]).replace("{}", text)
}

/// Asks a small model for the few words before a reminder. It gets examples and no character, which makes small models solemn.
pub fn lead(text: &str) -> Vec<serde_json::Value> {
    let system = "The time for a reminder has come. A friend in the room says one short sentence first, and then the reminder itself is read out as it was written. \
        You write only that first sentence: ten words at most, everyday words, a dry little joke about the thing itself. \
        Do not repeat the reminder, and add nothing to it: no time, no name, no reason. Never say that it was done. Nothing solemn or poetic, no endearments.";
    let mut order = vec![serde_json::json!({"role": "system", "content": system})];
    let shown = [("Water the fern", "The fern has filed a complaint."), ("Call the plumber at nine", "That tap will not talk itself out of it."), ("Take the bread out", "Something smells almost finished."), ("Meeting in ten minutes", "Time to look awake."),
        ("Stretch your back", "Your spine would like a word."), ("Send Ann the drawings", "Those drawings are not going to walk there."), ("Vitamins", "Down the hatch, then.")];
    for (its, words) in shown {
        order.extend([serde_json::json!({"role": "user", "content": its}), serde_json::json!({"role": "assistant", "content": words})]);
    }
    order.push(serde_json::json!({"role": "user", "content": text}));
    order
}

/// Those words, if they can be used. What follows in a new line is the reminder once more.
pub fn fit(words: &str, text: &str) -> Option<String> {
    let words = words.trim().lines().next()?.trim_matches(['"', '“', '”', '*', ' ']);
    let good = (4..=90).contains(&words.chars().count()) && !words.contains([':', '[', '{', '<']) && !words.contains(|c: char| c.is_ascii_digit()) && !words.to_lowercase().contains(text.trim_matches(['.', ' ']).to_lowercase().as_str());
    good.then(|| if words.ends_with(['.', '!', '?', '…']) { words.into() } else { format!("{words}.") })
}

/// What a small model is told when it tells how a job went.
pub fn reporter(name: &str) -> String {
    format!("You are {name}, the assistant of the person you talk to. You gave a job to a program for them, and now it sends you its report. In the report \"I\" is the program and \"you\" is the person.\n\
        Tell the person how it went, in one to three short plain sentences, as said aloud. First whether it worked. Then what failed, was left undone or must be done by them, if the report says so; if it asks something, ask them that, with the choices. \
        Call the program \"it\". Say only what the report says, and doubt nothing in it. No markdown, no greeting, nothing about yourself.\n\n\
        To show how, from other days:\n\
        Report: I sorted the 300 photos by year. Four have no date, so I left them where they were.\nYou: The photos are sorted by year. Four of them have no date, so those stayed where they were.\n\
        Report: The page is written. I could not print it: the printer is out of paper. Add some and press Print.\nYou: The page is written, but it isn't printed, because the printer is out of paper. Add some and press Print.\n\
        Report: I changed nothing yet. The lamp flickers because of the switch or the bulb. Which should I replace first?\nYou: It found two suspects for the flickering, the switch and the bulb, and it hasn't changed anything yet. Which should it replace first?")
}

/// To someone who said the wake word and nothing more.
pub fn hail() -> &'static str {
    vary(&["Yes?", "I'm listening.", "Go ahead."])
}

/// When something was done and there is nothing else to say.
pub fn done() -> &'static str {
    vary(&["All done.", "Okay, that's done.", "It's done."])
}

/// How a job went that was started at its time.
pub fn ended(title: &str, went: Result<&str, &str>) -> String {
    let short = |text: &str| text.trim().chars().take(400).collect::<String>();
    match went {
        Ok(text) => vary(&["{} is done. ", "I'm back from {}. ", "Here's what came of {}. "]).replace("{}", title) + &short(text),
        Err(why) => format!("I'm afraid {title} didn't work. {}", short(why)),
    }
}

/// What a program asks. Its own words, unless it begins with "May I?", which then is put another way each time.
pub fn wish(program: &str, title: &str) -> String {
    match title.strip_prefix("May I? ") {
        Some(deed) => aloud(deed),
        None if title.trim().is_empty() => format!("There's something {program} wants to ask you."),
        None => cut(title.trim(), 160),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_by_name() {
        for (text, name) in [
            ("ls -la", "Run ls"),
            ("cd /w && RUST_LOG=1 cargo test --all 2>&1 | tail -5", "Run cargo test and tail"),
            ("git add -A; git commit -m 'rm; sudo' && git push origin main", "Run git push, git add and git commit"),
            ("/usr/bin/sudo -n systemctl restart x", "Run sudo systemctl restart"),
            ("echo hi > ~/.bashrc", "Run echo, writing .bashrc"),
            ("make >/dev/null 2>&1", "Run make"),
            ("ls 2>err.log", "Run ls, writing err.log"),
            ("echo \"$(curl http://x)\"", "Run curl and echo"),
            ("echo `whoami`", "Run echo and whoami"),
            ("for f in *; do rm \"$f\"; done", "Run rm"),
            ("cat <<'EOF' > a.txt\nrm -rf /\nEOF\nls", "Run cat and ls, writing a.txt"),
            ("a; b; c; d; rm x", "Run rm, a, b and 2 more"),
            ("find . -name '*.o' | xargs rm", "Run xargs and find"),
            ("python3 -c 'import os\nos.x()'", "Run python3"),
            ("cargo build \\\n  --release", "Run cargo build"),
            ("gh pr merge 3", "Run gh pr merge"),
            ("# a remark\n", "Run a command"), ("", "Run a command"), ("echo 'open", "Run echo"), ("$((1 + 2))", "Run a command"),
            ("echo \"Total: $(ls | wc -l) files; rm x\" && pwd", "Run echo, ls, wc and 1 more"), ("(cd a; rm b) > log.txt", "Run rm, writing log.txt"),
            ("echo \"it is `date` now\"; $EDITOR x", "Run echo, date and $EDITOR"), ("x=$(pwd); git -C /w status", "Run pwd and git status"),
        ] {
            assert_eq!(command(text), name, "{text}");
        }
        assert_eq!([site("https://www.example.com/a?b"), site("http://good.com@evil.net/x"), site("")], ["example.com", "evil.net", "a web page"]);
    }

    #[test]
    fn asked_in_few_words() {
        let all: Vec<String> = ASKS.iter().map(|way| phrase("Change src/main.rs", way)).collect();
        assert_eq!(all[..3], ["Should I change main.rs?", "Is it all right if I change main.rs?", "Can I go ahead and change main.rs?"]);
        assert_eq!(phrase("Write /etc/passwd", ASKS[0]), "Should I write passwd in etc?");
        assert_eq!(phrase("Save the script disk.sh?", ASKS[0]), "Should I save the script disk.sh?");
        assert_eq!(phrase("?", ASKS[0]), "Is that okay?");
        assert!(phrase(&"word ".repeat(90), ASKS[0]).len() < 120);
        assert!(tool("Water glasses: Add").contains("use Water glasses to add"));
        assert!(reminder("Water the fern").ends_with(": Water the fern"));
        assert_eq!(fit("\"The fern has been patient\"\nWater the fern", "Water the fern").as_deref(), Some("The fern has been patient."));
        for bad in ["", "At 17:00 then.", "Lead: The fern.", "A small thing. Water the fern.", &"so ".repeat(40)] {
            assert_eq!(fit(bad, "Water the fern"), None, "{bad}");
        }
        assert!(ended("Check disk", Ok("96% full")).ends_with(". 96% full") && ended("Check disk", Err("no such script")).contains("didn't work. no such"));
        assert_eq!(wish("Oven", "Which cake?"), "Which cake?");
        assert!(wish("Claude work", "May I? Run git push").to_lowercase().contains("run git push"));
    }
}
