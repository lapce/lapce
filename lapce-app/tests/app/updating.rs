//! Updating Lapce. A small server on this machine has the release, and scripts stand in for the old
//! Lapce and the new one. An update runs in a process of its own, as each ends with its process.

use std::{
    ffi::OsString,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use lapce_app::update::{
    self, Running,
    testing::{self, Place, Step},
};
use lapce_core::{directory::Directory, process::Start as _};
use sha2::{Digest, Sha256};

pub const OLD: &str = "1.0.0";
/// A nightly has the number of the version that is built next.
pub const NEW: &str = "2.0.0+Nightly.abcdef0";

/// Files for whoever asks, by name, and how often each was asked for.
pub struct Server {
    pub url: String,
    asked: Arc<Mutex<Vec<String>>>,
    /// Whether the files wait. The release itself is told at once.
    pub holds: Arc<Mutex<()>>,
}

impl Server {
    /// Serves the files of `folder`, half of each and no more if `breaks_off`, and the release that
    /// has them as `latest`.
    pub fn start(folder: &Path, breaks_off: bool) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (asked, holds) = (Arc::default(), Arc::<Mutex<()>>::default());
        let server = Server {
            url,
            asked: Arc::clone(&asked),
            holds: holds.clone(),
        };
        let folder = folder.to_path_buf();
        let own = server.url.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let (folder, asked, holds, own) =
                    (folder.clone(), asked.clone(), holds.clone(), own.clone());
                std::thread::spawn(move || {
                    let mut request = Vec::new();
                    let mut byte = [0];
                    while !request.ends_with(b"\r\n\r\n")
                        && stream.read(&mut byte).is_ok_and(|n| n == 1)
                    {
                        request.push(byte[0]);
                    }
                    let request = String::from_utf8_lossy(&request).into_owned();
                    let path = request.split(' ').nth(1).unwrap_or("/");
                    let name = path.trim_start_matches('/').to_string();
                    let is_file = name != LATEST;
                    let file = match is_file {
                        true => std::fs::read(folder.join(&name)).ok(),
                        false => latest(&folder, &own),
                    };
                    asked.lock().unwrap().push(name);
                    let refusal = std::fs::read_to_string(folder.join(REFUSAL));
                    if let (Ok(refusal), false) = (refusal, is_file) {
                        let head = format!(
                            "HTTP/1.1 {refusal}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(head.as_bytes());
                        return;
                    }
                    if is_file {
                        drop(holds.lock().unwrap());
                    }
                    let Some(file) = file else {
                        let none = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                        let _ = stream.write_all(none.as_bytes());
                        return;
                    };
                    let len = file.len();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {len}\r\nconnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let is_cut = breaks_off && is_file;
                    let part = if is_cut { len / 2 } else { len };
                    let _ = stream.write_all(&file[..part]);
                });
            }
        });
        server
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// The name of a file with the status and the headers that the release is refused with.
pub const REFUSAL: &str = "refusal";

/// The path of the release, and the name of a file that is told in its place. An empty one stands
/// for a release that was taken back.
pub const LATEST: &str = "latest";

/// The release as GitHub tells it, with the files that `folder` has now.
fn latest(folder: &Path, url: &str) -> Option<Vec<u8>> {
    if let Ok(told) = std::fs::read_to_string(folder.join(LATEST)) {
        let told = told.replace("SERVER", url).into_bytes();
        return (!told.is_empty()).then_some(told);
    }
    Some(release(folder, "nightly").replace("SERVER", url).into())
}

/// The release `tag` with the files that `folder` has now, on the server SERVER.
pub fn release(folder: &Path, tag: &str) -> String {
    let asset = |name: &String| {
        let file = std::fs::read(folder.join(name)).unwrap();
        serde_json::json!({
            "name": name,
            "browser_download_url": format!("SERVER/{name}"),
            "size": file.len(),
            "digest": format!("sha256:{:x}", Sha256::digest(&file)),
        })
    };
    let names = names_in(folder);
    let files = names.iter().filter(|name| *name != LATEST);
    let assets: Vec<_> = files.map(asset).collect();
    let release = serde_json::json!({
        "tag_name": tag,
        "target_commitish": "abcdef0123",
        "assets": assets,
    });
    release.to_string()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    App,
    Program,
    Portable,
}

/// The kinds that this system can try: those that are files alone need nothing of their own system.
pub fn kinds() -> &'static [Kind] {
    match std::env::consts::OS {
        "macos" => &[Kind::App, Kind::Program, Kind::Portable],
        "windows" => &[Kind::Portable],
        _ => &[Kind::Program, Kind::Portable],
    }
}

/// A folder with an installed Lapce in `apps`, a release in `release`, and what the Lapce that is
/// started leaves, a file for each start, in `started`.
pub struct Installed {
    folder: tempfile::TempDir,
    kind: Kind,
    /// Whether `apps` is a volume of its own.
    is_volume: bool,
}

impl Drop for Installed {
    fn drop(&mut self) {
        if self.is_volume {
            detach(&self.apps());
        }
        #[cfg(target_os = "macos")]
        if self.kind == Kind::App {
            // `open` has made the system note the app.
            let _ = Command::new("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister")
                .arg("-u")
                .arg(self.installed())
                .start_for_status();
        }
    }
}

impl Installed {
    pub fn new(kind: Kind) -> Installed {
        Installed::on(kind, None)
    }

    /// Installed on a volume of its own, if one is given by its format and size.
    fn on(kind: Kind, volume: Option<(&str, &str)>) -> Installed {
        let folder = tempfile::Builder::new()
            .prefix("an update's $HOME 100% 文件 ")
            .tempdir()
            .unwrap();
        for name in ["apps", "release", "started"] {
            std::fs::create_dir(folder.path().join(name)).unwrap();
        }
        let installed = Installed {
            folder,
            kind,
            is_volume: volume.is_some(),
        };
        if let Some((format, size)) = volume {
            let image = installed.path().join("volume.dmg");
            let mut create = Command::new("/usr/bin/hdiutil");
            create.args(["create", "-volname", "Apps", "-size", size]);
            system(create.args(["-fs", format]).arg(&image));
            attach(&image, &installed.apps(), "-readwrite");
        }
        installed.stand_in(&installed.program(), OLD);
        installed.pack(NEW);
        installed
    }

