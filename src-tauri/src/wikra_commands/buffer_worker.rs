use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::capture_commands::active_workspace;
use crate::dto::AppError;
use crate::dto::wikra::{ChangesetItemDto, CompileSummaryDto};
use crate::settings;
use crate::storage::WorkspaceStorage;
use crate::storage::wikra::organize::ModelAccess;

enum Message {
    Wake(WorkspaceStorage),
    Stop,
}

#[derive(Default, Clone)]
struct BufferRuntimeState {
    organizing: bool,
    last_error: Option<String>,
    explicit_pending: bool,
}

type BufferStateMap = Arc<Mutex<HashMap<PathBuf, BufferRuntimeState>>>;

struct BufferWorker {
    sender: Sender<Message>,
    states: BufferStateMap,
}

pub(crate) fn init_buffer_worker(app: &AppHandle) -> std::io::Result<()> {
    let (sender, receiver) = mpsc::channel();
    let states: BufferStateMap = Arc::default();
    let worker_states = states.clone();
    let handle = app.clone();
    std::thread::Builder::new()
        .name("wikra-buffer".to_owned())
        .spawn(move || {
            run(receiver, |workspace| {
                match process_due(&handle, workspace, &worker_states) {
                    Ok(()) => true,
                    Err(err) => {
                        eprintln!("Wikra 缓冲队列处理失败（{}）", err.safe_message);
                        update_state(&worker_states, workspace, |state| {
                            state.organizing = false;
                            state.explicit_pending = false;
                            state.last_error = Some(err.safe_message.clone());
                        });
                        emit_to_active(
                            &handle,
                            workspace,
                            "wikra-buffer-updated",
                            json!({
                                "bufferSecondsLeft": 0,
                                "bufferOrganizing": false,
                                "bufferError": err.safe_message,
                            }),
                        );
                        emit_to_active(
                            &handle,
                            workspace,
                            "wikra-organize-finished",
                            json!({ "summary": err.safe_message, "error": err }),
                        );
                        false
                    }
                }
            });
        })?;
    app.manage(BufferWorker { sender, states });
    Ok(())
}

pub(crate) fn stop_buffer_worker(app: &AppHandle) {
    if let Some(worker) = app.try_state::<BufferWorker>() {
        let _ = worker.sender.send(Message::Stop);
    }
}

fn update_state<R>(
    states: &BufferStateMap,
    workspace: &WorkspaceStorage,
    action: impl FnOnce(&mut BufferRuntimeState) -> R,
) -> R {
    let mut map = states.lock().unwrap();
    action(map.entry(workspace.database_path().to_owned()).or_default())
}

fn track(app: &AppHandle, workspace: WorkspaceStorage) {
    if let Some(worker) = app.try_state::<BufferWorker>() {
        let _ = worker.sender.send(Message::Wake(workspace));
    }
}

pub(crate) fn wake_active_buffer(app: &AppHandle) {
    if let Ok(Some(workspace)) = active_workspace(app) {
        track(app, workspace);
    }
}

pub(crate) fn wake_buffer(
    app: &AppHandle,
    workspace: WorkspaceStorage,
    seconds: u32,
    explicit: bool,
) {
    let (organizing, last_error) = if let Some(worker) = app.try_state::<BufferWorker>() {
        update_state(&worker.states, &workspace, |state| {
            if explicit {
                state.explicit_pending = true;
                state.last_error = None;
            }
            (state.organizing, state.last_error.clone())
        })
    } else {
        (false, None)
    };
    emit_to_active(
        app,
        &workspace,
        "wikra-buffer-updated",
        json!({
            "bufferSecondsLeft": seconds,
            "bufferOrganizing": organizing,
            "bufferError": last_error,
        }),
    );
    track(app, workspace);
}

pub(crate) fn clear_buffer_error_if_empty(
    app: &AppHandle,
    workspace: &WorkspaceStorage,
    is_empty: bool,
) {
    if !is_empty {
        return;
    }
    if let Some(worker) = app.try_state::<BufferWorker>() {
        update_state(&worker.states, workspace, |state| {
            state.last_error = None;
            state.explicit_pending = false;
        });
    }
}

pub(crate) fn buffer_runtime_status(
    app: &AppHandle,
    workspace: &WorkspaceStorage,
) -> (bool, Option<String>) {
    let Some(worker) = app.try_state::<BufferWorker>() else {
        return (false, None);
    };
    let map = worker.states.lock().unwrap();
    map.get(workspace.database_path())
        .map_or((false, None), |state| {
            (state.organizing, state.last_error.clone())
        })
}

fn emit_to_active(
    app: &AppHandle,
    workspace: &WorkspaceStorage,
    event: &str,
    payload: serde_json::Value,
) {
    if active_workspace(app).is_ok_and(|active| {
        active.is_some_and(|active| active.database_path() == workspace.database_path())
    }) {
        let _ = app.emit_to("main", event, payload);
    }
}

