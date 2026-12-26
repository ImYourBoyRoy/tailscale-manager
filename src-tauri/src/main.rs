// ./src-tauri/src/main.rs
/*
 * Main Binary Entrypoint for Tailscale Manager
 */

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Commands (`status`, `doctor`, `--mcp-stdio`, ...) run without a window; see cli.rs.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(code) = tailscale_manager_lib::run_cli(&args) {
        std::process::exit(code);
    }
    tailscale_manager_lib::run();
}
