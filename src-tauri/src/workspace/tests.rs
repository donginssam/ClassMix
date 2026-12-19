//! Tauri 런타임 없이 실제 작업 파일과 세션을 검증한다.
use super::editing::*;
use super::lifecycle::*;
use super::security::*;
use super::snapshot::*;
use super::transfer::*;
use super::*;
use crate::changes::ChangeSet;
use crate::paths::StagedFile;
use crate::{board, db, roster};

fn session_of(state: &AppState) -> u64 {
    state.lock_file().unwrap().as_ref().unwrap().session_id
}

/// 샘플을 가져와 암호를 건 작업 파일을 연 상태(잠김)
fn locked_state() -> (tempfile::TempDir, PathBuf, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("잠김.mix");
    let mut conn = db::create_new(&path, "t").unwrap();
    crate::test_support::import_sample(&mut conn);
    let (salt, cipher) = crypto::prepare_new_key(TEST_PASSWORD).unwrap();
    crypto::enable(&mut conn, &salt, &cipher).unwrap();
    drop(conn);
    let (conn, _) = db::open_existing(&path).unwrap();
    let state = AppState::default();
    *state.file.lock().unwrap() = Some(WorkFile::new(path.clone(), conn, false).unwrap());
    (dir, path, state)
}

const TEST_PASSWORD: &str = "교무실-비밀번호-2026";

fn unlocked_state() -> (tempfile::TempDir, PathBuf, AppState) {
    let (dir, path, state) = locked_state();
    state
        .with_file_even_locked(|wf| {
            let header = crypto::header(&wf.conn)?.unwrap();
            wf.cipher = Some(crypto::unlock(&header, TEST_PASSWORD)?);
            Ok(())
        })
        .unwrap();
    (dir, path, state)
}

/// (경로, 세션, 잠김 여부, 학생 수)
fn open_file_summary(state: &AppState) -> (PathBuf, u64, bool, i64) {
    state
        .with_file_even_locked(|wf| {
            let info = workspace_info(wf)?;
            Ok((
                wf.path.clone(),
                wf.session_id,
                wf.locked(),
                info.student_count,
            ))
        })
        .unwrap()
}

mod editing;
mod files;
mod security;
mod snapshot;
mod transfer;
