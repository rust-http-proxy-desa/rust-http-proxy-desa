//! Execution of the commands sent by a client.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::api::{Command, Event, ResponseSummary, WarningKind};
use crate::endpoints::Endpoint;
use crate::engine::{self, Shared};
use crate::error::CoreError;
use crate::key::RequestKey;
use crate::location::{self, Plan};
use crate::mock::{self, MockEndpoint, MockError, MockId};
use crate::resend;
use crate::simulation::{Simulation, SimulationError, TargetRef};
use crate::store::{Kind, StoredResponse};
use crate::targets::{Target, TargetError};
use crate::trust::{self, Platform, Runner, TrustAction, TrustFailure, TrustOutcome, TrustState};

fn fail(shared: &Shared, what: &str, error: &CoreError) {
    shared
        .emitter
        .warn(WarningKind::CommandFailed, format!("{what}: {error}"));
}

fn parse_key(shared: &Shared, key: &str) -> Option<RequestKey> {
    let parsed = RequestKey::parse(key);
    if parsed.is_none() {
        shared.emitter.warn(
            WarningKind::CommandFailed,
            format!("`{key}` is not a valid key"),
        );
    }
    parsed
}

fn emit_sets(shared: &Shared) {
    match shared.store.list_sets() {
        Ok(sets) => shared.emitter.emit(Event::SetsListed {
            sets,
            active: shared.store.active_set(),
        }),
        Err(e) => fail(shared, "list sets", &e),
    }
}

fn summarize(
    shared: &Shared,
    set: &str,
    key: &RequestKey,
) -> Result<Option<ResponseSummary>, CoreError> {
    let recorded = shared.store.read(set, Kind::Recorded, key)?;
    let edited = shared.store.read(set, Kind::Edited, key)?;
    let shown: Option<&StoredResponse> = recorded.as_ref().or(edited.as_ref());
    Ok(shown.map(|entry| ResponseSummary {
        key: entry.key.clone(),
        method: entry.request.method.clone(),
        url: entry.request.url.clone(),
        status: entry.response.status,
        has_override: edited.is_some(),
        url_warning: entry.url_warning,
        recorded_at: recorded.as_ref().and_then(|r| r.recorded_at.clone()),
        refresh_failure: recorded.as_ref().and_then(|r| r.refresh_failure.clone()),
    }))
}

fn emit_responses(shared: &Shared) {
    let set = shared.store.active_set();
    let keys = match shared.store.keys(&set) {
        Ok(keys) => keys,
        Err(e) => return fail(shared, "list responses", &e),
    };
    let mut list = Vec::new();
    let (total, mut edited, mut unreadable) = (keys.len(), 0, 0);
    for key in keys {
        if shared.store.has_edit(&set, &key) {
            edited += 1;
        }
        match summarize(shared, &set, &key) {
            Ok(Some(summary)) => list.push(summary),
            Ok(None) => {}
            Err(e) => {
                unreadable += 1;
                shared
                    .emitter
                    .warn(WarningKind::CorruptEntry, e.to_string());
            }
        }
    }
    shared.emitter.emit(Event::ResponsesListed(list));
    shared.emitter.emit(Event::StoreCounted {
        set,
        total,
        edited,
        unreadable,
    });
}

fn emit_detail(shared: &Shared, key: &RequestKey) {
    let set = shared.store.active_set();
    let read = |kind| match shared.store.read(&set, kind, key) {
        Ok(entry) => entry.map(Box::new),
        Err(e) => {
            shared
                .emitter
                .warn(WarningKind::CorruptEntry, e.to_string());
            None
        }
    };
    shared.emitter.emit(Event::ResponseDetail {
        key: key.to_string(),
        recorded: read(Kind::Recorded),
        edited: read(Kind::Edited),
    });
}

fn reject(shared: &Shared, key: &str, reason: String) {
    shared.emitter.emit(Event::OverrideRejected {
        key: key.to_string(),
        reason,
    });
}

