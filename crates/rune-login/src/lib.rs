//! Launch at login for a Rune app: on macOS, `SMAppService.mainApp` (macOS 13+), the app bundle
//! itself as the login item; elsewhere [`Status::Unsupported`] for now.
//!
//! Every call talks to the service manager and blocks: run it off the UI thread, and only from
//! the installed bundle (a binary outside one has no bundle to register). Each opens its own
//! autorelease pool, so a plain background thread is fine.
//!
//! [`register_if_needed`] is what an app runs at each start: it registers only when the status
//! says it never was ([`Status::never_registered`]), so turning it off in System Settings >
//! General > Login Items stands, while a moved or reinstalled bundle that lost its registration
//! gets it back.

/// Whether the app opens at login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// It opens at login.
    Enabled,
    /// It was never registered, or was unregistered.
    NotRegistered,
    /// Registered, but off until the user allows it in System Settings (where turning it off
    /// leaves it, too).
    RequiresApproval,
    /// The service manager doesn't know the app: what a fresh bundle id reports as often as
    /// `NotRegistered`.
    NotFound,
    /// A status this crate doesn't know (a later macOS's).
    Unknown,
    /// Launch at login isn't available on this system.
    Unsupported,
}

impl Status {
    /// Whether this means it was never registered, so registering doesn't override a choice the
    /// user made: `NotRegistered` or `NotFound`, never `RequiresApproval` (turned off by them).
    pub fn never_registered(self) -> bool {
        matches!(self, Status::NotRegistered | Status::NotFound)
    }

    /// Whether the app opens at login now (a menu's checkmark).
    pub fn is_on(self) -> bool {
        self == Status::Enabled
    }

    /// For a log line.
    pub fn describe(self) -> &'static str {
        match self {
            Status::Enabled => "enabled",
            Status::NotRegistered => "not registered",
            Status::RequiresApproval => "off (needs approval in System Settings)",
            Status::NotFound => "not found",
            Status::Unknown => "unknown",
            Status::Unsupported => "not supported on this system",
        }
    }

    /// The service manager's raw status (macOS only, so this ties to `objc2-service-management`
    /// 0.3); a value this crate doesn't know is [`Status::Unknown`].
    #[cfg(target_os = "macos")]
    pub fn from_service(status: objc2_service_management::SMAppServiceStatus) -> Status {
        use objc2_service_management::SMAppServiceStatus as S;
        match status {
            S::Enabled => Status::Enabled,
            S::NotRegistered => Status::NotRegistered,
            S::RequiresApproval => Status::RequiresApproval,
            S::NotFound => Status::NotFound,
            _ => Status::Unknown,
        }
    }
}

/// What [`register_if_needed`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registration {
    /// Left as it was: registered before, or turned off by the user.
    Left(Status),
    /// It was never registered and now is; the status after.
    Registered(Status),
    /// It was never registered, and registering failed.
    Failed(String),
}

/// What [`set`] left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The status after the change (also after a failed one).
    pub now: Status,
    /// Why the change failed, if it did.
    pub error: Option<String>,
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{Change, Registration, Status};
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_service_management::SMAppService;

    fn main_app() -> Retained<SMAppService> {
        // SAFETY: SMAppService is an XPC client, not bound to the main thread.
        unsafe { SMAppService::mainAppService() }
    }

    fn status_of(service: &SMAppService) -> Status {
        // SAFETY: as above.
        Status::from_service(unsafe { service.status() })
    }

    pub fn status() -> Status {
        autoreleasepool(|_| status_of(&main_app()))
    }

    pub fn register_if_needed() -> Registration {
        autoreleasepool(|_| {
            let service = main_app();
            let before = status_of(&service);
            if !before.never_registered() {
                return Registration::Left(before);
            }
            // SAFETY: as above.
            match unsafe { service.registerAndReturnError() } {
                Ok(()) => Registration::Registered(status_of(&service)),
                Err(e) => Registration::Failed(format!("{e:?}")),
            }
        })
    }

    pub fn set(on: bool) -> Change {
        autoreleasepool(|_| {
            let service = main_app();
            // SAFETY: as above.
            let result = if on { unsafe { service.registerAndReturnError() } } else { unsafe { service.unregisterAndReturnError() } };
            Change { now: status_of(&service), error: result.err().map(|e| format!("{e:?}")) }
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{Change, Registration, Status};

    pub fn status() -> Status {
        Status::Unsupported
    }

    pub fn register_if_needed() -> Registration {
        Registration::Left(Status::Unsupported)
    }

    pub fn set(_on: bool) -> Change {
        Change { now: Status::Unsupported, error: Some("launch at login isn't supported on this system yet".into()) }
    }
}

/// Whether the app opens at login now. Blocking.
pub fn status() -> Status {
    platform::status()
}

/// Registers the app as a login item if it never was. Blocking.
pub fn register_if_needed() -> Registration {
    platform::register_if_needed()
}

/// Turns launch at login on or off. Blocking.
pub fn set(on: bool) -> Change {
    platform::set(on)
}

#[cfg(test)]
mod tests;
