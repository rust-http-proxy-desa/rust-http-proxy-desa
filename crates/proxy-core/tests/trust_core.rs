//! The whole core answering the certificate-trust commands, against a fake
//! system: ordering of the events, the busy flag, and a command loop that never
//! waits for the system (contracts/core-api.md).

mod common;

use std::time::Duration;

use common::{trust_proxy, FakeRunner, TestProxy};
use proxy_core::api::{Command, Event};
use proxy_core::trust::{Platform, TrustAction, TrustFailure, TrustOutcome, TrustState};

/// A trust event in a form that can be compared (`Event` itself cannot).
#[derive(Debug, PartialEq)]
enum Seen {
    State(TrustState),
    Outcome(TrustAction, TrustOutcome),
}

fn outcome(action: TrustAction, outcome: TrustOutcome) -> Seen {
    Seen::Outcome(action, outcome)
}

fn is_trust_event(event: &Event) -> bool {
    matches!(event, Event::CaTrust(_) | Event::CaTrustOutcome { .. })
}

/// The next trust event the core emits.
fn next(proxy: &TestProxy) -> Seen {
    match proxy.wait_for(is_trust_event) {
        Event::CaTrust(state) => Seen::State(state),
        Event::CaTrustOutcome { action, outcome } => Seen::Outcome(action, outcome),
        other => unreachable!("{other:?}"),
    }
}

#[test]
fn the_status_command_answers_with_the_state() {
    let proxy = trust_proxy(Platform::MacOs, FakeRunner::system(Platform::MacOs));
    proxy.handle.send(Command::CaTrustStatus).unwrap();
    let event = next(&proxy);
    assert_eq!(event, Seen::State(TrustState::NotInstalled));
}

#[test]
fn install_emits_the_outcome_before_the_state() {
    let runner = FakeRunner::system(Platform::MacOs);
    let proxy = trust_proxy(Platform::MacOs, runner.clone());
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    let first = next(&proxy);
    let second = next(&proxy);
    assert_eq!(first, outcome(TrustAction::Install, TrustOutcome::Done));
    assert_eq!(second, Seen::State(TrustState::Installed));
    assert_eq!(runner.installed_hashes().len(), 1);
}

#[test]
fn a_cancelled_install_emits_cancelled_and_the_unchanged_state() {
    let proxy = trust_proxy(
        Platform::Windows,
        FakeRunner::system(Platform::Windows).cancelling(),
    );
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Cancelled)
    );
    assert_eq!(next(&proxy), Seen::State(TrustState::NotInstalled));
}

#[test]
fn a_slow_runner_does_not_block_the_command_loop() {
    let runner = FakeRunner::system(Platform::MacOs).with_delay(Duration::from_millis(300));
    let proxy = trust_proxy(Platform::MacOs, runner);
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    proxy.handle.send(Command::ListSets).unwrap();

    // The sets come back while the install is still waiting for the system.
    let first = proxy.wait_for(|e| matches!(e, Event::SetsListed { .. }) || is_trust_event(e));
    assert!(
        matches!(first, Event::SetsListed { .. }),
        "the command loop waited for the system: {first:?}"
    );
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Done)
    );
}

#[test]
fn a_second_install_while_one_is_running_is_busy() {
    let runner = FakeRunner::system(Platform::MacOs).with_delay(Duration::from_millis(300));
    let proxy = trust_proxy(Platform::MacOs, runner);
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    proxy.handle.send(Command::InstallCaTrust).unwrap();

    assert_eq!(
        next(&proxy),
        outcome(
            TrustAction::Install,
            TrustOutcome::Failed(TrustFailure::Busy)
        )
    );
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Done)
    );
    assert_eq!(next(&proxy), Seen::State(TrustState::Installed));

    // The flag is released: a later request is accepted (and it is already done).
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Done)
    );
}

#[test]
fn status_is_answered_while_an_install_is_waiting() {
    let runner = FakeRunner::system(Platform::MacOs).with_delay(Duration::from_millis(300));
    let proxy = trust_proxy(Platform::MacOs, runner);
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    proxy.handle.send(Command::CaTrustStatus).unwrap();
    assert_eq!(
        next(&proxy),
        Seen::State(TrustState::NotInstalled),
        "the status does not wait for the install"
    );
}