fn run(receiver: Receiver<Message>, mut on_due: impl FnMut(&WorkspaceStorage) -> bool) {
    let mut schedule: HashMap<PathBuf, (WorkspaceStorage, Instant)> = HashMap::new();
    loop {
        // Consume pending wakeups before inspecting the deadline in case it just changed.
        match receiver.try_recv() {
            Ok(Message::Wake(workspace)) => {
                refresh_schedule(&mut schedule, workspace);
                continue;
            }
            Ok(Message::Stop) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => (),
        }
        let next = schedule.values().min_by_key(|(_, deadline)| *deadline);
        let message = if let Some((workspace, deadline)) = next {
            let delay = deadline.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                let workspace = workspace.clone();
                if on_due(&workspace) {
                    refresh_schedule(&mut schedule, workspace);
                } else {
                    schedule.remove(workspace.database_path());
                }
                continue;
            }
            match receiver.recv_timeout(delay) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else if let Ok(message) = receiver.recv() {
            message
        } else {
            break;
        };
        match message {
            Message::Wake(workspace) => refresh_schedule(&mut schedule, workspace),
            Message::Stop => break,
        }
    }
}

fn refresh_schedule(
    schedule: &mut HashMap<PathBuf, (WorkspaceStorage, Instant)>,
    workspace: WorkspaceStorage,
) {
    let key = workspace.database_path().to_owned();
    schedule.remove(&key);
    match workspace.with_storage(|storage| storage.next_buffer_delay()) {
        Ok(Some(delay)) => {
            if let Some(deadline) = Instant::now().checked_add(delay) {
                schedule.insert(key, (workspace, deadline));
            }
        }
        Ok(None) => (),
        Err(err) => eprintln!("Wikra 缓冲倒计时不可用（{}）", err.safe_message),
    }
}

fn process_due(
    app: &AppHandle,
    workspace: &WorkspaceStorage,
    states: &BufferStateMap,
) -> Result<(), AppError> {
    let ids = workspace.with_storage(|storage| storage.due_buffer_items())?;
    if ids.is_empty() {
        let explicit = update_state(states, workspace, |state| {
            std::mem::take(&mut state.explicit_pending)
        });
        if explicit {
            let has_paused = workspace
                .with_storage(|storage| storage.list_organize_overview())
                .is_ok_and(|ov| !ov.buffer_queue.is_empty());
            if has_paused {
                let err = AppError::invalid(
                    "wikra_organize",
                    "待整理笔记所在文件夹当前不允许发送给模型，请检查文件夹设置",
                );
                update_state(states, workspace, |state| {
                    state.last_error = Some(err.safe_message.clone());
                });
                emit_to_active(
                    app,
                    workspace,
                    "wikra-buffer-updated",
                    json!({
                        "bufferSecondsLeft": 0,
                        "bufferOrganizing": false,
                        "bufferError": err.safe_message,
                    }),
                );
                emit_to_active(
                    app,
                    workspace,
                    "wikra-organize-finished",
                    json!({ "summary": err.safe_message, "error": err, "explicit": true }),
                );
            }
        }
        return Ok(());
    }
    let explicit = update_state(states, workspace, |state| {
        state.organizing = true;
        state.last_error = None;
        std::mem::take(&mut state.explicit_pending)
    });
    emit_to_active(
        app,
        workspace,
        "wikra-buffer-updated",
        json!({
            "bufferSecondsLeft": 0,
            "bufferOrganizing": true,
            "bufferError": null,
        }),
    );
    let preferences = settings::settings_path(app).and_then(|path| settings::read(&path));
    let result = preferences
        .as_ref()
        .map_err(|_| {
            AppError::from_message(
                "SETTINGS_FAILED",
                "wikra_organize",
                true,
                "无法读取模型发送授权，请检查设置后重新整理",
            )
        })
        .and_then(|preferences| {
            compile_batch(workspace, &ids, preferences.allow_note_fulltext_to_model)
        });
    let quiet = preferences
        .as_ref()
        .is_ok_and(|preferences| preferences.quiet_organize);
    let (payload, last_error) = match result {
        Ok((changeset, summary)) => {
            let should_notify = !quiet || explicit || summary.noop;
            (
                json!({
                    "changesetId": changeset.id,
                    "compileSummary": summary,
                    "quietOrganize": quiet,
                    "explicit": explicit,
                    "summary": should_notify.then_some(changeset.summary),
                }),
                None,
            )
        }
        Err(err) => {
            workspace.with_storage(|storage| storage.pause_buffer_items(&ids))?;
            let message = err.safe_message.clone();
            (
                json!({
                    "summary": err.safe_message,
                    "error": err,
                    "quietOrganize": quiet,
                    "explicit": explicit,
                }),
                Some(message),
            )
        }
    };
    update_state(states, workspace, |state| {
        state.organizing = false;
        state.last_error = last_error.clone();
    });
    let seconds = workspace.with_storage(|storage| storage.buffer_seconds_left())?;
    emit_to_active(
        app,
        workspace,
        "wikra-buffer-updated",
        json!({
            "bufferSecondsLeft": seconds,
            "bufferOrganizing": false,
            "bufferError": last_error,
        }),
    );
    emit_to_active(app, workspace, "wikra-organize-finished", payload);
    Ok(())
}

