//! For tests on Windows, where no script can stand in for a program: under the name water it is a module, under the name claude Claude Code.
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let me = std::env::current_exe().unwrap();
    match (me.file_stem().unwrap().to_str().unwrap(), args.first().map(String::as_str)) {
        ("water", None) => water(),
        ("claude", _) => {
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input).unwrap();
            println!("{}", json!({"type": "result", "result": json!({"args": args, "input": input}).to_string()}));
        }
        (_, Some("beat")) => loop { // tells that it is alive
            std::fs::OpenOptions::new().append(true).create(true).open(&args[1]).unwrap().write_all(b".").unwrap();
            std::thread::sleep(Duration::from_millis(50));
        },
        (_, Some("parent")) => drop(std::process::Command::new(&me).args(["beat", &args[1]]).status()),
        (_, Some("starter")) => drop(mirror_nikki::system::bound::command(&me).args(["parent", &args[1]]).status()),
        other => panic!("{other:?}"),
    }
}

fn water() {
    let file = std::path::Path::new(&std::env::var("EXTRA_DATA").unwrap()).join("count");
    for line in std::io::stdin().lock().lines() {
        let m: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let answer = match m["method"].as_str().unwrap() {
            "initialize" => json!({"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "water", "version": "1"}}),
            "tools/list" => json!({"tools": [{"name": "add", "description": "Add glasses.", "inputSchema": {"type": "object", "properties": {"glasses": {"type": "integer"}}}}]}),
            "tools/call" => {
                std::fs::write(&file, m["params"]["arguments"]["glasses"].to_string()).unwrap();
                json!({"content": [{"type": "text", "text": "ok"}]})
            }
            _ => continue,
        };
        println!("{}", json!({"jsonrpc": "2.0", "id": m["id"], "result": answer}));
    }
}
