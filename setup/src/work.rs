use crate::{payload, win::wide};
use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows::{Win32::System::Registry::*, core::PCWSTR};

const NO_WINDOW: u32 = 0x0800_0000;
const SCRIPTS: [&str; 6] = ["uninstall.ps1", "tools/common.ps1", "tools/start-menu.ps1", "tools/lock-screen.ps1", "tools/start-sooner.ps1", "tools/preview-open-with.ps1"];
const KIT: &str = "lumra-setup-";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Install,
    Update,
    Remove,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Wallpaper,
    Quiet,
    Early,
    Lock,
    Icons,
    Everything,
}

pub struct Plan {
    pub mode: Mode,
    pub wanted: Vec<Choice>,
}

pub struct Kit {
    pub dir: PathBuf,
}

fn profile() -> PathBuf {
    env::var_os("USERPROFILE").unwrap_or_default().into()
}

pub fn home() -> PathBuf {
    profile().join(".config").join("lumra")
}

pub fn installed() -> bool {
    home().join("before.json").is_file() || profile().join(".config").join("mac-shell").join("mac-shell.exe").is_file()
}

pub fn has_icons() -> bool {
    home().join("icons").join("MacTahoe").is_dir()
}

pub fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.components().collect::<PathBuf>().to_string_lossy().to_lowercase();
    plain(a) == plain(b)
}

fn system(file: &str) -> PathBuf {
    PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join(file)
}

