//! File watching with a 30 second idle debounce and one build at a time.
//!
//! Changes are collected while the tree is busy; a build starts only after the
//! tree has been quiet for the debounce window. Changes that arrive during a
//! build are coalesced into exactly one follow-up build. A build is promoted
//! to `current` only after the new preview survived its startup grace period;
//! a build or start failure keeps the previously running preview alive (or
//! restarts it) and leaves the saved preview state on the last good pair.

use std::path::PathBuf;
use std::process::Child;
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

/// A preview process started by this session together with the executable it
/// was started from, so a failed rebuild can fall back to the old build.
struct Running {
    child: Child,
    exe: PathBuf,
}

/// Directories whose changes trigger a rebuild.
const WATCHED: [&str; 3] = ["src", "tests", "xtask/src"];

pub fn watch(context: &Context, settings: WatchSettings) -> Result<(), String> {
    // One driver per checkout: a second `dev`/`watch`/`run` must not race on
    // the preview state or restart another session's process.
    let _session = paths::dev_lock(context)?.ok_or_else(|| {
        "another dev/watch/run session is active; watch refused".to_string()
    })?;

    let (sender, receiver) = channel();
    let mut watcher = notify::recommended_watcher(move |event| {
        if let Ok(event) = event {
            if is_relevant_event(&event) {
                let _ = sender.send(event);
            }
        }
    })
    .map_err(|error| format!("watcher: {error}"))?;
    for directory in WATCHED {
        let path = context.root.join(directory);
        if path.is_dir() {
            watcher
                .watch(&path, RecursiveMode::Recursive)
                .map_err(|error| format!("watch {}: {error}", path.display()))?;
        }
    }

    let mut state = preview::State::load(context);
    let debounce = Duration::from_secs(settings.debounce_secs);
    println!(
        "xtask: watching {}; rebuilding after {}s of quiet",
        WATCHED.join(", "),
        settings.debounce_secs
    );

    // Build once up front so a fresh checkout starts from a working preview.
    let mut running = rebuild(context, &mut state, &settings, None);

    loop {
        // Absorb everything until the tree has been quiet for `debounce`.
        // Events that queued up during the previous build arrive here
        // immediately and collapse into a single follow-up build.
        let absorbed = match next_batch(&receiver, debounce) {
            Some(count) => count,
            None => return Ok(()),
        };
        let started = Instant::now();
        println!("xtask: {absorbed} change event(s) after quiet; rebuilding");
        // `rebuild` always returns the preview to keep running: the new one,
        // the untouched old one, or the old build restarted from disk.
        running = rebuild(context, &mut state, &settings, running.take());
        println!(
            "xtask: rebuild finished in {:?}; waiting for changes",
            started.elapsed()
        );
    }
}

/// Events that mean source content changed. Read/open/close access events are
/// ignored so an editor scanning the tree does not postpone or trigger builds.
fn is_relevant_event(event: &notify::Event) -> bool {
    match event.kind {
        notify::EventKind::Access(_) => false,
        notify::EventKind::Other => false,
        _ => true,
    }
}

/// Block for the next change event, then keep absorbing events until the
/// channel has been quiet for `debounce`. Returns the number of events in the
/// batch, or `None` when every sender has gone away.
fn next_batch(receiver: &Receiver<notify::Event>, debounce: Duration) -> Option<usize> {
    receiver.recv().ok()?;
    let mut absorbed = 1;
    loop {
        match receiver.recv_timeout(debounce) {
            Ok(_) => absorbed += 1,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Some(absorbed),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Some(absorbed),
        }
    }
}

/// Rebuild and restart the preview. Never returns `Err`: a failed build,
/// publish, start or state save always leaves the previous preview in charge.
fn rebuild(
    context: &Context,
    state: &mut preview::State,
    settings: &WatchSettings,
    running: Option<Running>,
) -> Option<Running> {
    if let Err(error) = crate::build::build(context) {
        println!("xtask: build failed, keeping the current preview: {error}");
        return running;
    }
    let exe = match preview::publish(context, state) {
        Ok(exe) => exe,
        Err(error) => {
            println!("xtask: publish failed, keeping the current preview: {error}");
            return running;
        }
    };
    if !settings.start_preview {
        // `watch` does not start the app, so a published build is promoted as
        // soon as the state file records it.
        match preview::commit_pending(state, |candidate| preview::save(context, candidate)) {
            Ok(()) => {
                println!(
                    "xtask: published {} without starting it",
                    state.current.as_deref().unwrap_or("?")
                );
            }
            Err(error) => {
                println!("xtask: could not record the published preview: {error}");
            }
        }
        return running;
    }

    let old = running;
    let old_exe = old.as_ref().map(|item| item.exe.clone());
    // Stop the old preview only after the new build is published.
    if let Some(mut item) = old {
        if !paths::child_exited(&mut item.child) {
            let _ = item.child.kill();
            let _ = item.child.wait();
        }
    }

    let mut child = match preview::start(&exe, settings.data_root.as_deref(), &settings.app_args) {
        Ok(child) => child,
        Err(error) => {
            println!("xtask: start failed, rolling back: {error}");
            preview::discard_pending(state);
            return restart_previous(context, settings, old_exe);
        }
    };
    if let Err(error) = preview::await_startup(&mut child, preview::STARTUP_GRACE) {
        println!("xtask: start failed, rolling back: {error}");
        let _ = child.kill();
        let _ = child.wait();
        preview::discard_pending(state);
        return restart_previous(context, settings, old_exe);
    }
    match preview::commit_pending(state, |candidate| preview::save(context, candidate)) {
        Ok(()) => {
            println!(
                "xtask: preview {} is now current",
                state.current.as_deref().unwrap_or("?")
            );
            Some(Running { child, exe })
        }
        Err(error) => {
            println!("xtask: could not record the new preview, rolling back: {error}");
            let _ = child.kill();
            let _ = child.wait();
            restart_previous(context, settings, old_exe)
        }
    }
}

