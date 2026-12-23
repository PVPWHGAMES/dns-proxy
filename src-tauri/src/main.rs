// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--dns-watchdog")) {
        std::process::exit(dns_proxy_lib::run_dns_watchdog());
    }
    dns_proxy_lib::run()
}
