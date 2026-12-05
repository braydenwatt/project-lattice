use super::{Coordinator, Phase};
use crate::hero::HeroHost;
use anyhow::{bail, ensure, Context, Result};
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect,
};
use objc2_core_graphics::{
    kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID, CGRectMakeWithDictionaryRepresentation,
    CGWindowListCopyWindowInfo, CGWindowListOption,
};
use std::os::unix::process::CommandExt;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::Manager;

pub fn run(
    app: &tauri::AppHandle,
    job: &Coordinator,
    command: Command,
    args: &[String],
    token: &str,
    log: &Path,
) -> Result<()> {
    let file = Arc::new(Mutex::new(File::create(log)?));
    let (send, events) = mpsc::channel();
    let requested = Instant::now();
    let window = app.get_webview_window("main");
    if let Some(window) = &window {
        if window.is_focused().unwrap_or(false) {
            let _ = window.set_always_on_top(true);
        }
    }
    let _window_level = WindowLevel(window.clone());
    let mut game = spawn(command, args)?;
    let pid = game.0.id();
    job.update(Phase::Initializing, "Starting Minecraft…");
    stream_log(
        game.0.stdout.take().context("Missing Minecraft stdout.")?,
        Arc::clone(&file),
        send.clone(),
        token.to_owned(),
    );
    stream_log(
        game.0.stderr.take().context("Missing Minecraft stderr.")?,
        file,
        send,
        token.to_owned(),
    );
    let mut visible = false;
    let mut ready = false;
    let mut load_failed = false;
    let mut observed_window = false;
    let mut show_requested = false;
    loop {
        if job.cancelled() {
            game.stop();
            bail!("Launch cancelled.");
        }
        for signal in events.try_iter() {
            match signal {
                Signal::World => {
                    ready = true;
                    load_failed = false;
                    show_requested = true;
                }
                Signal::WorldFailure if !ready => {
                    load_failed = true;
                    show_requested = true;
                }
                Signal::WorldPrompt => show_requested = true,
                _ => {}
            }
        }
        if let Some(status) = game.0.try_wait()? {
            if load_failed {
                bail!("Minecraft could not load the world’s datapacks. See the game log.");
            }
            ensure!(
                status.success(),
                "Minecraft exited with {status}. See the game log and crash reports."
            );
            ensure!(
                visible,
                "Minecraft exited before showing its window. See the game log."
            );
            return Ok(());
        }
        if !visible {
            if has_game_window(pid) {
                observed_window = true;
                // A real game window may already be waiting for input.
                show_requested = true;
            }
            if show_requested || requested.elapsed() >= Duration::from_secs(18) {
                visible = true;
                if let Some(window) = &window {
                    let _ = window.set_always_on_top(false);
                }
                reveal(app, pid);
                app.state::<HeroHost>().suspend(true);
                job.update(
                    Phase::Running,
                    if observed_window || show_requested {
                        "Minecraft is open. Complete any prompts in the game window."
                    } else {
                        "Minecraft is starting. Its window will appear when ready."
                    },
                );
            }
        }
        if visible && ready && job.phase() != Phase::WorldReady {
            job.update(Phase::WorldReady, "Minecraft gameplay is ready.");
        } else if visible && load_failed && job.phase() != Phase::WorldLoadFailed {
            job.update(Phase::WorldLoadFailed, "Minecraft could not load the copied world’s datapacks. The game window has the details.");
        }
        if !observed_window && has_game_window(pid) {
            observed_window = true;
        }
        if !observed_window
            && !ready
            && !load_failed
            && requested.elapsed() > Duration::from_secs(180)
        {
            game.stop();
            bail!("Minecraft started without opening a window. See the game log.");
        }
        thread::sleep(Duration::from_millis(90));
    }
}

struct WindowLevel(Option<tauri::WebviewWindow>);
impl Drop for WindowLevel {
    fn drop(&mut self) {
        if let Some(window) = &self.0 {
            let _ = window.set_always_on_top(false);
        }
    }
}

fn reveal(app: &tauri::AppHandle, pid: u32) {
    let _ = app.run_on_main_thread(move || {
        if let Some(game) =
            NSRunningApplication::runningApplicationWithProcessIdentifier(pid as i32)
        {
            let _ = game.activateWithOptions(NSApplicationActivationOptions::empty());
        }
    });
}

fn has_game_window(pid: u32) -> bool {
    let windows = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    );
    let Some(windows) = windows else {
        return false;
    };
    // The API returns an array of dictionaries, with string keys and CF values.
    let windows =
        unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(windows) };
    windows.iter().any(|window| unsafe {
        let number = |key| window.get(key)?.downcast::<CFNumber>().ok()?.as_i32();
        if number(kCGWindowOwnerPID) != Some(pid as i32) || number(kCGWindowLayer) != Some(0) {
            return false;
        }
        let Some(bounds) = window
            .get(kCGWindowBounds)
            .and_then(|value| value.downcast::<CFDictionary>().ok())
        else {
            return false;
        };
        let mut rect = CGRect::default();
        CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut rect)
            && rect.size.width >= 320.
            && rect.size.height >= 180.
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    World,
    WorldFailure,
    WorldPrompt,
}