/// Validates and stores an edit; on any problem the previous edit is kept.
fn save_override(shared: &Shared, key: &str, response: StoredResponse) {
    let Some(parsed) = RequestKey::parse(key) else {
        return reject(shared, key, "the key is not valid".to_string());
    };
    if response.key != key {
        return reject(
            shared,
            key,
            "the response belongs to a different key".to_string(),
        );
    }
    let mut edit = response;
    edit.recorded_at = None;
    // The mark is about the recording, which the editor may have copied.
    edit.refresh_failure = None;
    edit.edited_at = Some(engine::now());
    if let Err(e) = edit.validate() {
        return reject(shared, key, e.to_string());
    }
    let set = shared.store.active_set();
    match shared.store.write(&set, Kind::Edited, &edit) {
        Ok(()) => {
            emit_responses(shared);
            emit_detail(shared, &parsed);
        }
        Err(e) => reject(shared, key, e.to_string()),
    }
}

/// Emits the marked endpoints of the active set. An unreadable file is
/// reported and shown as empty, the same way the proxy treats it.
fn emit_endpoints(shared: &Shared) {
    let set = shared.store.active_set();
    let endpoints = shared.store.read_endpoints(&set).unwrap_or_else(|e| {
        endpoints_failed(shared, &e);
        Vec::new()
    });
    shared
        .emitter
        .emit(Event::EndpointsListed { set, endpoints });
}

fn endpoints_failed(shared: &Shared, error: &CoreError) {
    let kind = match error {
        CoreError::Corrupt { .. } => WarningKind::CorruptEndpoints,
        _ => WarningKind::CommandFailed,
    };
    shared.emitter.warn(kind, error.to_string());
}

/// Rewrites the marks of the active set and lists them.
fn change_endpoints(shared: &Shared, change: impl FnOnce(&mut Vec<Endpoint>)) {
    let set = shared.store.active_set();
    let written = shared.store.read_endpoints(&set).and_then(|mut list| {
        change(&mut list);
        shared.store.write_endpoints(&set, &list)
    });
    match written {
        Ok(()) => emit_endpoints(shared),
        Err(e) => endpoints_failed(shared, &e),
    }
}

fn set_endpoint(shared: &Shared, endpoint: &Endpoint, marked: bool) {
    let Some(endpoint) = endpoint.normalized() else {
        shared
            .emitter
            .warn(WarningKind::CommandFailed, "invalid endpoint".to_string());
        return;
    };
    change_endpoints(shared, |list| {
        list.retain(|other| *other != endpoint);
        if marked {
            list.push(endpoint);
        }
    });
}

fn mock_failed(shared: &Shared, error: &CoreError) {
    let kind = match error {
        CoreError::Corrupt { .. } => WarningKind::CorruptMockEndpoints,
        _ => WarningKind::CommandFailed,
    };
    shared.emitter.warn(kind, error.to_string());
}

/// Emits the simulated endpoints of the active set. An unreadable file is
/// reported and shown as empty, the same way the server treats it.
fn emit_mock_endpoints(shared: &Shared) {
    let set = shared.store.active_set();
    let endpoints = shared.store.read_mock_endpoints(&set).unwrap_or_else(|e| {
        mock_failed(shared, &e);
        Vec::new()
    });
    shared
        .emitter
        .emit(Event::MockEndpointsListed { set, endpoints });
}

/// Applies a change to the endpoints of the active set; `change` answers why
/// it is refused. Returns whether it was written.
fn change_mock_endpoints(
    shared: &Shared,
    id: MockId,
    change: impl FnOnce(&mut Vec<MockEndpoint>) -> Result<(), MockError>,
) -> bool {
    let set = shared.store.active_set();
    let mut list = match shared.store.read_mock_endpoints(&set) {
        Ok(list) => list,
        Err(e) => {
            mock_failed(shared, &e);
            return false;
        }
    };
    if let Err(error) = change(&mut list) {
        shared
            .emitter
            .emit(Event::MockEndpointRejected { id, error });
        return false;
    }
    match shared.store.write_mock_endpoints(&set, &list) {
        Ok(()) => true,
        Err(e) => {
            mock_failed(shared, &e);
            false
        }
    }
}

