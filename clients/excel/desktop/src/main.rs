#![windows_subsystem = "windows"]

mod dialogs;
mod engine;
mod entry;
mod job;
mod protocol;
mod session;
mod storage;
#[cfg(test)]
mod tests;
mod ui;
mod web;

use std::io;
use xlfix_bridge::{PIPE_ARG, Request};

use ui::{FAILED, HELP, PICK, THEME, client_rect, post, with_ui};

fn request() -> io::Result<Request> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => Ok(Request::External),
        [arg] if arg == PIPE_ARG => Request::read(io::stdin().lock()),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

fn main() {
    if !request().is_ok_and(|req| ui::run(req).is_ok()) {
        dialogs::error(
            std::ptr::null_mut(),
            "无法启动修复窗口，请检查本地安装和启动参数。",
        );
    }
}
