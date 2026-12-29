//! Stands in for Lapce, or for the installer, in the tests of updating on Windows, which starts no
//! script by the name of a program. It is built by itself, and a copy has at its end what it says,
//! the folder of the test, and how long the two are.

use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};

fn main() {
    let mut file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
    file.seek(SeekFrom::End(-4)).unwrap();
    let mut len = [0; 4];
    file.read_exact(&mut len).unwrap();
    let len = u32::from_le_bytes(len) as i64;
    file.seek(SeekFrom::End(-4 - len)).unwrap();
    let mut text = vec![0; len as usize];
    file.read_exact(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    let (says, root) = text.split_once('\n').unwrap();
    let root = Path::new(root);

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => return println!("Lapce {says}"),
        Some("--stay") => return std::thread::sleep(Duration::from_secs(30)),
        _ => {}
    }
    let mut lines = vec![says.to_string()];
    if root.join("ended").exists() {
        lines.push("after the old one".to_string());
    }
    lines.extend(args);
    let folder = std::env::current_dir().unwrap();
    std::fs::write(root.join("folder"), folder.to_str().unwrap()).unwrap();
    let id = std::process::id().to_string();
    let part = root.join("started").join(format!("{id}.part"));
    std::fs::write(&part, lines.join("\n")).unwrap();
    std::fs::rename(part, root.join("started").join(id)).unwrap();
    if says.starts_with("installer") {
        std::thread::sleep(Duration::from_secs(1));
        std::fs::write(root.join("ended"), "").unwrap();
        // What `msiexec` says of a person who declined.
        std::process::exit(if says.ends_with("declined") { 1602 } else { 0 });
    }
}