fn save_mock_endpoint(shared: &Shared, original: Option<MockId>, endpoint: MockEndpoint) {
    let id = original.clone().unwrap_or_else(|| endpoint.id());
    let endpoint = match endpoint.normalized() {
        Ok(endpoint) => endpoint,
        Err(error) => {
            return shared
                .emitter
                .emit(Event::MockEndpointRejected { id, error })
        }
    };
    let new = endpoint.clone();
    let written = change_mock_endpoints(shared, id, |list| {
        if let Some(original) = &original {
            let at = list
                .iter()
                .position(|e| mock::same_id(&e.id(), original))
                .ok_or(MockError::NotFound)?;
            list.remove(at);
        }
        if list.iter().any(|e| mock::same_id(&e.id(), &new.id())) {
            return Err(MockError::Duplicated);
        }
        list.push(new);
        Ok(())
    });
    if written {
        shared.emitter.emit(Event::MockEndpointSaved { endpoint });
        emit_mock_endpoints(shared);
    }
}

fn delete_mock_endpoint(shared: &Shared, id: MockId) {
    let gone = id.clone();
    let written = change_mock_endpoints(shared, id, |list| {
        let at = list
            .iter()
            .position(|e| mock::same_id(&e.id(), &gone))
            .ok_or(MockError::NotFound)?;
        list.remove(at);
        Ok(())
    });
    if written {
        emit_mock_endpoints(shared);
    }
}

/// Emits the targets of the active set. An unreadable file is reported and
/// shown as an empty list, the same way the proxy treats it.
fn emit_targets(shared: &Shared) {
    let set = shared.store.active_set();
    let targets = shared.store.read_targets(&set).unwrap_or_else(|e| {
        shared
            .emitter
            .warn(WarningKind::CorruptTargets, e.to_string());
        Vec::new()
    });
    let existing: Vec<String> = targets.iter().map(|t| t.prefix.clone()).collect();
    shared.emitter.emit(Event::TargetsListed {
        set: set.clone(),
        targets,
    });
    emit_simulations(shared, set, &existing);
}

/// The simulations of the targets that exist: one whose target was removed by
/// hand does nothing, so it is not listed.
fn emit_simulations(shared: &Shared, set: String, existing: &[String]) {
    let mut simulations = shared.simulations.list(&set);
    simulations.retain(|(prefix, _)| existing.contains(prefix));
    shared
        .emitter
        .emit(Event::SimulationsListed { set, simulations });
}

fn set_simulation(shared: &Shared, prefix: &str, simulation: Simulation) {
    let set = shared.store.active_set();
    let reject = |error| {
        shared.emitter.emit(Event::SimulationRejected {
            prefix: prefix.to_string(),
            error,
        });
    };
    if let Err(error) = simulation.validate() {
        return reject(error);
    }
    let Some(list) = current_targets(shared, "simulate", &set) else {
        return;
    };
    if !list.iter().any(|t| t.prefix == prefix) {
        return reject(SimulationError::TargetNotFound(prefix.to_string()));
    }
    shared
        .simulations
        .set(TargetRef::new(set.clone(), prefix), simulation);
    let existing: Vec<String> = list.into_iter().map(|t| t.prefix).collect();
    emit_simulations(shared, set, &existing);
}

fn reject_target(shared: &Shared, prefix: &str, error: TargetError) {
    shared.emitter.emit(Event::TargetRejected {
        prefix: prefix.to_string(),
        error,
    });
}

/// Writes `list` to the active set and, if it worked, lets the simulations
/// follow and answers with the new list. A damaged file is never overwritten:
/// the user's hand edits are not ours to discard.
fn store_targets(
    shared: &Shared,
    what: &str,
    set: &str,
    list: &[Target],
    typed: &str,
    follow: impl FnOnce(),
) {
    match shared.store.write_targets(set, list) {
        Ok(()) => {
            follow();
            emit_targets(shared);
        }
        Err(CoreError::Target(error)) => reject_target(shared, typed, error),
        Err(e) => fail(shared, what, &e),
    }
}

