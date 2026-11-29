//! Launch at login (`rune-login`: `SMAppService.mainApp`, macOS 13+), with Ailfred's log lines.
//! Registered at each start when the status says it never was, so turning it off in System
//! Settings > General > Login Items stands, while a moved or reinstalled bundle that lost its
//! registration gets it back.

use rune_login::Registration;

/// Registers Ailfred as a login item if it never was. Blocking (a call to the service manager):
/// run it off the UI thread, and only from the installed bundle.
pub fn register_if_needed() {
    match rune_login::register_if_needed() {
        Registration::Left(status) => eprintln!("Ailfred login item: {}", status.describe()),
        Registration::Registered(now) => eprintln!("Ailfred login item: registered, now {}", now.describe()),
        Registration::Failed(e) => eprintln!("Ailfred login item: registering failed: {e}"),
    }
}

/// Whether Ailfred opens at login now.
pub fn enabled() -> bool {
    rune_login::status().is_on()
}

/// Turns launch at login on or off (the menu's checkmark). Returns the state after the change.
pub fn set(on: bool) -> bool {
    let change = rune_login::set(on);
    if let Some(e) = &change.error {
        eprintln!("Ailfred login item: turning it {} failed: {e}", if on { "on" } else { "off" });
    }
    eprintln!("Ailfred login item: {}", change.now.describe());
    change.now.is_on()
}