fn compile_batch(
    workspace: &WorkspaceStorage,
    ids: &[String],
    allow_fulltext: bool,
) -> Result<(ChangesetItemDto, CompileSummaryDto), AppError> {
    if !allow_fulltext {
        return Err(AppError::invalid(
            "wikra_organize",
            "随手记全文发送已关闭，可在设置中启用后重新整理",
        ));
    }
    let (batch, model, context) = workspace.with_storage(|storage| {
        let model = ModelAccess::load(storage)?.ok_or_else(|| {
            AppError::invalid("wikra_organize", "请先在设置中配置并启用模型，再重新整理")
        })?;
        let batch = storage.prepare_buffer_batch(ids)?;
        let context = storage.prepare_compilation(&batch.sources)?;
        Ok::<_, AppError>((batch, model, context))
    })?;
    let output = model.compile(context, &batch.sources, false)?;
    workspace
        .with_storage(|storage| storage.apply_buffer_compilation(&batch, &model.alias, output))
        .map_err(AppError::from)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::path::Path;
    use std::time::Duration;

    use crate::model::ModelSettings;
    use crate::storage::Storage;
    use crate::storage::tests::TestDir;
    use crate::storage::wikra::organize::CaptureMode;
    use crate::workspace::STATE_DIR;

    use super::*;

    #[test]
    fn timer_dispatches_due_captures_in_the_original_workspace() {
        let origin = TestDir::new();
        let unrelated = TestDir::new();
        let mut storage = Storage::open(&origin.0, Path::new("raw/notes"), STATE_DIR).unwrap();
        let other = Storage::open(&unrelated.0, Path::new("raw/notes"), STATE_DIR).unwrap();
        let record = storage
            .save_record_with_buffer(
                "timer",
                "draft",
                1,
                "一秒后整理",
                Some(CaptureMode::Queue(1)),
            )
            .unwrap();
        assert!(storage.due_buffer_items().unwrap().is_empty());
        let workspace = storage.into_workspace();
        let (wake, receiver) = mpsc::channel();
        let (results, dispatched) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(receiver, |workspace| {
                let ids = workspace
                    .with_storage(|storage| storage.due_buffer_items())
                    .unwrap();
                let result = workspace.with_storage(|storage| storage.pause_buffer_items(&ids));
                results
                    .send((workspace.database_path().to_owned(), ids, result))
                    .unwrap();
                true
            })
        });
        wake.send(Message::Wake(workspace.clone()))
            .map_err(|_| ())
            .unwrap();
        wake.send(Message::Wake(other.into_workspace()))
            .map_err(|_| ())
            .unwrap();
        let result = dispatched.recv_timeout(Duration::from_secs(8));
        wake.send(Message::Stop).map_err(|_| ()).unwrap();
        worker.join().unwrap();
        let (path, ids, paused) = result.unwrap();
        paused.unwrap();
        assert_eq!(path, workspace.database_path());
        assert_eq!(ids, [record.record_id]);
    }

    #[test]
    fn disabled_note_fulltext_does_not_contact_configured_model() {
        let dir = TestDir::new();
        let mut storage = Storage::open(&dir.0, Path::new("raw/notes"), STATE_DIR).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        server.set_nonblocking(true).unwrap();
        let endpoint = format!("http://{}/v1", server.local_addr().unwrap());
        let settings = ModelSettings::new(&endpoint, "test-model", true).unwrap();
        storage.save_service_config("model", &settings, "").unwrap();
        let record = storage
            .save_record_with_buffer(
                "privacy",
                "draft",
                1,
                "正文只保留在本地",
                Some(CaptureMode::Now),
            )
            .unwrap();
        let workspace = storage.into_workspace();
        let err = compile_batch(&workspace, &[record.record_id], false)
            .err()
            .unwrap();
        assert!(err.safe_message.contains("全文发送已关闭"));
        assert_eq!(
            server.accept().err().unwrap().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn an_excluded_due_capture_is_paused_without_blocking_the_other_batch() {
        let dir = TestDir::new();
        let mut storage = Storage::open(&dir.0, Path::new("private"), STATE_DIR).unwrap();
        let denied = storage
            .save_record_with_buffer("denied", "draft", 1, "只在本地保留", Some(CaptureMode::Now))
            .unwrap();
        storage.init_standard_vault().unwrap();
        let allowed = storage
            .save_record_with_buffer("allowed", "draft", 2, "可整理", Some(CaptureMode::Now))
            .unwrap();
        let loaded = storage.loaded_vault();
        let mut config = loaded.config;
        config.exclude_dirs.push("private".into());
        storage.save_vault_config(&loaded.revision, config).unwrap();
        assert_eq!(storage.due_buffer_items().unwrap(), [allowed.record_id]);
        assert!(storage.prepare_buffer_batch(&[denied.record_id]).is_err());
    }
}
