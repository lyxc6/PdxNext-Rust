//! File watching with a 30 second idle debounce and one build at a time.
//!
//! Changes are collected while the tree is busy; a build starts only after the
//! tree has been quiet for the debounce window. Changes that arrive during a
//! build are coalesced into exactly one follow-up build.

use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};

use crate::paths::{self, Context};
use crate::preview;

pub struct WatchSettings {
    pub debounce_secs: u64,
    pub start_preview: bool,
    pub data_root: Option<String>,
    pub app_args: Vec<String>,
}

pub fn watch(context: &Context, settings: WatchSettings) -> Result<(), String> {
    let (sender, receiver) = channel();
    let mut watcher = notify::recommended_watcher(move |event| {
        if let Ok(event) = event {
            let _ = sender.send(event);
        }
    })
    .map_err(|error| format!("watcher: {error}"))?;
    for directory in ["src", "tests", "xtask/src"] {
        let path = context.root.join(directory);
        if path.is_dir() {
            watcher
                .watch(&path, RecursiveMode::Recursive)
                .map_err(|error| format!("watch {}: {error}", path.display()))?;
        }
    }

    let mut state = preview::State::load(context);
    let mut current_process: Option<std::process::Child> = None;
    let debounce = Duration::from_secs(settings.debounce_secs);
    println!(
        "xtask: watching src, tests and xtask/src; rebuilding after {debounce_secs}s of quiet"
    );

    // Build once up front so a fresh checkout starts from a working preview.
    if let Some(child) =
        rebuild(context, &mut state, &settings, current_process.take())?
    {
        current_process = Some(child);
    }
    loop {
        match receiver.recv() {
            Ok(_event) => {}
            Err(_) => return Ok(()),
        }
        wait_quiet(&receiver, debounce);
        let started = Instant::now();
        if let Some(child) = rebuild(context, &mut state, &settings, current_process.take())? {
            current_process = Some(child);
        }
        println!("xtask: rebuild finished in {:?}; waiting for changes", started.elapsed());
    }
}

/// Drain events until the tree has been quiet for `debounce`.
fn wait_quiet(receiver: &Receiver<notify::Event>, debounce: Duration) {
    loop {
        match receiver.recv_timeout(debounce) {
            Ok(_) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn rebuild(
    context: &Context,
    state: &mut preview::State,
    settings: &WatchSettings,
    running: Option<std::process::Child>,
) -> Result<Option<std::process::Child>, String> {
    if let Err(error) = crate::build::build(context) {
        println!("xtask: build failed, keeping the current preview: {error}");
        return Ok(running);
    }
    let exe = match preview::publish(context, state) {
        Ok(exe) => exe,
        Err(error) => {
            println!("xtask: publish failed, keeping the current preview: {error}");
            return Ok(running);
        }
    };
    if !settings.start_preview {
        preview::State::save(context, state);
        return Ok(running);
    }
    // Stop the old preview only after the new build is published, then start
    // the new one. A failed start rolls the pointer back to the last good build.
    let mut running = running;
    if let Some(child) = running.as_mut() {
        if paths::child_exited(child) {
            running = None;
        } else {
            let _ = child.kill();
            let _ = child.wait();
            running = None;
        }
    }
    match preview::start(&exe, settings.data_root.as_deref(), &settings.app_args) {
        Ok(child) => {
            preview::confirm(state);
            preview::State::save(context, state);
            Ok(Some(child))
        }
        Err(error) => {
            println!("xtask: start failed, rolling back: {error}");
            let _ = preview::rollback(state);
            preview::State::save(context, state);
            Ok(running)
        }
    }
}

#[allow(dead_code)]
fn _uses_paths(_context: &Context) {
    let _ = paths::repo_root();
}