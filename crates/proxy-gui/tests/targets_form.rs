//! Logic of the target form (specs/002-upstream-targets, user story 3).

use proxy_core::api::Command;
use proxy_core::targets::Target;
use proxy_gui::targets_form::TargetForm;

fn saved(command: Command) -> (Option<String>, Target) {
    match command {
        Command::SaveTarget {
            original_prefix,
            target,
        } => (original_prefix, target),
        other => panic!("expected SaveTarget, got {other:?}"),
    }
}

#[test]
fn a_new_form_starts_with_the_root_prefix_and_verification_on() {
    let form = TargetForm::default();
    assert_eq!(form.prefix, "/");
    assert_eq!(form.address, "");
    assert!(form.verify_tls);
    assert_eq!(form.editing, None);
}

#[test]
fn the_command_trims_the_text_and_adds_a_new_target() {
    let form = TargetForm {
        prefix: "  /api  ".into(),
        address: "  https://api.ejemplo.com  ".into(),
        ..TargetForm::default()
    };
    let (original, target) = saved(form.to_command());
    assert_eq!(original, None);
    assert_eq!(target.prefix, "/api");
    assert_eq!(target.address, "https://api.ejemplo.com");
    assert!(target.verify_tls);
}

#[test]
fn an_empty_prefix_means_the_root() {
    let form = TargetForm {
        prefix: "   ".into(),
        address: "https://x.example".into(),
        ..TargetForm::default()
    };
    let (_, target) = saved(form.to_command());
    assert_eq!(target.prefix, "/");
}

#[test]
fn loading_a_target_switches_to_editing_and_remembers_the_original_prefix() {
    let mut form = TargetForm::default();
    form.load(&Target {
        prefix: "/auth".into(),
        address: "https://auth.example/v2".into(),
        verify_tls: false,
    });
    assert_eq!(form.editing.as_deref(), Some("/auth"));
    assert_eq!(form.prefix, "/auth");
    assert_eq!(form.address, "https://auth.example/v2");
    assert!(!form.verify_tls);

    // The user changes the prefix: the command still names the original one.
    form.prefix = "/login".into();
    let (original, target) = saved(form.to_command());
    assert_eq!(original.as_deref(), Some("/auth"));
    assert_eq!(target.prefix, "/login");
    assert!(!target.verify_tls);
}

#[test]
fn the_certificate_option_only_applies_to_https_addresses() {
    let mut form = TargetForm::default();
    assert!(!form.verify_applies(), "empty address");
    form.address = "http://localhost:3000".into();
    assert!(!form.verify_applies());
    form.address = "https://localhost:5001".into();
    assert!(form.verify_applies());
    form.address = "  HTTPS://Host  ".into();
    assert!(form.verify_applies(), "case and spaces do not matter");
    form.address = "ftp://host".into();
    assert!(!form.verify_applies());
}

#[test]
fn an_http_address_never_asks_to_skip_the_check() {
    let form = TargetForm {
        address: "http://localhost:3000".into(),
        verify_tls: false,
        ..TargetForm::default()
    };
    let (_, target) = saved(form.to_command());
    assert!(target.verify_tls, "plain http has nothing to verify");
}

#[test]
fn clearing_goes_back_to_adding_a_new_target() {
    let mut form = TargetForm::default();
    form.load(&Target {
        prefix: "/x".into(),
        address: "https://x.example".into(),
        verify_tls: false,
    });
    form.clear();
    assert_eq!(form.editing, None);
    assert_eq!(form.prefix, "/");
    assert_eq!(form.address, "");
    assert!(form.verify_tls);
    let (original, _) = saved(form.to_command());
    assert_eq!(original, None);
}
