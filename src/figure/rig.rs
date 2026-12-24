//! "Rig this picture": Claude Code turns the main picture into a moving .iki model, by the instructions and with the tools of the
//! Iki project (assets/rig/skill, MIT; the tools are fetched from npm the first time, exactly the ones in package-lock.json).
//! It works in one folder of its own and can run no commands.
use crate::chat::mind::{Start, locate, search_path};
use crate::Error;
use serde_json::{Value, json};
use crate::system::{self, Group};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const HOURS: Duration = Duration::from_secs(2 * 60 * 60);
const FETCH: Duration = Duration::from_secs(5 * 60);
const RESULT: &str = "iki-char/character.iki";
const LOCK: &str = include_str!("../../assets/rig/package-lock.json");
const PACKAGE: &str = include_str!("../../assets/rig/package.json");
const SKILL: [(&str, &[u8]); 10] = [
    ("SKILL.md", include_bytes!("../../assets/rig/skill/SKILL.md")),
    ("LICENSE", include_bytes!("../../assets/rig/skill/LICENSE")),
    ("custom-mouth.md", include_bytes!("../../assets/rig/skill/custom-mouth.md")),
    ("custom-parts.md", include_bytes!("../../assets/rig/skill/custom-parts.md")),
    ("expression-eyes.md", include_bytes!("../../assets/rig/skill/expression-eyes.md")),
    ("face-features.md", include_bytes!("../../assets/rig/skill/face-features.md")),
    ("hidden-paint.md", include_bytes!("../../assets/rig/skill/hidden-paint.md")),
    ("layers.md", include_bytes!("../../assets/rig/skill/layers.md")),
    ("assets/mouth_interior.png", include_bytes!("../../assets/rig/skill/assets/mouth_interior.png")),
    ("assets/mouth_keyed.png", include_bytes!("../../assets/rig/skill/assets/mouth_keyed.png")),
];
const BRIEF: &str = "You are rigging one picture for a desktop companion app. Read skill/SKILL.md and follow it. The picture is iki-char/picture.png and every folder it needs exists already. You can run no commands: use the iki tools and the file tools only, and where the skill shows a script, do without that step.
Nobody can answer questions, so take these answers as given: no to Step 1b, Step 1c and Step 11, no drawings by an image service anywhere, no custom mouth. Use the bundled lip set from skill/assets.
Look at every render you make. Fix what looks wrong within the rounds the skill allows, and prefer less motion to a visible flaw. The app needs a blink, a talking mouth, a small head turn and breathing; nothing else has to be large.
If the picture is one that the skill says it cannot do well, stop before cutting and write no model.
The finished model must be iki-char/character.iki. End with a report of at most 120 words in plain text for the picture's owner, who knows nothing of rigging: what moves, and what flaws are left; or, if you wrote no model, what is wrong with the picture and what kind would work.";
/// The tools look at their own work in one of these.
const BROWSERS: [&str; 19] = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Chromium.app/Contents/MacOS/Chromium", "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "/Applications/Vivaldi.app/Contents/MacOS/Vivaldi",
    r"C:\Program Files\Google\Chrome\Application\chrome.exe", r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
    "chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "brave", "brave-browser", "microsoft-edge", "vivaldi", "vivaldi-stable",
];

pub struct Rigging {
    pub folder: PathBuf, // tools/ and work/ of its own in it
    pub picture: PathBuf,
    pub model: String, // empty: the usual one
    pub path: Option<String>, // for tests: where programs are looked for
}

impl Rigging {
    fn find(&self, names: &[&str]) -> Option<PathBuf> {
        let dirs = self.path.as_deref().unwrap_or_else(|| search_path());
        names.iter().find_map(|n| system::program(dirs, n))
    }