    pub fn path(&self) -> PathBuf {
        std::fs::canonicalize(self.folder.path()).unwrap()
    }

    fn apps(&self) -> PathBuf {
        self.path().join("apps")
    }

    /// The `.app` or the program.
    fn installed(&self) -> PathBuf {
        self.apps().join(match self.kind {
            Kind::App => "Lapce.app",
            Kind::Program => "lapce",
            Kind::Portable => "lapce.exe",
        })
    }

    pub fn program(&self) -> PathBuf {
        program_in(&self.installed())
    }

    pub fn place(&self) -> Place {
        match self.kind {
            Kind::App => Place::App(self.installed()),
            Kind::Program => Place::Program(self.installed()),
            Kind::Portable => Place::Portable(self.installed()),
        }
    }

    /// Writes a program that says `version` when it is asked, and otherwise leaves a file of what it
    /// was started with, and whether the old Lapce had ended.
    fn stand_in(&self, program: &Path, version: &str) {
        let root = self.path();
        #[cfg(unix)]
        self.script(
            program,
            &format!(
                r#"if [ "$1" = --version ]; then echo "Lapce {version}"; exit; fi
{{
    echo "{version}"
    if [ -e '{root}/ended' ]; then echo "after the old one"; fi
    printf '%s\n' "$@"
}} > '{root}/started/'$$.part
mv '{root}/started/'$$.part '{root}/started/'$$"#,
                root = root.to_str().unwrap().replace('\'', r"'\''"),
            ),
        );
        #[cfg(windows)]
        {
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::copy(stand_in(), program).unwrap();
            let mut program = std::fs::OpenOptions::new()
                .append(true)
                .open(program)
                .unwrap();
            let text = format!("{version}\n{}", root.display());
            program.write_all(text.as_bytes()).unwrap();
            program
                .write_all(&(text.len() as u32).to_le_bytes())
                .unwrap();
        }
    }

    #[cfg(unix)]
    pub fn script(&self, program: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(program, format!("#!/bin/sh\n{text}\n")).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(program, mode).unwrap();
        if program.ends_with("Lapce.app/Contents/MacOS/lapce") {
            // In the background, so that nothing of it is seen.
            let info = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>lapce</string>
<key>CFBundleIdentifier</key><string>dev.lapce.updating-test</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSBackgroundOnly</key><true/>
</dict></plist>"#;
            let contents = program.ancestors().nth(2).unwrap();
            std::fs::write(contents.join("Info.plist"), info).unwrap();
        }
    }

    /// Packs a new Lapce of `version` as the release has it.
    fn pack(&self, version: &str) {
        self.pack_with(|program| self.stand_in(program, version));
    }

    pub fn pack_with(&self, write: impl FnOnce(&Path)) {
        let folder = self.path().join("packing");
        let _ = std::fs::remove_dir_all(&folder);
        let packed = match self.kind {
            Kind::App => folder.join("Lapce.app"),
            Kind::Program => folder.join("Lapce/lapce"),
            Kind::Portable => folder.join("lapce.exe"),
        };
        write(&program_in(&packed));
        let asset = self.path().join("release").join(self.place().asset());
        let _ = std::fs::remove_file(&asset);
        match self.kind {
            Kind::App => make_image(&asset, &folder),
            Kind::Program => {
                let file = std::fs::File::create(asset).unwrap();
                let fast = flate2::Compression::fast();
                let gz = flate2::write::GzEncoder::new(file, fast);
                let mut tar = tar::Builder::new(gz);
                tar.append_dir_all("Lapce", folder.join("Lapce")).unwrap();
                tar.into_inner().unwrap().finish().unwrap();
            }
            Kind::Portable => {
                let file = std::fs::File::create(asset).unwrap();
                let mut zip = zip::ZipWriter::new(file);
                let options =
                    zip::write::FileOptions::default().unix_permissions(0o755);
                zip.start_file("lapce.exe", options).unwrap();
                let mut packed = std::fs::File::open(packed).unwrap();
                std::io::copy(&mut packed, &mut zip).unwrap();
                zip.finish().unwrap();
            }
        }
    }

    /// Updates in a process of its own, as `how` says, and returns what became of it.
    fn update(&self, how: How) -> String {
        let server = Server::start(&self.path().join("release"), how.breaks_off);
        self.update_from(&server.url, how)
    }

    fn update_from(&self, url: &str, how: How) -> String {
        self.run("an_update_in_a_process_of_its_own", url, how)
    }

    /// What a start of the Lapce at `program` clears up.
    fn clean_up_as(&self, program: &Path) {
        let how = How {
            program: Some(program.to_path_buf()),
            ..How::default()
        };
        self.run("a_clean_up_in_a_process_of_its_own", "", how);
    }

    fn run(&self, test: &str, url: &str, how: How) -> String {
        let kind = match how.by_installer {
            true => "Installed".to_string(),
            false => format!("{:?}", self.kind),
        };
        let ends_at = how
            .ends_at
            .map_or(String::new(), |step| format!("{step:?}"));
        let path = self.path();
        let program = how.program.unwrap_or_else(|| self.program());
        let env = [
            ("UPDATE_FOLDER", path.to_str().unwrap()),
            ("UPDATE_PROGRAM", program.to_str().unwrap()),
            ("UPDATE_KIND", kind.as_str()),
            ("UPDATE_URL", url),
            ("UPDATE_ENDS_AT", ends_at.as_str()),
            ("UPDATE_KILLS", if how.kills { "yes" } else { "" }),
            (
                "UPDATE_FINDS_PLACE",
                if how.finds_place { "yes" } else { "" },
            ),
        ];
        match crate::run_in_child_with(test, &env) {
            Ok(output) => {
                let result = output.lines().find_map(|l| l.strip_prefix("RESULT "));
                result.unwrap_or("none").to_string()
            }
            Err(output) => {
                assert!(how.kills && !output.contains("panicked"), "{output}");
                "killed".to_string()
            }
        }
    }

    /// What is in the folder of the app or program, by name.
    fn beside(&self) -> Vec<String> {
        names_in(&self.apps())
    }

    pub fn is_alone(&self) -> bool {
        let name = self.installed();
        self.beside() == [name.file_name().unwrap().to_str().unwrap()]
    }