impl Kit {
    fn folder() -> io::Result<PathBuf> {
        let base = env::temp_dir();
        for n in 0..50 {
            let dir = base.join(format!("{KIT}{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(dir),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("There is no room for temporary files."))
    }

    pub fn unpacked(exe: &[u8]) -> io::Result<Self> {
        let p = payload::find(exe).ok_or_else(|| io::Error::other("This file is not complete. Please download it again."))?;
        let kit = Self { dir: Self::folder()? };
        p.unpack(exe, &kit.dir).inspect_err(|_| kit.clear())?;
        Ok(kit)
    }

    pub fn moved(exe: &Path) -> io::Result<Self> {
        let from = exe.parent().ok_or(io::ErrorKind::NotFound)?;
        let kit = Self { dir: Self::folder()? };
        let copy = || -> io::Result<()> {
            fs::create_dir(kit.dir.join("tools"))?;
            for f in SCRIPTS {
                fs::copy(from.join(f), kit.dir.join(f))?;
            }
            let _ = fs::copy(home().join("Inter.ttf"), kit.dir.join("Inter.ttf"));
            fs::copy(exe, kit.dir.join("lumra-setup.exe")).map(drop)
        };
        copy().inspect_err(|_| kit.clear())?;
        Ok(kit)
    }

    pub fn font(&self) -> Option<PathBuf> {
        [self.dir.join("assets").join("Inter.ttf"), self.dir.join("Inter.ttf")].into_iter().find(|p| p.is_file())
    }

    fn ours(&self) -> bool {
        let name = self.dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        name.starts_with(KIT) && self.dir.parent().is_some_and(|p| same(p, &env::temp_dir()))
    }

    pub fn clear(&self) {
        if !self.ours() {
            return;
        }
        let line = format!("/d /c ping -n 3 127.0.0.1 >nul & rd /s /q \"{}\"", self.dir.display());
        let _ = Command::new(system("cmd.exe")).raw_arg(line).current_dir(env::temp_dir()).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
}

pub fn words(plan: &Plan) -> Vec<&'static str> {
    let has = |c| plan.wanted.contains(&c);
    match plan.mode {
        Mode::Remove => has(Choice::Everything).then_some("-All").into_iter().collect(),
        _ => [(Choice::Wallpaper, "-KeepWallpaper"), (Choice::Quiet, "-KeepSuggestions"), (Choice::Early, "-KeepDelay"), (Choice::Lock, "-KeepLockScreen")].into_iter().filter(|w| !has(w.0)).map(|w| w.1).collect(),
    }
}

fn script(file: &Path, words: &[&str]) -> io::Result<()> {
    let out = Command::new(system("WindowsPowerShell\\v1.0\\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(file)
        .args(words)
        .env_remove("PSModulePath")
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(io::Error::other(reason(&String::from_utf8_lossy(&out.stderr))))
}

pub fn reason(text: &str) -> String {
    let mut lines = text.lines().map(str::trim).take_while(|l| !l.starts_with("At ") && !l.starts_with('+')).filter(|l| !l.is_empty());
    let all = lines.by_ref().collect::<Vec<_>>().join(" ");
    let all = all.split_once(".ps1 : ").map_or(all.as_str(), |s| s.1).trim();
    if all.is_empty() { "Windows PowerShell could not run the setup script.".into() } else { all.chars().take(300).collect() }
}

fn key() -> String {
    let name = env::var("LUMRA_SETUP_KEY").unwrap_or_else(|_| "Lumra".into());
    format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{name}")
}

fn register(exe: &[u8], kit: &Kit) -> io::Result<()> {
    let dir = home().join("setup");
    fs::create_dir_all(dir.join("tools"))?;
    for f in SCRIPTS {
        fs::copy(kit.dir.join(f), dir.join(f))?;
    }
    for f in ["LICENSE.txt", "THIRD-PARTY.txt"] {
        let _ = fs::copy(kit.dir.join(f), dir.join(f));
    }
    let me = dir.join("lumra-setup.exe");
    fs::write(&me, payload::bare(exe))?;
    let size: u64 = ["lumra.exe", "folds-dark.png", "folds-light.png", "Inter.ttf"].iter().filter_map(|f| fs::metadata(home().join(f)).ok()).map(|m| m.len()).sum();
    let key = wide(&key());
    let put = |name: &str, kind: REG_VALUE_TYPE, data: &[u8]| unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(wide(name).as_ptr()), kind.0, Some(data.as_ptr().cast()), data.len() as u32) }.ok().map_err(|e| io::Error::other(e.message()));
    let text = |name: &str, v: &str| put(name, REG_SZ, &wide(v).iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>());
    let number = |name: &str, v: u32| put(name, REG_DWORD, &v.to_le_bytes());
    text("DisplayName", "Lumra")?;
    text("DisplayVersion", VERSION)?;
    text("Publisher", "Allyn Ralf Ledesma")?;
    text("DisplayIcon", &home().join("lumra.ico").to_string_lossy())?;
    text("InstallLocation", &home().to_string_lossy())?;
    text("URLInfoAbout", "https://github.com/nylla8444/lumra")?;
    text("UninstallString", &format!("\"{}\" remove", me.display()))?;
    text("QuietUninstallString", &format!("\"{}\" remove /S", me.display()))?;
    number("EstimatedSize", (size / 1024) as u32)?;
    number("NoModify", 1)?;
    number("NoRepair", 1)
}

fn fetch_icons() -> io::Result<()> {
    let s = Command::new(home().join("lumra.exe")).arg("get-icons").creation_flags(NO_WINDOW).status()?;
    if s.success() { Ok(()) } else { Err(io::Error::other("download")) }
}

pub fn run(plan: &Plan, exe: &[u8], kit: &Kit, say: impl Fn(&str)) -> io::Result<Option<&'static str>> {
    if plan.mode == Mode::Remove {
        say("Removing Lumra...");
        script(&kit.dir.join("uninstall.ps1"), &words(plan))?;
        return Ok(None);
    }
    say(if plan.mode == Mode::Update { "Updating Lumra..." } else { "Installing Lumra..." });
    script(&kit.dir.join("install.ps1"), &words(plan))?;
    if register(exe, kit).is_err() {
        return Ok(Some("Windows did not take the entry in Installed apps. Lumra itself works."));
    }
    if plan.wanted.contains(&Choice::Icons) {
        say("Downloading the icons...");
        if fetch_icons().is_err() {
            return Ok(Some("The icons could not be downloaded. Try again in Desktop Settings."));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_wanted_is_changed() {
        let plan = |mode, wanted: &[Choice]| words(&Plan { mode, wanted: wanted.to_vec() });
        assert_eq!(plan(Mode::Install, &[Choice::Wallpaper, Choice::Quiet, Choice::Early, Choice::Lock]), Vec::<&str>::new());
        assert_eq!(plan(Mode::Install, &[Choice::Wallpaper, Choice::Icons]), ["-KeepSuggestions", "-KeepDelay", "-KeepLockScreen"]);
        assert_eq!(plan(Mode::Update, &[]).len(), 4);
        assert_eq!((plan(Mode::Remove, &[]), plan(Mode::Remove, &[Choice::Everything])), (vec![], vec!["-All"]));
    }

    #[test]
    fn only_our_own_folder_is_cleared() {
        let ours = |dir: PathBuf| Kit { dir }.ours();
        let kit = Kit { dir: Kit::folder().unwrap() };
        assert!(kit.ours());
        fs::remove_dir(&kit.dir).unwrap();
        for dir in [env::temp_dir(), profile().join("Downloads"), profile().join("Downloads").join("lumra-setup-1-0"), home(), home().join("setup"), env::temp_dir().join("other"), PathBuf::new()] {
            assert!(!ours(dir.clone()), "{}", dir.display());
        }
    }

    #[test]
    fn errors_can_be_read() {
        assert_eq!(reason("mac-shell is still running. Quit it in\r\nits menu and try again.\r\nAt C:\\a\\common.ps1:55 char:9\r\n+ throw"), "mac-shell is still running. Quit it in its menu and try again.");
        assert_eq!(reason("C:\\a b\\install.ps1 : Access is denied\r\n    + CategoryInfo"), "Access is denied");
        assert!(!reason("").is_empty());
    }
}
