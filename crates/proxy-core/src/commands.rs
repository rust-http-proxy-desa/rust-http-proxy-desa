//! Execution of the commands sent by a client.

use crate::api::{Command, Event, ResponseSummary, WarningKind};
use crate::engine::{self, Shared};
use crate::error::CoreError;
use crate::key::RequestKey;
use crate::store::{Kind, StoredResponse};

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
    }))
}

fn emit_responses(shared: &Shared) {
    let set = shared.store.active_set();
    let keys = match shared.store.keys(&set) {
        Ok(keys) => keys,
        Err(e) => return fail(shared, "list responses", &e),
    };
    let mut list = Vec::new();
    for key in keys {
        match summarize(shared, &set, &key) {
            Ok(Some(summary)) => list.push(summary),
            Ok(None) => {}
            Err(e) => shared
                .emitter
                .warn(WarningKind::CorruptEntry, e.to_string()),
        }
    }
    shared.emitter.emit(Event::ResponsesListed(list));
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

/// Runs one command. `Shutdown` is handled by the caller.
pub(crate) fn handle_command(shared: &Shared, command: Command) {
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
            Ok(()) => emit_sets(shared),
            Err(e) => fail(shared, "rename set", &e),
        },
        Command::DeleteSet(name) => match shared.store.delete_set(&name) {
            Ok(()) => emit_sets(shared),
            Err(e) => fail(shared, "delete set", &e),
        },
        Command::ListResponses => emit_responses(shared),
        Command::GetResponse(key) => {
            if let Some(key) = parse_key(shared, &key) {
                emit_detail(shared, &key);
            }
        }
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
        Command::Shutdown => {}
    }
}