    /// What each Lapce that was started has left, once there are `count`, and a while later still.
    fn started(&self, count: usize) -> Vec<Vec<String>> {
        let folder = self.path().join("started");
        let begun = Instant::now();
        while names_in(&folder).len() < count
            && begun.elapsed() < Duration::from_secs(30)
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(500));
        let started = names_in(&folder).into_iter();
        let read = |name| std::fs::read_to_string(folder.join(name)).unwrap();
        started
            .map(|name| read(name).lines().map(str::to_string).collect())
            .collect()
    }
}

/// How an update is run.
#[derive(Default)]
struct How {
    /// As if the installer of Windows had put the program there.
    by_installer: bool,
    ends_at: Option<Step>,
    kills: bool,
    /// Half of the download comes.
    breaks_off: bool,
    /// The program that runs, if it is another than the installed one.
    program: Option<PathBuf>,
    /// The place is found by the program, as Lapce does.
    finds_place: bool,
}

const STEPS: [Step; 6] = [
    Step::Downloaded,
    Step::Unpacked,
    Step::Tried,
    Step::Noted,
    Step::Between,
    Step::Put,
];

/// The steps that `kind` has: an app changes places in one.
fn steps(kind: Kind) -> impl Iterator<Item = Step> {
    STEPS.into_iter().filter(move |step| match step {
        Step::Noted => kind != Kind::App,
        Step::Between => kind == Kind::Portable,
        _ => true,
    })
}

fn program_in(installed: &Path) -> PathBuf {
    match installed.extension().is_some_and(|ext| ext == "app") {
        true => installed.join("Contents/MacOS/lapce"),
        false => installed.to_path_buf(),
    }
}

/// Without what a volume of the system's own has.
fn names_in(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).unwrap().flatten();
    let mut names: Vec<_> = entries
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| !name.ends_with(".part"))
        .filter(|name| !name.starts_with("._"))
        .filter(|name| ![".fseventsd", ".Trashes", ".DS_Store"].contains(&&**name))
        .collect();
    names.sort();
    names
}

/// The version that the Lapce at `program` says.
#[track_caller]
pub fn version_of(program: &Path) -> String {
    let output = Command::new(program)
        .arg("--version")
        .start_for_output()
        .unwrap();
    let said = String::from_utf8(output.stdout).unwrap();
    said.trim().strip_prefix("Lapce ").unwrap().to_string()
}

/// Makes a disk image at `image` of what is in `folder`, without mounting it.
fn make_image(image: &Path, folder: &Path) {
    let mut make = Command::new("/usr/bin/hdiutil");
    make.args(["makehybrid", "-hfs", "-hfs-volume-name", "Lapce", "-o"]);
    system(make.args([image, folder]));
}

fn attach(image: &Path, at: &Path, how: &str) {
    let mut attach = Command::new("/usr/bin/hdiutil");
    attach.args(["attach", "-nobrowse", "-noautoopen", how, "-mountpoint"]);
    system(attach.args([at, image]));
}

