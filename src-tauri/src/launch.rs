mod auth;
mod install;
mod process;
mod profile;

use crate::hero::HeroHost;
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tauri::Manager;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Idle,
    Preparing,
    SigningIn,
    Initializing,
    Running,
    WorldReady,
    WorldLoadFailed,
    Exited,
    Cancelled,
    Failed,
}

impl Phase {
    fn busy(self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::SigningIn
                | Self::Initializing
                | Self::Running
                | Self::WorldReady
                | Self::WorldLoadFailed
        )
    }

    fn cancellable(self) -> bool {
        matches!(self, Self::Preparing | Self::SigningIn | Self::Initializing)
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: Phase,
    message: String,
    game_log: Option<PathBuf>,
    crash_reports: Option<PathBuf>,
    diagnostics: Option<PathBuf>,
    cancel_requested: bool,
    sign_in: Option<auth::Prompt>,
}

#[derive(Default)]
struct State {
    status: Status,
    account: Option<auth::Account>,
}

#[derive(Clone, Default)]
pub struct Coordinator(Arc<Mutex<State>>);

impl Coordinator {
    fn update(&self, phase: Phase, message: impl Into<String>) {
        let mut state = self.0.lock().unwrap();
        let state = &mut state.status;
        state.phase = phase;
        state.message = message.into();
        if let Some(path) = &state.diagnostics {
            if let Ok(mut log) = OpenOptions::new().append(true).create(true).open(path) {
                let _ = writeln!(log, "{phase:?}: {}", state.message);
            }
        }
    }

    fn set_prompt(&self, prompt: Option<auth::Prompt>) {
        let mut state = self.0.lock().unwrap();
        state.status.sign_in = prompt;
    }

    fn check(&self) -> Result<()> {
        ensure!(!self.cancelled(), "Launch cancelled.");
        Ok(())
    }

    fn cancelled(&self) -> bool {
        self.0.lock().unwrap().status.cancel_requested
    }
    fn phase(&self) -> Phase {
        self.0.lock().unwrap().status.phase
    }
}

fn component(name: &str) -> Result<()> {
    ensure!(
        matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        ) && Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name)
            && !name.contains(['\n', '\r', '\0', ':']),
        "Invalid Minecraft directory or version name."
    );
    Ok(())
}

fn validate_server(address: &str) -> Result<String> {
    let address = address.trim();
    ensure!(
        !address.is_empty()
            && address.len() <= 253
            && address
                .bytes()
                .all(|b| { b.is_ascii_alphanumeric() || b"-.[]:".contains(&b) }),
        "Enter a server address such as play.example.com or play.example.com:25565."
    );
    Ok(address.to_owned())
}

fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("Project-Lattice/0.6")
        .build()?)
}

#[tauri::command]
pub fn launch_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, Coordinator>,
    quick: bool,
    server: Option<String>,
) -> Result<Status, String> {
    let server = server
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(validate_server)
        .transpose()
        .map_err(|error| error.to_string())?;
    let job = state.inner().clone();
    let initial = {
        let mut state = job.0.lock().unwrap();
        if state.status.phase.busy() {
            return Ok(state.status.clone());
        }
        state.status = Status {
            phase: Phase::Preparing,
            message: "Preparing Minecraft…".into(),
            ..Default::default()
        };
        state.status.clone()
    };
    let worker = job.clone();
    let result = thread::Builder::new()
        .name("strata-minecraft".into())
        .spawn(move || {
            let result = supervise(&app, &worker, quick, server);
            app.state::<HeroHost>().suspend(false);
            worker.set_prompt(None);
            match result {
                _ if worker.cancelled() => worker.update(Phase::Cancelled, "Launch cancelled."),
                Ok(()) => worker.update(Phase::Exited, "Minecraft closed."),
                Err(error) => worker.update(Phase::Failed, format!("{error:#}")),
            }
        });
    if result.is_err() {
        job.update(Phase::Failed, "The launch coordinator could not start.");
        return Err("The launch coordinator could not start.".into());
    }
    Ok(initial)
}