/// Reads the targets before changing them; `None` after reporting why not.
fn current_targets(shared: &Shared, what: &str, set: &str) -> Option<Vec<Target>> {
    match shared.store.read_targets(set) {
        Ok(list) => Some(list),
        Err(e) => {
            fail(shared, what, &e);
            None
        }
    }
}

fn save_target(shared: &Shared, original_prefix: Option<String>, target: Target) {
    let typed = target.prefix.clone();
    let own_port = shared.listen_port.load(Ordering::Relaxed);
    let normalized = match target.normalize(Some(own_port)) {
        Ok(normalized) => normalized,
        Err(error) => return reject_target(shared, &typed, error),
    };
    let set = shared.store.active_set();
    let Some(list) = current_targets(shared, "save target", &set) else {
        return;
    };
    if let Some(original) = &original_prefix {
        if !list.iter().any(|t| &t.prefix == original) {
            return reject_target(shared, &typed, TargetError::NotFound(original.clone()));
        }
    }
    let mut next: Vec<Target> = list
        .into_iter()
        .filter(|t| Some(&t.prefix) != original_prefix.as_ref())
        .collect();
    if next.iter().any(|t| t.prefix == normalized.prefix) {
        return reject_target(
            shared,
            &typed,
            TargetError::PrefixDuplicated(normalized.prefix),
        );
    }
    let new = TargetRef::new(set.clone(), normalized.prefix.clone());
    next.push(normalized);
    store_targets(shared, "save target", &set, &next, &typed, || {
        match original_prefix {
            Some(original) if original != new.prefix => shared
                .simulations
                .move_target(&TargetRef::new(set.clone(), original), new),
            Some(_) => {}
            // A new target starts clean, whatever a removed one had.
            None => shared.simulations.remove_target(&new),
        }
    });
}

fn delete_target(shared: &Shared, prefix: &str) {
    let set = shared.store.active_set();
    let Some(list) = current_targets(shared, "delete target", &set) else {
        return;
    };
    if !list.iter().any(|t| t.prefix == prefix) {
        return reject_target(shared, prefix, TargetError::NotFound(prefix.to_string()));
    }
    let next: Vec<Target> = list.into_iter().filter(|t| t.prefix != prefix).collect();
    store_targets(shared, "delete target", &set, &next, prefix, || {
        shared
            .simulations
            .remove_target(&TargetRef::new(set.clone(), prefix));
    });
}

/// Whether the two paths name the same folder.
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn emit_data_dir(shared: &Shared) {
    let path = shared.store.root();
    let is_default = same_dir(&path, &shared.default_data_dir);
    let unavailable = shared
        .unavailable_data_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    shared.emitter.emit(Event::DataDir {
        path,
        is_default,
        unavailable,
    });
}