fn detach(at: &Path) {
    let mut last = None;
    for _ in 0..10 {
        let mut detach = Command::new("/usr/bin/hdiutil");
        let output = detach.arg("detach").arg(at).start_for_output().unwrap();
        if output.status.success() {
            return;
        }
        last = Some(output);
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("{} stays mounted: {last:?}", at.display());
}

/// `path` without the prefix that `canonicalize` gives it on Windows.
fn plain(path: PathBuf) -> PathBuf {
    path.to_str().unwrap().replace(r"\\?\", "").into()
}

#[track_caller]
fn system(command: &mut Command) {
    let output = command.start_for_output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
}

/// The program of `stand_in.rs`, built once.
#[cfg(windows)]
fn stand_in() -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let built = folder.join("stand-in.exe");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/app/stand_in.rs");
    let date = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if date(&built) < date(&source) {
        let own = folder.join(format!("stand-in-{}.exe", std::process::id()));
        let mut rustc = Command::new("rustc");
        rustc.args(["--edition", "2024", "-o"]);
        system(rustc.args([&own, &source]));
        // Another test can have been quicker, and run its own.
        let _ = std::fs::rename(own, &built);
    }
    built
}

/// The Lapce that the environment of this process tells of, as this process runs it.
fn run_as_told() -> PathBuf {
    let var = |name: &str| std::env::var(name).unwrap();
    let folder = PathBuf::from(var("UPDATE_FOLDER"));
    let program = PathBuf::from(var("UPDATE_PROGRAM"));
    let path = match var("UPDATE_KIND").as_str() {
        "App" => program.ancestors().nth(3).unwrap().to_path_buf(),
        _ => program.clone(),
    };
    let place = match var("UPDATE_KIND").as_str() {
        "App" => Place::App(path),
        "Program" => Place::Program(path),
        "Installed" => Place::Installed(path),
        _ => Place::Portable(path),
    };
    testing::release_from(format!("{}/{LATEST}", var("UPDATE_URL")));
    let place = var("UPDATE_FINDS_PLACE").is_empty().then_some(place);
    let args: Vec<OsString> =
        vec!["--profile-dir".into(), folder.join("a \"profile\"").into()];
    let step = STEPS
        .into_iter()
        .find(|step| format!("{step:?}") == var("UPDATE_ENDS_AT"));
    if let Some(step) = step {
        testing::end_at(step, !var("UPDATE_KILLS").is_empty());
    }
    testing::run_as(program, place, args);
    folder
}

pub fn an_update_in_a_process_of_its_own() {
    let folder = run_as_told();
    match update::get_ready(None, |_| ()).and_then(|ready| ready.replace()) {
        Ok(()) => {
            println!("RESULT updated");
            // The new one waits for the end of this process, and not for this.
            std::thread::sleep(Duration::from_millis(700));
            std::fs::write(folder.join("ended"), "").unwrap();
            // The end of a test takes all that it has started with it.
            std::process::exit(0);
        }
        Err(failure) => println!("RESULT {failure}"),
    }
}

pub fn a_clean_up_in_a_process_of_its_own() {
    let profile = tempfile::tempdir().unwrap();
    let profile = profile.path().to_path_buf();
    Directory::set_profile_dir(profile);
    // What Lapce up to 0.4.6 has left.
    let updates = Directory::updates_directory().unwrap();
    std::fs::write(updates.join("Lapce-macos.dmg"), "").unwrap();
    std::fs::create_dir(updates.join("Lapce")).unwrap();
    std::fs::write(updates.join("Lapce/lapce"), "").unwrap();
    // The installer is there, and held by nobody, until msiexec opens it.
    for (name, hours) in [("young", 0), ("older", 2)] {
        let folder = updates.join(format!(".lapce-update-{name}"));
        std::fs::create_dir(&folder).unwrap();
        let file = std::fs::File::create(folder.join("Lapce-windows.msi")).unwrap();
        let ago = Duration::from_secs(hours * 60 * 60);
        file.set_modified(std::time::SystemTime::now() - ago)
            .unwrap();
    }
    let folder = run_as_told();
    let old = folder.join("apps/lapce.exe.bak");
    if std::env::var("UPDATE_KIND").unwrap() == "Portable" {
        std::fs::write(&old, "").unwrap();
    }
    update::clean_up();
    assert_eq!(names_in(&updates), [".lapce-update-young"]);
    assert!(!old.exists());
}

/// There the folder of the updates is the one for what is in hand too.
pub fn a_lapce_that_the_installer_put_there_leaves_a_young_installer() {
    let lapce = Installed::new(kinds()[0]);
    let how = How {
        by_installer: true,
        ..How::default()
    };
    lapce.run("a_clean_up_in_a_process_of_its_own", "", how);
}

/// Who can write beside Lapce can put a link there.
#[cfg(unix)]
pub fn a_clean_up_follows_no_link() {
    let lapce = Installed::new(Kind::Program);
    let home = lapce.path().join("home");
    std::fs::create_dir_all(home.join("folder")).unwrap();
    std::fs::write(home.join("folder/a.txt"), "alpha").unwrap();
    std::fs::write(home.join("b.txt"), "beta").unwrap();
    let link = lapce.apps().join(".lapce-update-abc");
    std::os::unix::fs::symlink(&home, &link).unwrap();
    let file = lapce.apps().join(".lapce-update-file");
    std::fs::write(&file, "gamma").unwrap();
    lapce.clean_up_as(&lapce.program());
    assert_eq!(names_in(&home), ["b.txt", "folder"]);
    assert_eq!(names_in(&home.join("folder")), ["a.txt"]);
    assert!(link.is_symlink() && file.exists());
}

pub fn a_lapce_that_notes_what_it_is_in_a_process_of_its_own() {
    std::env::set_current_dir(std::env::var("UPDATE_FOLDER").unwrap()).unwrap();
    Running::note(true, true, &["a plugin".into(), "/another".into()]);
    println!(
        "RESULT {}",
        serde_json::to_string(&testing::running()).unwrap()
    );
}

pub fn a_restart_has_the_arguments_that_say_which_lapce_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let folder = plain(std::fs::canonicalize(folder.path()).unwrap());
    let own = std::env::current_exe().unwrap();
    // As "Install to PATH" makes one.
    #[cfg(unix)]
    let program = {
        let link = folder.join("link");
        std::os::unix::fs::symlink(&own, &link).unwrap();
        link
    };
    #[cfg(windows)]
    let program = own.clone();
    let output = Command::new(program)
        .env(
            "LAPCE_TEST_RUN",
            "a_lapce_that_notes_what_it_is_in_a_process_of_its_own",
        )
        .env("UPDATE_FOLDER", &folder)
        .env("LAPCE_PROFILE_DIR", "a \"profile\"")
        .start_for_output()
        .unwrap();
    let output = String::from_utf8(output.stdout).unwrap();
    let noted = output.lines().find_map(|line| line.strip_prefix("RESULT "));
    let noted: Vec<String> = serde_json::from_str(noted.unwrap()).unwrap();
    let whole = |name: &str| std::path::absolute(folder.join(name)).unwrap();
    let in_folder = |name: &str| whole(name).to_str().unwrap().to_string();
    let own = plain(std::fs::canonicalize(own).unwrap());
    let expected = [
        own.to_str().unwrap(),
        "--profile-dir",
        &in_folder("a \"profile\""),
        "--offline",
        "--disable-plugins",
        "--plugin-path",
        &in_folder("a plugin"),
        "--plugin-path",
        &in_folder("/another"),
    ];
    assert_eq!(noted, expected);
}

pub fn an_update_starts_the_new_one_in_place_of_the_old() {
    for kind in kinds() {
        let lapce = Installed::new(*kind);
        assert_eq!(lapce.update(How::default()), "updated", "{kind:?}");
        let profile = lapce.path().join("a \"profile\"");
        let profile = profile.to_str().unwrap();
        let expected = [NEW, "after the old one", "--new", "--profile-dir", profile];
        assert_eq!(lapce.started(1), [expected], "{kind:?}");
        assert_eq!(version_of(&lapce.program()), NEW);
        assert!(
            !lapce.is_alone(),
            "the old one is there till the new one runs"
        );
        let mut left = lapce.beside().into_iter();
        let folder = left
            .find(|name| name.starts_with(".lapce-update-"))
            .unwrap();
        let left = names_in(&lapce.apps().join(folder));
        assert!(
            !left.contains(&"image".to_string()),
            "it is taken out: {left:?}"
        );
        lapce.clean_up_as(&lapce.program());
        assert!(lapce.is_alone(), "{kind:?}: {:?}", lapce.beside());
        assert_eq!(version_of(&lapce.program()), NEW);
    }
}

pub fn an_update_that_fails_at_any_step_changes_nothing() {
    for kind in kinds() {
        let lapce = Installed::new(*kind);
        for step in steps(*kind) {
            let how = How {
                ends_at: Some(step),
                ..How::default()
            };
            let said = lapce.update(how);
            assert!(
                said.ends_with("a test's failure."),
                "{kind:?} {step:?} {said}"
            );
            assert!(lapce.is_alone(), "{kind:?} {step:?} {:?}", lapce.beside());
            assert_eq!(version_of(&lapce.program()), OLD, "{kind:?} {step:?}");
        }
        assert!(lapce.started(0).is_empty(), "{kind:?}");
    }
}

