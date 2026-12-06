//! Desktop notifications (Linux dbus, Windows toast, macOS notification
//! center). Failures are logged, never fatal — the password is always saved
//! to the password file regardless.

use std::path::Path;

pub fn notify_found(password: &str, password_file: &Path) {
    let body = format!(
        "Password found: {password}\nSaved to {}",
        password_file.display()
    );
    show("Wallet Recovery — password found!", &body);
}

pub fn notify_exhausted() {
    show(
        "Wallet Recovery — search space exhausted",
        "The password was not found within the configured charset and length range.",
    );
}

fn show(summary: &str, body: &str) {
    let result = notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .timeout(notify_rust::Timeout::Milliseconds(10_000))
        .show();
    if let Err(e) = result {
        // Very common on headless servers: fine, just mention it once.
        crate::ui::warn(&format!("desktop notification unavailable: {e}"));
    }
}