/// Remembers `dir` as the data folder; the default one needs no memory.
fn remember(shared: &Shared, dir: &Path) -> Result<(), CoreError> {
    let chosen = (!same_dir(dir, &shared.default_data_dir)).then_some(dir);
    location::save_preference(&shared.config_dir, chosen)?;
    *shared
        .unavailable_data_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

fn change_data_dir(shared: &Shared, path: PathBuf, confirmed: Plan) {
    let refuse = |reason: String| {
        shared.emitter.emit(Event::DataDirRefused { reason });
    };
    // Look again: what was confirmed must be what happens.
    let current = shared.store.root();
    let plan = location::inspect(&path, &current, &shared.config_dir);
    if plan != confirmed {
        return refuse("la carpeta cambió desde que se revisó; vuelve a elegirla".to_string());
    }
    let result = match plan {
        Plan::Refused(_) => return refuse("esa carpeta no se puede usar".to_string()),
        Plan::Same => remember(shared, &current).map(|()| emit_data_dir(shared)),
        Plan::Copy | Plan::UseExisting => shared
            .store
            .switch_root(
                |current| {
                    if plan == Plan::Copy {
                        location::copy_data(current, &path)?;
                    }
                    Ok::<_, CoreError>(path.clone())
                },
                |new| remember(shared, new),
            )
            .map(|()| {
                if plan == Plan::UseExisting {
                    shared.simulations.clear();
                }
                shared.emitter.emit(Event::DataDirChanged);
                emit_endpoints(shared);
                emit_mock_endpoints(shared);
                emit_data_dir(shared);
                emit_sets(shared);
                emit_responses(shared);
                emit_targets(shared);
            }),
    };
    if let Err(e) = result {
        refuse(e.to_string());
    }
}

/// Runs one command. `Shutdown` is handled by the caller.
pub(crate) fn handle_command(shared: &Arc<Shared>, command: Command) {
    match command {
        Command::SetMode(mode) => {
            shared.set_mode(mode);
            shared.emitter.emit(Event::ModeChanged(mode));
        }
        Command::ListSets => emit_sets(shared),
        Command::CreateSet(name) => match shared.store.create_set(&name) {
            Ok(()) => emit_sets(shared),
            Err(e) => fail(shared, "create set", &e),
        },
        Command::SelectSet(name) => match shared.store.set_active(&name) {
            Ok(()) => emit_sets(shared),
            Err(e) => fail(shared, "select set", &e),
        },
        Command::RenameSet { from, to } => match shared.store.rename_set(&from, &to) {
            Ok(()) => {
                shared.simulations.rename_set(&from, &to);
                emit_sets(shared);
            }
            Err(e) => fail(shared, "rename set", &e),
        },
        Command::DeleteSet(name) => match shared.store.delete_set(&name) {
            Ok(()) => {
                shared.simulations.remove_set(&name);
                emit_sets(shared);
            }
            Err(e) => fail(shared, "delete set", &e),
        },
        Command::ListResponses => emit_responses(shared),
        Command::GetResponse(key) => {
            if let Some(key) = parse_key(shared, &key) {
                emit_detail(shared, &key);
            }
        }
        Command::GetExchange(id) => shared.emitter.emit(Event::ExchangeDetail {
            id,
            exchange: shared.inspector.get(id).map(Box::new),
        }),
        Command::DeleteResponse(key) => {
            let Some(key) = parse_key(shared, &key) else {
                return;
            };
            let set = shared.store.active_set();
            let result = shared
                .store
                .delete(&set, Kind::Recorded, &key)
                .and_then(|_| shared.store.delete(&set, Kind::Edited, &key));
            match result {
                Ok(_) => emit_responses(shared),
                Err(e) => fail(shared, "delete response", &e),
            }
        }
        Command::ClearResponses { set } => match shared.store.clear_responses(&set) {
            Ok(report) => {
                shared.emitter.emit(Event::ResponsesCleared { set, report });
                emit_responses(shared);
            }
            Err(e) => fail(shared, "clear responses", &e),
        },
        Command::SaveOverride { key, response } => save_override(shared, &key, *response),
        Command::DiscardOverride(key) => {
            let Some(parsed) = parse_key(shared, &key) else {
                return;
            };
            let set = shared.store.active_set();
            match shared.store.delete(&set, Kind::Edited, &parsed) {
                Ok(_) => {
                    emit_responses(shared);
                    emit_detail(shared, &parsed);
                }
                Err(e) => fail(shared, "discard edit", &e),
            }
        }
        Command::ExportCa { path } => match shared.ca.export(&path) {
            Ok(()) => shared.emitter.emit(Event::CaExported { path }),
            Err(e) => fail(shared, "export certificate", &e),
        },
        Command::CaTrustStatus => trust_status(shared),
        Command::InstallCaTrust => trust_action(shared, TrustAction::Install, trust::install),
        Command::RemoveCaTrust => trust_action(shared, TrustAction::Remove, trust::remove),
        Command::Resend(request) => resend::start(shared, *request),
        Command::ListTargets => emit_targets(shared),
        Command::ListEndpoints => emit_endpoints(shared),
        Command::SetEndpoint { endpoint, marked } => set_endpoint(shared, &endpoint, marked),
        Command::ClearEndpoints => change_endpoints(shared, Vec::clear),
        Command::ListMockEndpoints => emit_mock_endpoints(shared),
        Command::SaveMockEndpoint { original, endpoint } => {
            save_mock_endpoint(shared, original, endpoint);
        }
        Command::DeleteMockEndpoint(id) => delete_mock_endpoint(shared, id),
        // Owned by the command loop, which holds both listeners.
        Command::GetMockServer
        | Command::SetMockPort(_)
        | Command::StartMock { .. }
        | Command::StopMock
        | Command::StartProxy { .. } => {}
        Command::SaveTarget {
            original_prefix,
            target,
        } => save_target(shared, original_prefix, target),
        Command::DeleteTarget(prefix) => delete_target(shared, &prefix),
        Command::SetSimulation { prefix, simulation } => {
            set_simulation(shared, &prefix, simulation);
        }
        Command::ClearSimulations => {
            shared.simulations.clear();
            let set = shared.store.active_set();
            shared.emitter.emit(Event::SimulationsListed {
                set,
                simulations: Vec::new(),
            });
        }
        Command::ClearTraffic => {
            shared.inspector.clear();
            shared.emitter.emit(Event::TrafficCleared);
        }
        Command::GetDataDir => emit_data_dir(shared),
        Command::InspectDataDir { path } => {
            let plan = location::inspect(&path, &shared.store.root(), &shared.config_dir);
            shared.emitter.emit(Event::DataDirPlan { path, plan });
        }
        Command::ChangeDataDir { path, plan } => change_data_dir(shared, path, plan),
        Command::Shutdown => {}
    }
}

/// Frees the "an install or removal is running" flag when dropped, even if the
/// work panicked.
struct BusyGuard(Arc<Shared>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.trust_busy.store(false, Ordering::Release);
    }
}