pub fn an_update_cut_off_at_any_step_leaves_a_lapce_that_starts() {
    for kind in kinds() {
        for step in steps(*kind) {
            let lapce = Installed::new(*kind);
            let how = How {
                ends_at: Some(step),
                kills: true,
                ..How::default()
            };
            assert_eq!(lapce.update(how), "killed");
            if step == Step::Between {
                // What a person finds is the old one, by another name, and it stays.
                let old = lapce.apps().join("lapce-old.exe");
                assert!(!lapce.installed().exists());
                assert_eq!(version_of(&old), OLD);
                for running in [&old, &lapce.apps().join("another.exe")] {
                    lapce.clean_up_as(running);
                    assert_eq!(version_of(&old), OLD);
                }
                std::fs::rename(old, lapce.installed()).unwrap();
            }
            let version = if step == Step::Put { NEW } else { OLD };
            assert_eq!(version_of(&lapce.program()), version, "{kind:?} {step:?}");
            lapce.clean_up_as(&lapce.program());
            assert!(lapce.is_alone(), "{kind:?} {step:?} {:?}", lapce.beside());
            assert_eq!(version_of(&lapce.program()), version, "{kind:?} {step:?}");
        }
    }
}

pub fn an_update_says_why_there_is_no_download() {
    let lapce = Installed::new(kinds()[0]);
    let asset = lapce.place().asset();
    let how = How {
        breaks_off: true,
        ..How::default()
    };
    let not_downloaded = |said: String| {
        let why = said.strip_prefix("The new version can't be downloaded: ");
        let why = why.unwrap_or_else(|| panic!("{said}")).to_string();
        assert!(why.len() > 5 && !why.contains("http"), "{why}");
        why
    };
    not_downloaded(lapce.update(how));
    // Nothing listens there any more.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    not_downloaded(lapce.update_from(&url, How::default()));
    let folder = lapce.path().join("release");
    std::fs::write(folder.join(LATEST), release(&folder, "nightly")).unwrap();
    std::fs::remove_file(folder.join(&asset)).unwrap();
    let why = not_downloaded(lapce.update(How::default()));
    assert_eq!(why, "GitHub answers 404 Not Found.");
    std::fs::remove_file(folder.join(LATEST)).unwrap();
    let why = not_downloaded(lapce.update(How::default()));
    assert_eq!(why, format!("the release has no {asset}."));
    assert!(lapce.is_alone(), "{:?}", lapce.beside());
}

const NOT_COMPLETE: &str = "The download is not complete.";
const NO_CHECKSUM: &str = "GitHub gives no checksum for the new version.";
const NOT_RELEASED: &str = "The download is not the file that Lapce released.";

pub fn a_download_that_is_not_the_released_file_is_refused() {
    for kind in kinds() {
        let lapce = Installed::new(*kind);
        let folder = lapce.path().join("release");
        let path = folder.join(lapce.place().asset());
        let released = std::fs::read(&path).unwrap();
        std::fs::write(folder.join(LATEST), release(&folder, "nightly")).unwrap();
        let mut changed = released.clone();
        let middle = changed.len() / 2;
        changed[middle] ^= 1;
        let half = released[..middle].to_vec();
        let longer = [&released[..], b"more"].concat();
        for (what, file, expected) in [
            ("a byte is another", changed, NOT_RELEASED),
            ("half of it", half, NOT_COMPLETE),
            ("nothing of it", Vec::new(), NOT_COMPLETE),
            ("more than it", longer, NOT_RELEASED),
            ("as it is", released, "updated"),
        ] {
            assert_eq!(version_of(&lapce.program()), OLD);
            assert!(lapce.is_alone(), "{kind:?} {:?}", lapce.beside());
            std::fs::write(&path, file).unwrap();
            let said = lapce.update(How::default());
            assert_eq!(said, expected, "{kind:?}, {what}");
        }
        assert_eq!(version_of(&lapce.program()), NEW);
    }
}

pub fn a_release_without_a_checksum_is_not_downloaded() {
    let lapce = Installed::new(kinds()[0]);
    let folder = lapce.path().join("release");
    for digest in [None, Some("md5:0123"), Some("0123")] {
        let _ = std::fs::remove_file(folder.join(LATEST));
        let mut told: serde_json::Value =
            serde_json::from_str(&release(&folder, "nightly")).unwrap();
        told["assets"][0]["digest"] = digest.into();
        std::fs::write(folder.join(LATEST), told.to_string()).unwrap();
        let server = Server::start(&folder, false);
        let said = lapce.update_from(&server.url, How::default());
        assert_eq!(said, NO_CHECKSUM, "{digest:?}");
        assert_eq!(server.asked(), [LATEST], "{digest:?}");
        assert!(lapce.is_alone(), "{:?}", lapce.beside());
    }
}

pub fn the_version_that_runs_is_not_downloaded_again() {
    let lapce = Installed::new(kinds()[0]);
    let folder = lapce.path().join("release");
    let own = format!("v{}", lapce_core::meta::VERSION);
    std::fs::write(folder.join(LATEST), release(&folder, &own)).unwrap();
    let server = Server::start(&folder, false);
    let said = lapce.update_from(&server.url, How::default());
    let own = lapce_core::meta::VERSION;
    assert_eq!(said, format!("Lapce {own} is the latest version already."));
    assert_eq!(server.asked(), [LATEST]);
    assert!(lapce.is_alone(), "{:?}", lapce.beside());
}

pub fn a_release_that_was_taken_back_is_said() {
    let lapce = Installed::new(kinds()[0]);
    let folder = lapce.path().join("release");
    for (told, why) in [
        ("", "GitHub answers 404 Not Found"),
        ("a page", "GitHub's answer is not a release"),
    ] {
        std::fs::write(folder.join(LATEST), told).unwrap();
        let said = lapce.update(How::default());
        let expected = format!("The new version can't be downloaded: {why}.");
        assert_eq!(said, expected);
    }
    assert!(lapce.is_alone(), "{:?}", lapce.beside());
}

#[cfg(target_os = "macos")]
const OF_THE_SYSTEM: &str = "/System/Applications/Stickies.app";

