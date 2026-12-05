// ./src-tauri/src/main.rs
/*
 * Main Binary Entrypoint for Tailscale Manager
 */

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `tailscale-manager --mcp-stdio`: headless MCP server on stdin/stdout for clients that spawn it.
    // (A Windows release build is a GUI-subsystem program with no console, so use the HTTP endpoint there.)
    if std::env::args().any(|a| a == "--mcp-stdio") {
        if let Err(e) = tailscale_manager_lib::run_mcp_stdio() {
            eprintln!("MCP stdio server stopped: {e}");
            std::process::exit(1);
        }
        return;
    }
    tailscale_manager_lib::run();
}