/// Asks the system whether the local CA is trusted. It only reads, so it does
/// not use the busy flag, and it never makes the command loop wait.
fn trust_status(shared: &Arc<Shared>) {
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        let work = Arc::clone(&shared);
        let state = tokio::task::spawn_blocking(move || {
            trust::status(
                work.trust_platform,
                work.ca.cert_path(),
                &*work.trust_runner,
            )
        })
        .await
        .unwrap_or_else(|_| TrustState::Unknown("the check stopped unexpectedly".into()));
        shared.emitter.emit(Event::CaTrust(state));
    });
}

/// Installs or removes the trust in the background, one operation at a time.
/// The system may wait for the user for a long time, so the command loop only
/// starts the work and goes back to its commands. The outcome is announced
/// first and the state checked afterwards second.
fn trust_action(
    shared: &Arc<Shared>,
    action: TrustAction,
    run: fn(Platform, &Path, &dyn Runner) -> TrustOutcome,
) {
    if shared
        .trust_busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        shared.emitter.emit(Event::CaTrustOutcome {
            action,
            outcome: TrustOutcome::Failed(TrustFailure::Busy),
        });
        return;
    }
    let guard = BusyGuard(Arc::clone(shared));
    let shared = Arc::clone(shared);
    tokio::spawn(async move {
        let work = Arc::clone(&shared);
        let done = tokio::task::spawn_blocking(move || {
            let (platform, cert, runner) = (
                work.trust_platform,
                work.ca.cert_path(),
                &*work.trust_runner,
            );
            let outcome = run(platform, cert, runner);
            (outcome, trust::status(platform, cert, runner))
        })
        .await;
        // Free the flag before telling anyone, so whoever hears the result can
        // ask for another operation right away.
        drop(guard);
        match done {
            Ok((outcome, state)) => {
                shared
                    .emitter
                    .emit(Event::CaTrustOutcome { action, outcome });
                shared.emitter.emit(Event::CaTrust(state));
            }
            Err(_) => shared.emitter.emit(Event::CaTrustOutcome {
                action,
                outcome: TrustOutcome::Failed(TrustFailure::Refused(
                    "the operation stopped unexpectedly".into(),
                )),
            }),
        }
    });
}