/// An app of the system's stands in for a Lapce that its team has signed.
#[cfg(target_os = "macos")]
pub fn a_signed_app_is_replaced_by_one_of_its_own_alone() {
    let requirement = testing::requirement_of(Path::new(OF_THE_SYSTEM));
    let requirement = requirement.unwrap().expect("signed by a team");
    let is_own = |app: &Path| testing::is_signed_as(app, &requirement).unwrap();
    assert!(is_own(Path::new(OF_THE_SYSTEM)), "{requirement}");
    let another = Path::new("/System/Applications/TextEdit.app");
    assert!(!is_own(another), "another app of the same signer");

    let lapce = Installed::new(Kind::App);
    let app = lapce.installed();
    assert_eq!(testing::requirement_of(&app).unwrap(), None);
    assert!(!is_own(&app), "with no signature");
    let sign = |app: &Path| {
        let mut sign = Command::new("codesign");
        sign.args(["-s", "-", "-f", "-i", "com.apple.Stickies"]);
        system(sign.arg(app));
    };
    sign(&app);
    assert_eq!(testing::requirement_of(&app).unwrap(), None);
    assert!(!is_own(&app), "signed by no team, under the same name");
}

#[cfg(target_os = "macos")]
pub fn an_app_that_was_changed_after_it_was_signed_is_refused() {
    let lapce = Installed::new(Kind::App);
    let app = lapce.installed();
    let resources = app.join("Contents/Resources");
    std::fs::create_dir(&resources).unwrap();
    std::fs::write(resources.join("one"), "one").unwrap();
    let mut sign = Command::new("codesign");
    system(sign.args(["-s", "-", "-f", "-i", "of.a.test"]).arg(&app));
    let is_whole =
        || testing::is_signed_as(&app, "identifier \"of.a.test\"").unwrap();
    assert!(is_whole());
    assert!(!testing::is_signed_as(&app, "identifier \"another\"").unwrap());
    std::fs::write(resources.join("one"), "two").unwrap();
    assert!(!is_whole(), "a file is another");
    std::fs::write(resources.join("one"), "one").unwrap();
    assert!(is_whole());
    std::fs::write(resources.join("two"), "").unwrap();
    assert!(!is_whole(), "a file is there too");
}

/// It is not run for its version either.
#[cfg(target_os = "macos")]
pub fn an_update_that_somebody_else_has_signed_is_not_taken() {
    let lapce = Installed::new(Kind::App);
    let app = lapce.installed();
    std::fs::remove_dir_all(&app).unwrap();
    // Without the attributes, which keep a copy of the system's from being changed.
    system(Command::new("cp").args(["-RX", OF_THE_SYSTEM]).arg(&app));
    let ran = lapce.path().join("ran");
    lapce.pack_with(|program| {
        let text = format!("touch '{}'; echo Lapce 2.0.0", {
            ran.to_str().unwrap().replace('\'', r"'\''")
        });
        lapce.script(program, &text);
    });
    assert_eq!(lapce.update(How::default()), NOT_RELEASED);
    assert!(!ran.exists());
    assert!(lapce.is_alone(), "{:?}", lapce.beside());
    assert!(app.join("Contents/MacOS/Stickies").exists());
}

#[cfg(unix)]
const DOES_NOT_START: &str = "The new version does not start on this computer.";

#[cfg(unix)]
pub fn a_new_version_that_does_not_start_is_not_taken() {
    let lapce = Installed::new(kinds()[0]);
    for text in [
        "exit 3",
        "echo Lapce 2.0.0; exit 3",
        "echo Lapdev 2.0.0",
        "exit 0",
    ] {
        lapce.pack_with(|program| lapce.script(program, text));
        assert_eq!(lapce.update(How::default()), DOES_NOT_START, "{text}");
    }
    // A program of another machine.
    lapce.pack_with(|program| {
        lapce.script(program, "");
        std::fs::write(program, b"\x7fELF nothing that runs").unwrap();
    });
    assert_eq!(lapce.update(How::default()), DOES_NOT_START);
    assert!(lapce.is_alone(), "{:?}", lapce.beside());
    assert_eq!(version_of(&lapce.program()), OLD);
}