fn signal(line: &str) -> Option<Signal> {
    if line.contains("[Server thread") && line.contains("joined the game") {
        return Some(Signal::World);
    }
    if line.contains("Failed to load level data or datapacks")
        || line.contains("Failed to load registries due to errors")
    {
        return Some(Signal::WorldFailure);
    }
    if line.contains("Building tag cache") || line.contains("Experimental Settings") {
        return Some(Signal::WorldPrompt);
    }
    None
}

fn stream_log(
    pipe: impl Read + Send + 'static,
    log: Arc<Mutex<File>>,
    events: mpsc::Sender<Signal>,
    token: String,
) {
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut line = Vec::new();
        loop {
            line.clear();
            if !reader
                .read_until(b'\n', &mut line)
                .is_ok_and(|count| count != 0)
            {
                break;
            }
            let message = String::from_utf8_lossy(&line);
            if let Some(event) = signal(&message) {
                let _ = events.send(event);
            }
            let safe = if token.is_empty() {
                message.into_owned()
            } else {
                message.replace(&token, "[redacted]")
            };
            if let Ok(mut file) = log.lock() {
                let _ = file.write_all(safe.as_bytes());
            }
        }
    });
}

struct Game(Child);

impl Game {
    fn stop(&mut self) {
        if self.0.try_wait().ok().flatten().is_some() {
            return;
        }
        let _ = Command::new("/bin/kill")
            .args(["-TERM", "--", &format!("-{}", self.0.id())])
            .output();
        for _ in 0..10 {
            if self.0.try_wait().ok().flatten().is_some() {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn(mut command: Command, args: &[String]) -> Result<Game> {
    let mut encoded = String::new();
    for arg in args {
        ensure!(
            !arg.contains(['\r', '\n', '\0']),
            "A Java argument contains an unsupported control character."
        );
        encoded.push('"');
        for c in arg.chars() {
            if c == '\\' || c == '"' {
                encoded.push('\\');
            }
            encoded.push(c);
        }
        encoded.push_str("\"\n");
    }
    // The authenticated game arguments go through an anonymous pipe, not the
    // operating system's visible argument list or a persistent argument file.
    let mut game = Game(
        command
            .arg("@/dev/fd/0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .context("Project Lattice could not start Java.")?,
    );
    game.0
        .stdin
        .take()
        .context("The Java argument pipe could not be opened.")?
        .write_all(encoded.as_bytes())
        .context("Java closed before accepting its launch arguments.")?;
    Ok(game)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_child_receives_quoted_arguments_through_stdin() {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "test \"$1\" = '@/dev/fd/0' || exit 9; cat", "child"]);
        let child = spawn(cmd, &["arg with spaces".to_owned(), "a\"b".to_owned()]).unwrap();
        // Test the real child ownership while keeping its drop guard.
        let mut child = child;
        let mut actual = String::new();
        child
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut actual)
            .unwrap();
        assert!(child.0.wait().unwrap().success());
        assert_eq!(actual, "\"arg with spaces\"\n\"a\\\"b\"\n");
    }

    #[test]
    fn tracks_nonzero_exit_and_stops_the_child() {
        let mut invalid = Command::new("/bin/sh");
        invalid.args(["-c", "cat >/dev/null; exit 23", "child"]);
        assert_eq!(
            spawn(invalid, &[]).unwrap().0.wait().unwrap().code(),
            Some(23)
        );

        let mut slow = Command::new("/bin/sh");
        slow.args(["-c", "cat >/dev/null; exec sleep 30", "child"]);
        let mut child = spawn(slow, &[]).unwrap();
        child.stop();
        assert!(child
            .0
            .try_wait()
            .unwrap()
            .is_some_and(|status| !status.success()));
    }

    #[test]
    fn does_not_claim_gameplay_at_a_world_prompt() {
        assert_eq!(
            signal("[Render thread/INFO]: Building tag cache."),
            Some(Signal::WorldPrompt)
        );
        assert_eq!(
            signal("[Server thread/INFO]: Player joined the game"),
            Some(Signal::World)
        );
        assert_eq!(
            signal("Failed to load level data or datapacks"),
            Some(Signal::WorldFailure)
        );
    }
}

#[cfg(test)]
pub(super) fn verify_java_child(java: &Path) -> Result<()> {
    let mut clean = spawn(Command::new(java), &["-version".into()])?;
    assert!(clean.0.wait()?.success());
    let mut failed = spawn(
        Command::new(java),
        &["-XX:StrataDeliberateInvalidFlag".into()],
    )?;
    assert!(!failed.0.wait()?.success());
    Ok(())
}