    fn tools(&self, stop: &AtomicBool) -> Result<PathBuf, Error> {
        let dir = self.folder.join("tools");
        let (cli, mark) = (dir.join("node_modules/@ikijs/mcp/dist/cli.js"), dir.join("ready.json")); // the mark is written last
        if cli.is_file() && std::fs::read_to_string(&mark).is_ok_and(|m| m == LOCK) {
            return Ok(cli);
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("package.json"), PACKAGE)?;
        std::fs::write(dir.join("package-lock.json"), LOCK)?;
        let npm = self.find(&["npm"]).ok_or("Node.js is needed to fetch the rigging tools. Install it from https://nodejs.org.")?;
        let errors = dir.join("npm.log");
        // No package may run a program of its own while it is installed.
        let mut child = crate::system::bound::command(npm).args(["ci", "--ignore-scripts", "--no-fund", "--no-audit", "--loglevel=error"]).current_dir(&dir)
            .env("PATH", self.path.as_deref().unwrap_or_else(|| search_path())).stdin(Stdio::null()).stdout(Stdio::null()).stderr(std::fs::File::create(&errors)?).spawn()?;
        let begun = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if stop.load(Relaxed) || begun.elapsed() > FETCH {
                Group::of(&child).kill();
                let _ = child.wait();
                return Err(if stop.load(Relaxed) { "Stopped." } else { "The rigging tools could not be fetched within five minutes." }.into());
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        if !status.success() || !cli.is_file() {
            let why = std::fs::read_to_string(&errors).unwrap_or_default();
            return Err(format!("The rigging tools could not be fetched: {}", why.trim().chars().take(300).collect::<String>()).into());
        }
        std::fs::write(mark, LOCK)?;
        Ok(cli)
    }

    /// The model, or none if Claude found the picture unfit; and its report. It takes half an hour or so.
    pub fn run(&self, stop: &Arc<AtomicBool>, step: &dyn Fn(&str)) -> Result<(Option<String>, String), Error> {
        let claude = match &self.path {
            Some(_) => self.find(&["claude"]),
            None => locate(),
        }.ok_or(crate::chat::mind::NONE)?;
        let browser = self.find(&BROWSERS).ok_or("Rigging needs Chromium, Chrome, Brave, Edge or Vivaldi on this computer, to look at its own work.")?;
        let node = self.find(&["node"]).ok_or("Rigging needs Node.js. Install it from https://nodejs.org.")?;
        step("Fetching the tools…");
        let cli = self.tools(stop)?;
        let work = self.folder.join("work");
        match std::fs::remove_dir_all(&work) { // the last picture's
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
        for dir in ["iki-char/grid", "iki-char/layers", "iki-char/renders/close", "skill/assets"] {
            std::fs::create_dir_all(work.join(dir))?;
        }
        for (name, data) in SKILL {
            std::fs::write(work.join("skill").join(name), data)?;
        }
        std::fs::copy(&self.picture, work.join("iki-char/picture.png"))?;
        let config = json!({"mcpServers": {"iki": {"command": node, "args": [cli], "env": {"CHROME_PATH": browser, "HOME": system::home(), "PATH": self.path.as_deref().unwrap_or_else(|| search_path())}}}});
        let mut args: Vec<String> = ["-p", "--restricted", "--strict-mcp-config", "--no-session-persistence", "--output-format", "stream-json", "--verbose", "--permission-mode", "acceptEdits",
            "--tools", "Read,Write,Edit,Glob,Grep", "--allowedTools", "mcp__iki", "--mcp-config"].map(String::from).into();
        args.push(config.to_string());
        if !self.model.is_empty() {
            args.extend(["--model".into(), self.model.clone()]);
        }
        let mut on = |event: &Value| {
            let content = event["message"]["content"].as_array().filter(|_| event["type"] == "assistant");
            for part in content.into_iter().flatten().filter(|p| p["type"] == "tool_use") {
                step(stage(part["name"].as_str().unwrap_or_default(), &part["input"]));
            }
        };
        step("Reading the instructions…");
        let result = Start { program: &claude, args, input: BRIEF, folder: &work, alone: true, most: HOURS }.run(stop, &mut on)?;
        let report = result["result"].as_str().unwrap_or_default().trim().chars().take(1500).collect();
        let file = work.join(RESULT);
        Ok((if file.is_file() { Some(std::fs::read_to_string(file)?) } else { None }, report))
    }
}

fn stage(tool: &str, given: &Value) -> &'static str {
    match tool.rsplit("__").next().unwrap_or_default() {
        "view_illustration_grid" => "Studying the picture…",
        "cut_layers_from_illustration" => "Cutting it into layers…",
        "auto_rig_from_layers" => "Making it move…",
        "render_poses" => "Drawing it in different poses…",
        "probe_rig" => "Measuring how it moves…",
        "Write" => "Noting where things are…",
        "Edit" => "Correcting a point…",
        "Read" if given["file_path"].as_str().is_some_and(|f| f.ends_with(".png")) => "Looking at the result…",
        "Read" => "Reading the instructions…",
        _ => "Working…",
    }
}