#[cfg(unix)]
pub fn a_new_version_that_hangs_is_not_waited_for() {
    let folder = tempfile::tempdir().unwrap();
    let lapce = Installed::new(Kind::Program);
    // What it has started holds its output open, and it takes a while to say its version. A new
    // program can take seconds to start on a busy machine.
    let (short, long) = (Duration::from_secs(2), Duration::from_secs(120));
    for (text, bound, starts) in [
        ("exec sleep 60", short, false),
        ("sleep 60 & echo Lapce 2.0.0; wait", short, false),
        ("sleep 1; echo Lapce 2.0.0", long, true),
        ("sleep 60 & echo Lapce 2.0.0", long, true),
    ] {
        let program = folder.path().join("lapce");
        let _ = std::fs::remove_file(&program);
        lapce.script(&program, text);
        let begun = Instant::now();
        let tried = testing::try_out(&program, bound);
        assert_eq!(tried.is_ok(), starts, "{text}: {tried:?}");
        assert!(begun.elapsed() < Duration::from_secs(50), "{text}");
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::Permissions::from_mode(mode);
    std::fs::set_permissions(path, mode).unwrap();
}

#[cfg(unix)]
pub fn an_update_of_a_place_that_cannot_be_written_downloads_nothing() {
    // SAFETY: it has no conditions.
    if unsafe { libc::geteuid() } == 0 {
        println!("root can write everywhere");
        return;
    }
    for kind in kinds() {
        let lapce = Installed::new(*kind);
        let mut folders = vec![lapce.apps()];
        if *kind == Kind::App {
            // Of a person who can write in the folder and not in the app.
            folders.extend([lapce.installed(), lapce.installed().join("Contents")]);
        }
        for folder in folders {
            let server = Server::start(&lapce.path().join("release"), false);
            set_mode(&folder, 0o555);
            let said = lapce.update_from(&server.url, How::default());
            set_mode(&folder, 0o755);
            let expected = format!(
                "Lapce can't replace itself in {}. Update it the way it was installed.",
                lapce.apps().display()
            );
            assert_eq!(said, expected, "{kind:?}");
            assert!(server.asked().is_empty(), "{:?}", server.asked());
            assert!(lapce.is_alone());
        }
    }
}

#[cfg(target_os = "macos")]
pub fn a_program_in_no_app_is_not_replaced() {
    let lapce = Installed::new(Kind::App);
    for name in ["bin/lapce", "Lapce/Contents/MacOS/lapce", "Lapce.app/lapce"] {
        let program = lapce.path().join(name);
        lapce.stand_in(&program, OLD);
        let how = How {
            program: Some(program.clone()),
            finds_place: true,
            ..How::default()
        };
        let folder = program.parent().unwrap().display();
        assert_eq!(
            lapce.update(how),
            format!(
                "Lapce can't replace itself in {folder}. Update it the way it was installed."
            )
        );
    }
    let how = How {
        finds_place: true,
        ..How::default()
    };
    assert_eq!(lapce.update(how), "updated");
}

#[cfg(target_os = "macos")]
pub fn an_app_opened_in_its_disk_image_is_to_be_moved_first() {
    let lapce = Installed::new(Kind::App);
    let image = lapce.path().join("release/Lapce-macos.dmg");
    let mounted = lapce.path().join("mounted");
    std::fs::create_dir(&mounted).unwrap();
    attach(&image, &mounted, "-readonly");
    let how = How {
        program: Some(program_in(&mounted.join("Lapce.app"))),
        ..How::default()
    };
    let said = lapce.update(how);
    detach(&mounted);
    assert_eq!(said, "Move Lapce to Applications first.");
}

#[cfg(target_os = "macos")]
pub fn an_update_on_a_full_disk_changes_nothing() {
    let lapce = Installed::on(Kind::App, Some(("HFS+", "20m")));
    lapce.pack_with(|program| {
        lapce.stand_in(program, NEW);
        let much = program.with_file_name("much");
        std::fs::write(much, vec![7; 3 << 20]).unwrap();
    });
    let much = lapce.apps().join("much");
    // Too little for the download, and enough for that but not for what is in it.
    for free in [1 << 20, 9 << 19] {
        let mut file = std::fs::File::create(&much).unwrap();
        while free_on(&lapce.apps()) > free {
            file.write_all(&vec![7; 1 << 16]).unwrap();
            file.sync_all().unwrap();
        }
        assert_eq!(
            lapce.update(How::default()),
            "The new version can't be unpacked: there is no room on the disk."
        );
        std::fs::remove_file(&much).unwrap();
        assert!(lapce.is_alone(), "{:?}", lapce.beside());
        assert_eq!(version_of(&lapce.program()), OLD);
    }
    assert_eq!(lapce.update(How::default()), "updated");
}

#[cfg(target_os = "macos")]
fn free_on(volume: &Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let volume = std::ffi::CString::new(volume.as_os_str().as_bytes()).unwrap();
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `volume` ends with a nul, and `stat` is filled if the call says so.
    unsafe {
        assert_eq!(libc::statfs(volume.as_ptr(), stat.as_mut_ptr()), 0);
        let stat = stat.assume_init();
        stat.f_bavail * u64::from(stat.f_bsize)
    }
}

/// Signed with no certificate, and by a program that is no script, whose signature is elsewhere.
#[cfg(target_os = "macos")]
pub fn an_updated_app_is_the_same_folder_with_a_whole_signature() {
    use std::os::unix::fs::MetadataExt;
    let lapce = Installed::new(Kind::App);
    lapce.pack_with(|program| {
        lapce.stand_in(program, NEW);
        let source = lapce.path().join("lapce.c");
        let text =
            format!("#include <stdio.h>\nint main() {{ puts(\"Lapce {NEW}\"); }}");
        std::fs::write(&source, text).unwrap();
        system(Command::new("cc").arg("-o").arg(program).arg(&source));
        let app = program.ancestors().nth(3).unwrap();
        system(Command::new("codesign").args(["-s", "-", "-f"]).arg(app));
    });
    // As a release's is made. The quicker way gives every file an attribute that is not signed.
    let image = lapce.path().join("release/Lapce-macos.dmg");
    std::fs::remove_file(&image).unwrap();
    let volume = lapce.path().join("volume");
    std::fs::create_dir(&volume).unwrap();
    let mut create = Command::new("/usr/bin/hdiutil");
    create.args(["create", "-volname", "Lapce", "-size", "10m", "-fs", "HFS+"]);
    system(create.arg(&image));
    attach(&image, &volume, "-readwrite");
    let packed = lapce.path().join("packing/Lapce.app");
    let copied = Command::new("ditto")
        .args([packed, volume.join("Lapce.app")])
        .start_for_status();
    detach(&volume);
    assert!(copied.unwrap().success());
    let look = || std::fs::metadata(lapce.installed()).unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    let app = std::fs::File::open(lapce.installed()).unwrap();
    app.set_modified(std::time::SystemTime::now() - day)
        .unwrap();
    let before = look().ino();
    assert_eq!(lapce.update(How::default()), "updated");
    let age = look().modified().unwrap().elapsed().unwrap_or_default();
    assert!(
        age < day / 2,
        "the system reads the app's version again: {age:?}"
    );
    assert_eq!(look().ino(), before);
    let mut verify = Command::new("codesign");
    system(
        verify
            .args(["--verify", "--deep", "--strict"])
            .arg(lapce.installed()),
    );
    assert_eq!(version_of(&lapce.program()), NEW);
}

/// exFAT can't have two folders change places, and HFS+ can't either.
#[cfg(target_os = "macos")]
pub fn an_app_on_a_volume_that_cannot_swap_is_renamed() {
    let installed = || Installed::on(Kind::App, Some(("ExFAT", "20m")));
    let lapce = installed();
    let own = lapce.apps().join("Lapce old.app");
    std::fs::create_dir(&own).unwrap();
    for step in [Step::Noted, Step::Between, Step::Put] {
        let how = How {
            ends_at: Some(step),
            ..How::default()
        };
        let said = lapce.update(how);
        assert!(said.ends_with("a test's failure."), "{step:?} {said}");
        assert_eq!(version_of(&lapce.program()), OLD, "{step:?}");
        assert_eq!(lapce.beside(), ["Lapce old.app", "Lapce.app"], "{step:?}");
    }
    assert_eq!(lapce.update(How::default()), "updated");
    assert_eq!(version_of(&lapce.program()), NEW);
    let old = lapce.apps().join("Lapce old 2.app");
    // Started by hand, it does not delete itself.
    lapce.clean_up_as(&program_in(&old));
    assert_eq!(version_of(&program_in(&old)), OLD);
    lapce.clean_up_as(&lapce.program());
    // The one that the person has of that name stays.
    assert_eq!(lapce.beside(), ["Lapce old.app", "Lapce.app"]);
    drop(lapce);

    let lapce = installed();
    let how = How {
        ends_at: Some(Step::Between),
        kills: true,
        ..How::default()
    };
    assert_eq!(lapce.update(how), "killed");
    let old = lapce.apps().join("Lapce old.app");
    assert!(!lapce.installed().exists());
    for running in [&old, &lapce.apps().join("Another.app")] {
        lapce.clean_up_as(&program_in(running));
        assert_eq!(version_of(&program_in(&old)), OLD);
    }
    std::fs::rename(&old, lapce.installed()).unwrap();
    lapce.clean_up_as(&lapce.program());
    assert!(lapce.is_alone(), "{:?}", lapce.beside());
}

pub fn a_lapce_that_starts_leaves_the_update_of_another_alone() {
    for kind in kinds() {
        let lapce = Installed::new(*kind);
        let server = Server::start(&lapce.path().join("release"), false);
        std::thread::scope(|scope| {
            let hold = server.holds.lock().unwrap();
            let update =
                scope.spawn(|| lapce.update_from(&server.url, How::default()));
            while server.asked().len() < 2 {
                std::thread::sleep(Duration::from_millis(20));
            }
            let during = lapce.beside();
            assert_eq!(during.len(), 2, "{during:?}");
            lapce.clean_up_as(&lapce.program());
            assert_eq!(lapce.beside(), during);
            drop(hold);
            assert_eq!(update.join().unwrap(), "updated");
        });
        lapce.clean_up_as(&lapce.program());
        assert!(lapce.is_alone(), "{:?}", lapce.beside());
    }
}

/// Another Lapce that updates at the same time takes it away between two renames.
pub fn an_old_one_that_is_away_for_a_moment_is_waited_for() {
    let lapce = Installed::new(Kind::Portable);
    let program = lapce.program();
    let folder = testing::Folder::new(program.parent().unwrap()).unwrap();
    let new = folder.path().join("lapce.exe");
    lapce.stand_in(&new, NEW);
    let away = program.with_extension("away");
    std::fs::rename(&program, &away).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            std::fs::rename(&away, &program).unwrap();
        });
        let put = lapce.place().put(&new, &folder);
        put.unwrap();
    });
    assert_eq!(version_of(&program), NEW);
}

