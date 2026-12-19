//! 세션에 속한 보드 변경과 실행 취소 이력을 관리한다.
use super::AppState;
use crate::board::{self, NewRule};
use crate::changes::{self, ChangeSet};
use crate::error::AppResult;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_CHANGE_REVISION: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeReceipt {
    session_id: u64,
    revision: u64,
}

pub(crate) fn apply_board_change(
    state: &AppState,
    session_id: u64,
    change: &ChangeSet,
) -> AppResult<Option<ChangeReceipt>> {
    // 변경 묶음이 바꾸는 학생 값은 모두 배치 조회에 포함된다.
    state.with_writable_file(session_id, |wf| {
        let Some(target) = changes::apply_change(&mut wf.conn, codec!(wf), change)? else {
            return Ok(None);
        };
        let revision = NEXT_CHANGE_REVISION.fetch_add(1, Ordering::Relaxed);
        wf.last_change = Some((revision, target));
        Ok(Some(ChangeReceipt {
            session_id,
            revision,
        }))
    })
}

pub(crate) fn undo_board_change(
    state: &AppState,
    session_id: u64,
    expected: Option<ChangeReceipt>,
) -> AppResult<Option<String>> {
    state.with_writable_file(session_id, |wf| {
        let label = if let Some(expected) = expected {
            let Some((revision, target)) = wf.last_change else {
                return Ok(None);
            };
            if expected.session_id != wf.session_id || expected.revision != revision {
                return Ok(None);
            }
            changes::undo_if_latest(&mut wf.conn, codec!(wf), target)?
        } else {
            changes::undo(&mut wf.conn, codec!(wf))?
        };
        wf.last_change = None;
        Ok(label)
    })
}

pub(crate) fn redo_board_change(state: &AppState, session_id: u64) -> AppResult<Option<String>> {
    state.with_writable_file(session_id, |wf| {
        let label = changes::redo(&mut wf.conn, codec!(wf))?;
        wf.last_change = None;
        Ok(label)
    })
}

pub(crate) fn set_memo(
    state: &AppState,
    session_id: u64,
    student_id: i64,
    memo: Option<String>,
) -> AppResult<()> {
    state.with_writable(session_id, |wf| {
        board::set_memo(&wf.conn, codec!(wf), student_id, memo)
    })
}

pub(crate) fn create_rule(state: &AppState, session_id: u64, rule: NewRule) -> AppResult<i64> {
    state.with_writable(session_id, |wf| {
        board::create_rule(&mut wf.conn, codec!(wf), &rule)
    })
}

pub(crate) fn update_rule(
    state: &AppState,
    session_id: u64,
    id: i64,
    enabled: bool,
    reason: Option<String>,
) -> AppResult<()> {
    state.with_writable(session_id, |wf| {
        board::update_rule(&wf.conn, codec!(wf), id, enabled, reason)
    })
}

pub(crate) fn delete_rule(state: &AppState, session_id: u64, id: i64) -> AppResult<()> {
    state.with_writable(session_id, |wf| board::delete_rule(&wf.conn, id))
}

pub(crate) fn resolve_twin_candidates(
    state: &AppState,
    session_id: u64,
    register: Vec<Vec<i64>>,
    dismiss: Vec<Vec<i64>>,
) -> AppResult<()> {
    state.with_writable(session_id, |wf| {
        board::resolve_twin_candidates(&mut wf.conn, codec!(wf), &register, &dismiss)
    })
}
