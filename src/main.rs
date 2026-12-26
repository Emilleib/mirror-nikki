//! Mirror Nikki: a figure on the desktop. This is her window; what she is comes from the library.
#![cfg_attr(windows, windows_subsystem = "windows")] // or a black window would come along
mod window;

use mirror_nikki::Error;
use mirror_nikki::modules::{Card, Module, Store};

const HELP: &str = "mirror-nikki [FIGURE.iki] [--cut SHARE] [--fps N]    show the figure, or the one in that file
mirror-nikki --quit                                  send away the one that is there
mirror-nikki --talk                                  as if the microphone's button were pressed (Linux)
mirror-nikki --mcp                                   an MCP server through which other programs ping the figure (see Pings)
mirror-nikki --new NAME                              begin a module of your own
mirror-nikki --check FOLDER [TOOL [ARGUMENTS]]       try a module out, without what it has kept

Drag the figure anywhere, and click it for the panel. The pin keeps it above other windows, the cross closes it.
--fps is how often it may be drawn; when it hardly moves it is less.
--cut leaves out that share of the height of the FIGURE from below, such as 0.11.";

pub struct Wishes {
    pub figure: Option<String>,
    pub cut: f64,
    pub fps: f64,
    pub quit: bool,
    pub talk: bool,
}

fn wishes() -> Result<Option<Wishes>, Error> {
    let mut wishes = Wishes { figure: None, cut: 0.0, fps: 60.0, quit: false, talk: false };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = |lo: f64, hi: f64| -> Result<f64, Error> {
            let given = args.next().and_then(|v| v.parse().ok()).filter(|v| (lo..=hi).contains(v));
            given.ok_or_else(|| format!("{arg} needs a number from {lo} to {hi}").into())
        };
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--quit" => wishes.quit = true,
            "--talk" => wishes.talk = true,
            "--cut" => wishes.cut = number(0.0, 0.8)?,
            "--fps" => wishes.fps = number(1.0, 240.0)?,
            a if a.starts_with('-') => return Err(format!("there is no {a}; see --help").into()),
            _ => wishes.figure = Some(arg),
        }
    }
    Ok(Some(wishes))
}

/// Starts a module, draws its page and runs one of its tools.
fn check(folder: &str, tool: Option<&str>, args: Option<&str>) -> Result<(), Error> {
    let card = Card::read(&std::path::Path::new(folder).canonicalize()?)?;
    println!("{}: {}", card.title, card.about);
    if card.is_program() {
        return mirror_nikki::modules::program::check(card, tool, args);
    }
    let look = mirror_nikki::panel::theme::look("sky");
    let mut module = Module::start(card, Store::Memory(Default::default()), look)?;
    if module.has_page() {
        let ctx = egui::Context::default();
        ctx.options_mut(|o| o.max_passes = 1.try_into().unwrap());
        for _ in 0..2 {
            let _ = ctx.run_ui(Default::default(), |ui| module.page(ui, look));
            if let Some(err) = module.error.take() {
                return Err(format!("its page fails: {err}").into());
            }
        }
        println!("Its page can be drawn.");
    }
    if let Some(now) = module.now() {
        println!("The assistant is told: {now}");
    }
    for tool in module.tools()? {
        println!("Tool {}: {} {}", tool.name, tool.about, tool.args);
    }
    if let Some(tool) = tool {
        let done = module.run(tool, &serde_json::from_str(args.unwrap_or("{}"))?)?;
        println!("{tool} says: {}\nThe user is told: {}{}", done.result, done.did.as_deref().unwrap_or("nothing"), if done.undo.is_some() { ", with an Undo button" } else { "" });
    }
    Ok(())
}

fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--new", id] => {
            let folder = mirror_nikki::modules::create(&window::folder().join("modules"), id)?;
            println!("{}\nThe guide is README.md in the folder above it.", folder.display());
            return Ok(());
        }
        ["--mcp"] => return mirror_nikki::modules::pings::Pings::new(&window::folder()).serve(),
        ["--check", folder, ref rest @ ..] if rest.len() < 3 => return check(folder, rest.first().copied(), rest.get(1).copied()),
        ["--with-me", _, ..] => {
            let rest: Vec<_> = std::env::args_os().skip(2).collect();
            std::process::exit(mirror_nikki::system::bound::with_me(&rest[0], &rest[1..]));
        }
        _ => {}
    }

    let Some(wishes) = wishes()? else {
        println!("{HELP}");
        return Ok(());
    };
    window::show(&wishes)
}

fn main() {
    #[cfg(windows)]
    window::os::terminal();
    mirror_nikki::chat::service::plain_lookups();
    mirror_nikki::chat::service::trusted_in(window::folder().join("trusted"));
    if let Err(err) = run() {
        eprintln!("mirror-nikki: {err}");
        #[cfg(windows)]
        window::os::complain(&err.to_string());
        std::process::exit(1);
    }
}
