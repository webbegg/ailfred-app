use super::*;

const ALL: [Status; 6] = [Status::Enabled, Status::NotRegistered, Status::RequiresApproval, Status::NotFound, Status::Unknown, Status::Unsupported];

#[test]
fn it_registers_when_never_registered_or_not_found_but_not_when_turned_off() {
    assert!(Status::NotRegistered.never_registered());
    assert!(Status::NotFound.never_registered(), "what a fresh bundle id reports");
    assert!(!Status::RequiresApproval.never_registered(), "the user turned it off");
    assert!(!Status::Enabled.never_registered());
    assert!(!Status::Unknown.never_registered(), "an unknown status is left alone");
    assert!(!Status::Unsupported.never_registered());
}

#[test]
fn only_enabled_opens_at_login() {
    for status in ALL {
        assert_eq!(status.is_on(), status == Status::Enabled, "{status:?}");
    }
}

#[test]
fn every_status_reads_differently_in_a_log() {
    let mut seen: Vec<&str> = ALL.iter().map(|s| s.describe()).collect();
    assert!(seen.iter().all(|d| !d.is_empty()));
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), ALL.len());
}

#[cfg(target_os = "macos")]
#[test]
fn the_service_managers_statuses_map_one_to_one() {
    use objc2_service_management::SMAppServiceStatus as S;
    assert_eq!(Status::from_service(S::Enabled), Status::Enabled);
    assert_eq!(Status::from_service(S::NotRegistered), Status::NotRegistered);
    assert_eq!(Status::from_service(S::RequiresApproval), Status::RequiresApproval);
    assert_eq!(Status::from_service(S::NotFound), Status::NotFound);
    assert_eq!(Status::from_service(S(99)), Status::Unknown, "a status a later macOS adds");
}

#[cfg(not(target_os = "macos"))]
#[test]
fn elsewhere_launch_at_login_is_unsupported_and_says_so() {
    assert_eq!(status(), Status::Unsupported);
    assert!(matches!(register_if_needed(), Registration::Left(Status::Unsupported)));
    let change = set(true);
    assert_eq!(change.now, Status::Unsupported);
    assert!(change.error.is_some());
}