/// Bring the previously running preview back after a failed rebuild so a
/// broken build never leaves the developer without a working window. The
/// saved state still points at that build as `current`.
fn restart_previous(
    context: &Context,
    settings: &WatchSettings,
    old_exe: Option<PathBuf>,
) -> Option<Running> {
    let exe = old_exe.or_else(|| {
        preview::State::load(context)
            .current
            .map(|name| context.preview_dir().join(name))
    })?;
    if !exe.is_file() {
        println!(
            "xtask: previous preview {} is no longer on disk; not restarting it",
            exe.display()
        );
        return None;
    }
    match preview::start(&exe, settings.data_root.as_deref(), &settings.app_args) {
        Ok(child) => {
            println!("xtask: restarted the previous preview {}", exe.display());
            Some(Running { child, exe })
        }
        Err(error) => {
            println!("xtask: could not restart the previous preview: {error}");
            None
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, EventKind, ModifyKind, RemoveKind};
    use std::sync::mpsc::Sender;

    fn event(kind: EventKind) -> notify::Event {
        notify::Event::new(kind).add_path(PathBuf::from("src/lib.rs"))
    }

    #[test]
    fn access_events_do_not_trigger_rebuilds() {
        assert!(!is_relevant_event(&event(EventKind::Access(AccessKind::Any))));
        assert!(!is_relevant_event(&event(EventKind::Access(AccessKind::Read))));
        assert!(!is_relevant_event(&event(EventKind::Access(AccessKind::Open(
            notify::event::AccessMode::Read
        )))));
        assert!(!is_relevant_event(&event(EventKind::Other)));
    }

    #[test]
    fn content_events_trigger_rebuilds() {
        for kind in [
            EventKind::Any,
            EventKind::Create(CreateKind::Any),
            EventKind::Modify(ModifyKind::Any),
            EventKind::Remove(RemoveKind::Any),
        ] {
            assert!(is_relevant_event(&event(kind)), "{kind:?}");
        }
    }

    /// A burst of saves spaced closer than the debounce window stays one batch.
    #[test]
    fn consecutive_saves_collapse_into_one_batch() {
        let (sender, receiver) = channel();
        let debounce = Duration::from_millis(120);
        let started = Instant::now();
        std::thread::spawn(move || {
            for _ in 0..4 {
                let _ = sender.send(event(EventKind::Modify(ModifyKind::Any)));
                std::thread::sleep(Duration::from_millis(30));
            }
            // Keep the sender alive past the quiet window so only the
            // debounce timer can end the batch.
            std::thread::sleep(Duration::from_millis(400));
        });
        let absorbed = next_batch(&receiver, debounce).expect("batch");
        let elapsed = started.elapsed();
        assert_eq!(absorbed, 4, "all saves in the burst belong to one batch");
        // The last save lands ~90ms after the start; the batch can only end
        // one debounce window after it, and well before the sender finishes.
        assert!(
            elapsed >= Duration::from_millis(120),
            "batch must wait for quiet after the last save, took {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(450),
            "batch must not wait for the sender to finish, took {elapsed:?}"
        );
    }

    /// A save that arrives during a build is not lost and does not start more
    /// than one follow-up: everything queued collapses into one batch.
    #[test]
    fn saves_during_a_build_become_exactly_one_follow_up() {
        let (sender, receiver) = channel();
        // Simulated build: changes land while the loop is busy rebuilding.
        for _ in 0..5 {
            sender.send(event(EventKind::Modify(ModifyKind::Any))).unwrap();
        }
        let first = next_batch(&receiver, Duration::from_millis(40)).expect("follow-up batch");
        assert_eq!(first, 5, "the queued saves collapse into one follow-up build");
    }

    /// Nothing queued means the debounce timer alone decides; a save after the
    /// check belongs to the next batch, never fused into this one.
    #[test]
    fn a_late_save_starts_a_new_batch() {
        let (sender, receiver) = channel();
        let debounce = Duration::from_millis(50);
        sender.send(event(EventKind::Create(CreateKind::Any))).unwrap();
        let first = next_batch(&receiver, debounce).expect("first batch");
        assert_eq!(first, 1);
        sender.send(event(EventKind::Create(CreateKind::Any))).unwrap();
        let second = next_batch(&receiver, debounce).expect("second batch");
        assert_eq!(second, 1);
    }

    #[test]
    fn a_closed_channel_ends_the_watch_loop() {
        let (sender, receiver) = channel::<notify::Event>();
        drop(sender);
        assert_eq!(next_batch(&receiver, Duration::from_millis(10)), None);
    }

    #[test]
    fn a_single_save_waits_for_the_full_debounce_window() {
        let (sender, receiver): (Sender<notify::Event>, Receiver<notify::Event>) = channel();
        let debounce = Duration::from_millis(120);
        sender.send(event(EventKind::Modify(ModifyKind::Any))).unwrap();
        let started = Instant::now();
        let absorbed = next_batch(&receiver, debounce).expect("batch");
        assert_eq!(absorbed, 1);
        assert!(started.elapsed() >= debounce, "a build must never start before quiet");
    }
}