pub fn two_that_update_at_once_leave_the_new_version() {
    for kind in kinds() {
        let lapce = Installed::new(*kind);
        let server = Server::start(&lapce.path().join("release"), false);
        std::thread::scope(|scope| {
            let hold = server.holds.lock().unwrap();
            let updates = [(), ()].map(|()| {
                scope.spawn(|| lapce.update_from(&server.url, How::default()))
            });
            // The release and the file, for each.
            while server.asked().len() < 4 {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(hold);
            for update in updates {
                assert_eq!(update.join().unwrap(), "updated", "{kind:?}");
            }
        });
        assert_eq!(version_of(&lapce.program()), NEW);
        assert_eq!(lapce.started(2).len(), 2);
        lapce.clean_up_as(&lapce.program());
        assert!(lapce.is_alone(), "{kind:?} {:?}", lapce.beside());
        assert_eq!(version_of(&lapce.program()), NEW);
    }
}

pub fn nothing_is_started_beside_an_old_one_that_does_not_end() {
    let lapce = Installed::new(kinds()[0]);
    let start = |old: u32| {
        testing::start_program_when_gone(
            old,
            Duration::from_secs(1),
            &lapce.program(),
            &["--new".as_ref()],
            None,
        )
        .unwrap()
    };
    // This process does not end.
    start(std::process::id());
    std::thread::sleep(Duration::from_secs(3));
    assert!(lapce.started(0).is_empty());
    let mut ended = Command::new(lapce.program())
        .arg("--version")
        .start()
        .unwrap();
    ended.wait().unwrap();
    start(ended.id());
    assert_eq!(lapce.started(1).len(), 1);
}

/// The line for the installer, with a stand-in for `msiexec`. A policy can hold PowerShell to a
/// language that calls no method.
#[cfg(windows)]
pub fn the_installer_runs_after_the_old_one_and_before_the_new() {
    for (says, limited) in [
        ("installer", false),
        ("installer that is declined", false),
        ("installer", true),
    ] {
        testing::limit_powershell(limited);
        let lapce = Installed::new(Kind::Portable);
        let msiexec = lapce.path().join("msi exec.exe");
        lapce.stand_in(&msiexec, says);
        let installer = lapce.path().join("Lapce-windows.msi");
        let mut old = Command::new(lapce.program()).arg("--stay").start().unwrap();
        testing::start_program_when_gone(
            old.id(),
            Duration::from_secs(20),
            &lapce.program(),
            &["--new".as_ref()],
            Some((Some(&msiexec), &installer)),
        )
        .unwrap();
        std::thread::sleep(Duration::from_secs(4));
        assert!(lapce.started(0).is_empty());
        old.kill().unwrap();
        old.wait().unwrap();
        let mut started = lapce.started(2);
        started.sort();
        let installer = plain(installer);
        let installer = installer.to_str().unwrap();
        let expected: [&[&str]; 2] = [
            &[OLD, "after the old one", "--new"],
            &[says, "/i", installer, "/qb!", "/norestart"],
        ];
        assert_eq!(started, expected, "limited: {limited}");
        // The new one wrote it last.
        let folder = std::fs::read_to_string(lapce.path().join("folder")).unwrap();
        let home = Directory::home_dir().unwrap();
        let [folder, home] =
            [folder.into(), home].map(|path: PathBuf| path.canonicalize().unwrap());
        assert_eq!(folder, home);
    }
}

#[cfg(windows)]
pub fn the_installer_waits_for_the_other_lapce_to_be_closed() {
    let lapce = Installed::new(Kind::Portable);
    let program = plain(lapce.program());
    let place = Place::Installed(program.clone());
    place.look().unwrap();
    let mut other = Command::new(&program).arg("--stay").start().unwrap();
    let said = place.look().unwrap_err().to_string();
    other.kill().unwrap();
    other.wait().unwrap();
    assert_eq!(said, "Close the other Lapce first.");
    place.look().unwrap();
}
