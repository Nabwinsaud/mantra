mod action;
mod app;
mod database;
mod event;
mod plan;
mod results;
mod schema_viewer;
mod sql;
mod storage;
mod terminal;
mod theme;
mod ui;
mod update;

use std::{env, io};

use anyhow::Result;
use app::App;
use crossterm::event::{Event as CrosstermEvent, EventStream, MouseButton, MouseEventKind};
use event::map_key;
use futures_util::StreamExt;

#[tokio::main]
async fn main() -> Result<()> {
    if env::args().nth(1).as_deref() == Some("update") {
        return self_update().await;
    }
    if env::args()
        .skip(1)
        .any(|argument| handle_info_flag(Some(&argument)))
    {
        return Ok(());
    }
    init_tracing();
    let arguments = env::args().skip(1).collect::<Vec<_>>();
    let read_only = arguments.iter().any(|argument| argument == "--read-only");
    let connection_url = arguments
        .iter()
        .find(|argument| !argument.starts_with("--"))
        .cloned()
        .or_else(database::connection::connection_string_from_env);
    // Without the kitty keyboard protocol (macOS Terminal.app, default iTerm2, many tmux
    // setups) Ctrl-Enter arrives as a plain Enter, so point people at the F-keys instead.
    let modern_keyboard = crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    let mut terminal = terminal::TerminalGuard::new(io::stdout())?;
    let (database, mut database_events) = database::DatabaseService::spawn();
    let storage = storage::Storage::open()?;
    let mut app = App::with_storage(database, storage);
    app.read_only = read_only;
    let mut rendered_mode = None;

    let connecting = connection_url.is_some();
    if let Some(url) = connection_url {
        app.connect(url).await;
    }
    app.start(connecting);
    if !modern_keyboard {
        app.status_message =
            Some("This terminal cannot send Ctrl-Enter: run with F5, whole buffer with F6".into());
    }

    // Look for a newer release in the background; never delays startup.
    let (update_tx, mut update_rx) = tokio::sync::mpsc::channel(1);
    if app.update_check_due() {
        tokio::spawn(async move {
            if let Some(latest) = update::latest_release().await {
                let _ = update_tx.send(latest).await;
            }
        });
    }

    let mut input = EventStream::new();
    while !app.should_quit {
        if rendered_mode != Some(app.mode) {
            terminal.set_cursor_style(app.mode == app::Mode::Insert)?;
            rendered_mode = Some(app.mode);
        }
        terminal.draw(|frame| ui::draw(frame, &app))?;

        tokio::select! {
            maybe_event = input.next() => {
                match maybe_event {
                    Some(Ok(CrosstermEvent::Key(key))) => {
                        let overlay_active = app.overlay_active();
                        if let Some(action) = map_key(
                            key,
                            &mut app.key_sequence,
                            app.mode,
                            app.focus,
                            app.help_visible,
                            overlay_active,
                            app.keymap,
                        ) {
                            app.update(action).await;
                        }
                    }
                    Some(Ok(CrosstermEvent::Paste(text))) => {
                        app.update(action::Action::Paste(text)).await;
                    }
                    Some(Ok(CrosstermEvent::Resize(_, _))) => {}
                    Some(Ok(CrosstermEvent::Mouse(mouse)))
                        if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) =>
                    {
                        let (width, height) = crossterm::terminal::size()?;
                        let action = ui::mouse_action(mouse.column, mouse.row, width, height, &app);
                        app.update(action).await;
                    }
                    Some(Err(error)) => return Err(error.into()),
                    None => break,
                    _ => {}
                }
            }
            Some(event) = database_events.recv() => app.handle_database_event(event),
            Some(latest) = update_rx.recv() => app.found_latest_release(latest),
            // Heartbeats while connected; the countdown and attempts while reconnecting.
            _ = tokio::time::sleep(app.next_wake().unwrap_or(std::time::Duration::from_secs(3600))),
                if app.next_wake().is_some() => {
                app.tick().await;
            }
        }
    }

    Ok(())
}

/// `mantra update`: upgrades this copy with the tool that installed it.
async fn self_update() -> Result<()> {
    println!("Mantra {} · checking for a newer release…", update::CURRENT);
    let Some(latest) = update::latest_release().await else {
        anyhow::bail!("could not reach GitHub to check for a newer release");
    };
    if !update::newer(&latest, update::CURRENT) {
        println!("Mantra {} is the latest release.", update::CURRENT);
        return Ok(());
    }
    let command = update::upgrade_command();
    if !command.starts_with("brew") && !command.starts_with("sudo") && !command.starts_with("cargo")
    {
        println!("Mantra {latest} is available: {command}");
        return Ok(());
    }
    println!("Upgrading to {latest}: {command}");
    let status = std::process::Command::new("sh")
        .args(["-c", &command])
        .status()?;
    anyhow::ensure!(status.success(), "the upgrade failed ({status})");
    Ok(())
}

fn handle_info_flag(argument: Option<&str>) -> bool {
    match argument {
        Some("-V" | "--version") => {
            println!("mantra {}", env!("CARGO_PKG_VERSION"));
            true
        }
        Some("-h" | "--help") => {
            println!(
                "Mantra — a keyboard-first PostgreSQL terminal IDE\n\n\
                 Usage: mantra [--read-only] [CONNECTION]\n       mantra update   Upgrade to the latest release\n\n\
                 CONNECTION is a URL (postgres://user@host:5432/db?sslmode=require) or\n\
                 libpq key=value pairs. Without it, DATABASE_URL or PGHOST/PGUSER/PGDATABASE/\n\
                 PGPASSWORD/PGSSLMODE are used. Passwords may come from ~/.pgpass.\n\
                 sslmode: disable, prefer (default), require, verify-ca, verify-full.\n\n\
                 Options:\n  --read-only    Reject writes for this session (default_transaction_read_only)\n  -h, --help     Print help\n  -V, --version  Print version"
            );
            true
        }
        _ => false,
    }
}

/// Logs go to a file: anything written to stderr would be drawn over the full-screen UI.
fn init_tracing() {
    let Some(directory) = dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|directory| directory.join("mantra"))
    else {
        return;
    };
    if std::fs::create_dir_all(&directory).is_err() {
        return;
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("mantra.log"))
    else {
        return;
    };
    let filter = tracing_subscriber::EnvFilter::try_from_env("MANTRA_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_non_interactive_info_flags() {
        assert!(handle_info_flag(Some("--version")));
        assert!(handle_info_flag(Some("-h")));
        assert!(!handle_info_flag(Some("postgres://localhost/mantra")));
        assert!(!handle_info_flag(None));
    }
}
