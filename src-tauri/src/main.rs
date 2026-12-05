#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod hero;

#[cfg(target_os = "macos")]
mod launch;

fn main() {
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder
        .setup(|app| {
            use tauri::Manager;
            app.manage(launch::Coordinator::default());
            hero::HeroHost::install(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            hero::hero_frame,
            hero::hero_review,
            launch::launch_start,
            launch::launch_status,
            launch::launch_cancel,
            launch::launch_open_sign_in
        ]);

    builder
        .run(tauri::generate_context!())
        .expect("could not start Project Lattice");
}