#[test]
fn a_panicking_runner_releases_the_busy_flag() {
    let proxy = trust_proxy(
        Platform::MacOs,
        FakeRunner::system(Platform::MacOs).panicking_once(),
    );
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    let event = next(&proxy);
    assert!(
        matches!(
            event,
            Seen::Outcome(
                TrustAction::Install,
                TrustOutcome::Failed(TrustFailure::Refused(_))
            )
        ),
        "{event:?}"
    );

    // Still alive: it answers, and the next install is accepted.
    proxy.handle.send(Command::CaTrustStatus).unwrap();
    assert_eq!(next(&proxy), Seen::State(TrustState::NotInstalled));
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Done)
    );
}

#[test]
fn a_timed_out_runner_ends_with_a_failure_and_frees_the_busy_flag() {
    let runner = FakeRunner::system(Platform::MacOs).timing_out();
    let proxy = trust_proxy(Platform::MacOs, runner);
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(
            TrustAction::Install,
            TrustOutcome::Failed(TrustFailure::Refused(
                "timed out waiting for the system".into()
            ))
        )
    );
    assert_eq!(next(&proxy), Seen::State(TrustState::NotInstalled));

    // Not stuck in "busy": the next attempt reaches the system again.
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(
            TrustAction::Install,
            TrustOutcome::Failed(TrustFailure::Refused(
                "timed out waiting for the system".into()
            ))
        )
    );
}

#[test]
fn on_other_platforms_the_core_reports_unsupported() {
    let runner = FakeRunner::system(Platform::MacOs);
    let proxy = trust_proxy(Platform::Other, runner.clone());

    proxy.handle.send(Command::CaTrustStatus).unwrap();
    assert_eq!(next(&proxy), Seen::State(TrustState::Unsupported));

    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(
            TrustAction::Install,
            TrustOutcome::Failed(TrustFailure::Unsupported)
        )
    );
    assert!(runner.calls().is_empty(), "nothing is run on this platform");
}

#[test]
fn the_core_never_runs_a_command_without_being_asked() {
    let runner = FakeRunner::system(Platform::MacOs);
    let _proxy = trust_proxy(Platform::MacOs, runner.clone());
    std::thread::sleep(Duration::from_millis(300));
    assert!(runner.calls().is_empty(), "{:?}", runner.calls());
}

#[test]
fn remove_emits_the_outcome_before_the_state() {
    let runner = FakeRunner::system(Platform::MacOs);
    let proxy = trust_proxy(Platform::MacOs, runner.clone());
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Done)
    );
    assert_eq!(next(&proxy), Seen::State(TrustState::Installed));

    proxy.handle.send(Command::RemoveCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Remove, TrustOutcome::Done)
    );
    assert_eq!(next(&proxy), Seen::State(TrustState::NotInstalled));
    assert!(runner.installed_hashes().is_empty());
}

#[test]
fn an_install_and_a_removal_share_the_busy_flag() {
    let runner = FakeRunner::system(Platform::MacOs).with_delay(Duration::from_millis(300));
    let proxy = trust_proxy(Platform::MacOs, runner);
    proxy.handle.send(Command::InstallCaTrust).unwrap();
    proxy.handle.send(Command::RemoveCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(
            TrustAction::Remove,
            TrustOutcome::Failed(TrustFailure::Busy)
        )
    );
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Install, TrustOutcome::Done)
    );
}

#[test]
fn a_removal_never_touches_a_not_installed_certificate() {
    let runner = FakeRunner::system(Platform::MacOs);
    let proxy = trust_proxy(Platform::MacOs, runner.clone());
    proxy.handle.send(Command::RemoveCaTrust).unwrap();
    assert_eq!(
        next(&proxy),
        outcome(TrustAction::Remove, TrustOutcome::Done)
    );
    assert_eq!(next(&proxy), Seen::State(TrustState::NotInstalled));
    assert!(
        !runner
            .calls()
            .iter()
            .any(|c| c.args.iter().any(|a| a == "delete-certificate")),
        "{:?}",
        runner.calls()
    );
}