fn supervise(
    app: &tauri::AppHandle,
    job: &Coordinator,
    quick: bool,
    server: Option<String>,
) -> Result<()> {
    let id = auth::client_id()?;
    let root = app.path().app_data_dir()?.join("minecraft");
    profile::reject_link(&root)?;
    fs::create_dir_all(&root)?;
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
    let root = root.canonicalize()?;
    let lock_path = root.join(".launch.lock");
    profile::reject_link(&lock_path)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.try_lock()
        .map_err(|_| anyhow::anyhow!("Another Project Lattice Minecraft session is active."))?;
    let diagnostics = root.join("launch.log");
    profile::reject_link(&diagnostics)?;
    job.0.lock().unwrap().status.diagnostics = Some(diagnostics);
    let http = http()?;
    let cached = job
        .0
        .lock()
        .unwrap()
        .account
        .clone()
        .filter(|account| account.valid(&id));
    let account = if let Some(account) = cached {
        account
    } else {
        job.update(
            Phase::SigningIn,
            "Sign in to Microsoft to verify Minecraft ownership.",
        );
        let account = auth::sign_in(&http, id, job)?;
        job.0.lock().unwrap().account = Some(account.clone());
        account
    };
    job.update(
        Phase::Preparing,
        "Preparing the Project Lattice-managed Minecraft installation…",
    );
    let source = std::env::var_os("STRATA_MODRINTH_ROOT")
        .map(PathBuf::from)
        .unwrap_or(
            app.path()
                .home_dir()?
                .join("Library/Application Support/ModrinthApp"),
        );
    let cache = source.join("meta").canonicalize().ok();
    let (profile, instance) = profile::open(&root, &source, job)?;
    let logs = instance.join("logs");
    profile::reject_link(&logs)?;
    fs::create_dir_all(&logs)?;
    let game_log = logs.join(format!("strata-{}.log", uuid::Uuid::new_v4()));
    let crashes = instance.join("crash-reports");
    profile::reject_link(&crashes)?;
    {
        let mut state = job.0.lock().unwrap();
        state.status.game_log = Some(game_log.clone());
        state.status.crash_reports = Some(crashes);
    }
    let installed = install::prepare(&http, &root, cache.as_deref(), &instance, &profile, job)?;
    job.check()?;
    let target = if let Some(server) = server {
        install::Target::Server(server)
    } else if quick {
        profile
            .world
            .clone()
            .map_or(install::Target::Title, install::Target::World)
    } else {
        install::Target::Title
    };
    let (command, args) = installed
        .command(&account, &target)
        .context("Could not construct the Minecraft launch command.")?;
    ensure!(
        account.valid(&account.client_id),
        "Microsoft sign-in expired during installation. Press Play again."
    );
    process::run(app, job, command, &args, &account.token, &game_log)
}

#[tauri::command]
pub fn launch_status(state: tauri::State<'_, Coordinator>) -> Status {
    state.0.lock().unwrap().status.clone()
}

#[tauri::command]
pub fn launch_cancel(state: tauri::State<'_, Coordinator>) -> Status {
    let mut state = state.0.lock().unwrap();
    if state.status.phase.cancellable() {
        state.status.cancel_requested = true;
    }
    state.status.clone()
}

#[tauri::command]
pub fn launch_open_sign_in(state: tauri::State<'_, Coordinator>) -> Result<(), String> {
    let url = state
        .0
        .lock()
        .unwrap()
        .status
        .sign_in
        .as_ref()
        .map(|prompt| prompt.verification_uri.clone())
        .ok_or_else(|| "No Microsoft sign-in request is active.".to_owned())?;
    std::process::Command::new("/usr/bin/open")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|_| "Could not open the Microsoft sign-in page.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_address_is_one_quick_play_value() {
        assert_eq!(
            validate_server("example.net:25565").unwrap(),
            "example.net:25565"
        );
        assert!(validate_server("example.net --demo").is_err());
        assert!(validate_server("https://example.net/").is_err());
    }

    #[test]
    #[ignore = "downloads or copies real game data; set STRATA_PREPARE_ROOT to an isolated directory"]
    fn prepare_vanilla_then_import_installed_fabric() -> Result<()> {
        let root = PathBuf::from(
            std::env::var_os("STRATA_PREPARE_ROOT").context("Set STRATA_PREPARE_ROOT.")?,
        );
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let source = home
            .join("Library/Application Support/ModrinthApp")
            .canonicalize()?;
        ensure!(
            !root.starts_with(&source) && !source.starts_with(&root),
            "Use separate test storage."
        );
        let cache = source.join("meta");
        let job = Coordinator::default();
        let http = http()?;
        let vanilla = root.join("vanilla-smoke");
        fs::create_dir_all(&vanilla)?;
        let vanilla_profile = profile::Profile {
            version: "26.3".into(),
            fabric: None,
            world: None,
        };
        let installed =
            install::prepare(&http, &root, Some(&cache), &vanilla, &vanilla_profile, &job)?;
        let account = auth::Account {
            name: "DryRun".into(),
            id: "00000000000000000000000000000000".into(),
            token: "unused-test-value".into(),
            client_id: "unused-test-client".into(),
            xuid: "0".into(),
            expires_at: std::time::Instant::now(),
        };
        let (java, arguments) = installed.command(&account, &install::Target::Title)?;
        assert!(arguments
            .iter()
            .any(|a| a == "net.minecraft.client.main.Main"));
        assert!(arguments.iter().all(|a| !a.contains("${")));
        process::verify_java_child(Path::new(java.get_program()))?;
        eprintln!("Prepared vanilla 26.3 and validated its Java and launch arguments");
        let (profile, instance) = profile::open(&root, &source, &job)?;
        let installed = install::prepare(&http, &root, Some(&cache), &instance, &profile, &job)?;
        let world = profile
            .world
            .as_ref()
            .context("Missing imported world folder.")?;
        let (_, world_args) =
            installed.command(&account, &install::Target::World(world.clone()))?;
        assert!(world_args
            .windows(2)
            .any(|a| a[0] == "--quickPlaySingleplayer" && &a[1] == world));
        assert!(world_args
            .iter()
            .any(|a| a == "net.fabricmc.loader.impl.launch.knot.KnotClient"));
        let (_, server_args) =
            installed.command(&account, &install::Target::Server("example.net".into()))?;
        assert!(server_args
            .windows(2)
            .any(|a| a[0] == "--quickPlayMultiplayer" && a[1] == "example.net"));
        eprintln!(
            "Prepared imported Minecraft {} Fabric {:?} and validated world/server arguments",
            profile.version, profile.fabric
        );

        Ok(())
    }
}
