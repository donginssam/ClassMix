//! 화면에 전달할 작업 정보와 일관된 보드 스냅샷.
use super::{AppState, WorkFile};
use crate::board::{self, BoardData};
use crate::changes::HistoryCache;
use crate::error::{AppError, AppResult};
use crate::paths::file_name;
use crate::{db, xlsx_import};
use rusqlite::params;
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub read_only: bool,
    pub target_grade: Option<String>,
    pub class_count: Option<i64>,
    pub student_count: i64,
    pub xlsx_file_name: Option<String>,
    pub pdf_file_name: Option<String>,
    pub pdf_linked_count: i64,
    /// 암호가 걸린 파일인지
    pub encrypted: bool,
    /// 암호가 걸려 있고 아직 비밀번호를 넣지 않았는지(이때는 학생 자료를 읽을 수 없음)
    pub locked: bool,
    pub created_at: String,
    pub updated_at: String,
    /// 이 파일을 연 세션. 미리보기를 만든 파일과 반영할 파일이 같은지 확인한다.
    pub session_id: u64,
}

pub(super) fn workspace_info(wf: &WorkFile) -> AppResult<WorkspaceInfo> {
    let c = &wf.conn;
    let (title, target_grade, class_count, created_at, updated_at): (_, _, Option<i64>, _, _) = c
        .query_row(
        "SELECT title, target_grade, class_count, created_at, updated_at FROM meta WHERE id = 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    if class_count.is_some_and(|n| !(1..=xlsx_import::MAX_CLASS_COUNT).contains(&n)) {
        return Err(AppError::InvalidInput(
            "작업 파일의 반 수가 지원 범위를 벗어났습니다.".into(),
        ));
    }
    let student_count = c.query_row("SELECT COUNT(*) FROM student", [], |r| r.get(0))?;
    let source = |kind: &str| -> AppResult<Option<String>> {
        let mut stmt = c.prepare(
            "SELECT file_name FROM source_file WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )?;
        let mut rows = stmt.query(params![kind])?;
        Ok(match rows.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    };
    let pdf_linked_count = c.query_row(
        "SELECT COUNT(*) FROM student WHERE match_method IS NOT NULL",
        [],
        |r| r.get(0),
    )?;
    Ok(WorkspaceInfo {
        path: wf.path.to_string_lossy().to_string(),
        file_name: file_name(&wf.path),
        title,
        read_only: wf.read_only,
        target_grade,
        class_count,
        student_count,
        xlsx_file_name: source("xlsx")?,
        pdf_file_name: source("pdf")?,
        pdf_linked_count,
        encrypted: wf.encrypted,
        locked: wf.locked(),
        created_at,
        updated_at,
        session_id: wf.session_id,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub(super) workspace: WorkspaceInfo,
    pub(super) board: Option<BoardData>,
    pub(super) roster_version: Option<String>,
}

pub(crate) fn workspace_snapshot(
    state: &AppState,
    include_history: bool,
    known_roster_version: Option<&str>,
) -> AppResult<Option<WorkspaceSnapshot>> {
    let mut guard = state.lock_file()?;
    let Some(wf) = guard.as_mut() else {
        return Ok(None);
    };
    if !include_history {
        wf.history_cache = HistoryCache::default();
    }
    let before = db::data_version(&wf.conn)?;
    let tx = wf.conn.unchecked_transaction()?;
    let workspace = workspace_info(wf)?;
    let current = db::data_version(&tx)?;
    // 외부 연결이 읽기 트랜잭션 시작 전에 쓰면 학생 자료 전체를 다시 보낸다.
    let roster_version = (!workspace.locked && before == current)
        .then(|| format!("{}:{current}", wf.roster_generation));
    let placements_only =
        roster_version.is_some() && roster_version.as_deref() == known_roster_version;
    let board = (!workspace.locked)
        .then(|| {
            board::board_data_cached(
                &tx,
                codec!(wf),
                include_history.then_some(&mut wf.history_cache),
                placements_only,
            )
        })
        .transpose()?;
    tx.commit()?;
    Ok(Some(WorkspaceSnapshot {
        workspace,
        board,
        roster_version,
    }))
}
