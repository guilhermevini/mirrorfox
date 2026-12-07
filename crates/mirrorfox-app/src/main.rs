mod engine;
mod hub;
mod icons;
mod log;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mirrorfox_core::protocol::Browser;
use tao::event::Event;
use tao::event_loop::{ControlFlow, EventLoopBuilder};
#[cfg(target_os = "macos")]
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use engine::Status;
use icons::{Look, SPIN_FRAMES};
use log::log;

/// One frame of the spinning fox; a full spin takes SPIN_FRAMES * FRAME.
const FRAME: Duration = Duration::from_millis(90);

enum UserEvent {
    Menu(MenuEvent),
    Status(Status),
}

fn status_text(s: &Status) -> String {
    match s {
        Status::Waiting(missing) => {
            let names: Vec<&str> = missing
                .iter()
                .map(|b| if *b == Browser::Chrome { "Chrome" } else { "Firefox" })
                .collect();
            format!("Waiting for {}", names.join(" and "))
        }
        Status::Syncing => "Syncing…".into(),
        Status::InSync { changes: 0 } => format!("In sync · checked at {}", log::hhmm()),
        Status::InSync { changes: 1 } => format!("In sync · 1 change at {}", log::hhmm()),
        Status::InSync { changes } => format!("In sync · {changes} changes at {}", log::hhmm()),
        Status::NeedsConfirm { removals } => format!("First sync will delete {removals} Firefox-only bookmarks"),
        Status::Error(e) => format!("Error: {e}"),
    }
}

fn look_for(s: &Status) -> Look {
    match s {
        Status::Waiting(_) => Look::Faded,
        Status::Syncing => Look::Spin(0),
        Status::InSync { .. } => Look::Normal,
        Status::NeedsConfirm { .. } => Look::Badge,
        Status::Error(_) => Look::Alert,
    }
}

fn icon(look: Look) -> Icon {
    Icon::from_rgba(icons::render(look, icons::SIZE), icons::SIZE, icons::SIZE).expect("valid icon")
}

fn set_look(tray: &Option<TrayIcon>, look: Look) {
    if let Some(t) = tray {
        let _ = t.set_icon_templated(Some(icon(look)));
    }
}

fn support_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/Mirrorfox")
}

/// The syncing animation. It always finishes a full turn before showing the
/// next state, so even a sync that takes a few milliseconds is visible.
struct Spinner {
    frame: usize,
    next_tick: Instant,
    /// State to show once the current turn completes.
    then: Option<Status>,
}

fn main() {
    log::trim();
    log!("Mirrorfox {} starting", env!("CARGO_PKG_VERSION"));
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    event_loop.set_activation_policy(ActivationPolicy::Accessory); // menu bar only, no Dock icon

    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e| {
        let _ = proxy.send_event(UserEvent::Menu(e));
    })));

    let proxy = event_loop.create_proxy();
    let hub = hub::Hub::new(
        support_dir().join("state.json"),
        Box::new(move |s| {
            let _ = proxy.send_event(UserEvent::Status(s));
        }),
    );
    match hub.listen(&mirrorfox_host::socket_path()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // Exit successfully so launchd doesn't keep relaunching a duplicate.
            log!("already running, exiting");
            std::process::exit(0);
        }
        Err(e) => {
            log!("cannot listen on {}: {e}", mirrorfox_host::socket_path().display());
            std::process::exit(1);
        }
    }

    let status_item = MenuItem::new("Waiting for Chrome and Firefox", false, None);
    let sync_item = MenuItem::new("Sync now", true, None);
    let confirm_item = MenuItem::new("Confirm first sync", false, None);
    let log_item = MenuItem::new("Show log", true, None);
    let quit_item = MenuItem::new("Quit Mirrorfox", true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &status_item,
        &PredefinedMenuItem::separator(),
        &sync_item,
        &confirm_item,
        &PredefinedMenuItem::separator(),
        &log_item,
        &quit_item,
    ])
    .expect("menu");

    let mut tray: Option<TrayIcon> = None;
    let mut spinner: Option<Spinner> = None;

    // Shows a state: icon, menu text, tooltip, confirm button.
    let (status_handle, confirm_handle) = (status_item.clone(), confirm_item.clone());
    let show = move |tray: &Option<TrayIcon>, s: &Status| {
        let text = status_text(s);
        status_handle.set_text(&text);
        confirm_handle.set_enabled(matches!(s, Status::NeedsConfirm { .. }));
        set_look(tray, look_for(s));
        if let Some(t) = tray {
            let _ = t.set_tooltip(Some(format!("Mirrorfox: {text}")));
        }
    };

    event_loop.run(move |event, _, control_flow| {
        match event {
            Event::NewEvents(tao::event::StartCause::Init) => {
                // Create the icon once the loop is running (see tray-icon issue #90).
                tray = Some(
                    TrayIconBuilder::new()
                        .with_menu(Box::new(menu.clone()))
                        .with_icon_templated(icon(Look::Faded))
                        .with_tooltip("Mirrorfox: Waiting for Chrome and Firefox")
                        .with_autosave_name("dev.mirrorfox.tray")
                        .build()
                        .expect("tray icon"),
                );
                #[cfg(target_os = "macos")]
                if let Some(rl) = objc2_core_foundation::CFRunLoop::main() {
                    rl.wake_up();
                }
            }
            Event::UserEvent(UserEvent::Status(s)) => match (&mut spinner, s) {
                (Some(sp), Status::Syncing) => sp.then = None, // still syncing: keep turning
                (None, s @ Status::Syncing) => {
                    show(&tray, &s);
                    spinner = Some(Spinner {
                        frame: 0,
                        next_tick: Instant::now() + FRAME,
                        then: None,
                    });
                }
                (Some(sp), s) => sp.then = Some(s), // shown when the turn completes
                (None, s) => show(&tray, &s),
            },
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == quit_item.id() {
                    log!("quit from menu");
                    tray.take();
                    // Exit code 0 tells launchd (KeepAlive.SuccessfulExit = false) not to restart us.
                    std::process::exit(0);
                } else if e.id == sync_item.id() {
                    hub.dispatch(engine::Event::SyncNow);
                } else if e.id == confirm_item.id() {
                    hub.dispatch(engine::Event::Confirm);
                } else if e.id == log_item.id() {
                    let _ = std::process::Command::new("open")
                        .arg("-a")
                        .arg("Console")
                        .arg(log::path())
                        .spawn();
                }
            }
            _ => {}
        }

        // Advance the animation when its tick is due.
        if let Some(sp) = &mut spinner {
            if Instant::now() >= sp.next_tick {
                sp.frame += 1;
                sp.next_tick += FRAME;
                if sp.frame % SPIN_FRAMES == 0 && sp.then.is_some() {
                    let s = sp.then.take().unwrap();
                    spinner = None;
                    show(&tray, &s);
                } else {
                    set_look(&tray, Look::Spin(sp.frame % SPIN_FRAMES));
                }
            }
        }
        *control_flow = match &spinner {
            Some(sp) => ControlFlow::WaitUntil(sp.next_tick),
            None => ControlFlow::Wait,
        };
    })
}
