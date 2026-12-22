//! 새 파일과 사본의 검증, 교체, 활성화를 관리한다.
use super::snapshot::{WorkspaceInfo, workspace_info};
use super::{AppState, WorkFile, workspace_changed_externally};
use crate::error::{AppError, AppResult};
use crate::paths::{StagedFile, file_name, is_same_file};
use crate::xlsx_import::ImportReport;
use crate::{crypto, db, xlsx_import};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::Path;

impl WorkFile {
    pub(super) fn copy_to(&self, target: &Path) -> AppResult<()> {
        self.ensure_not_current(
            target,
            "지금 열려 있는 작업 파일에는 사본을 저장할 수 없습니다.",
        )?;
        db::vacuum_into(&self.conn, target)
    }

    fn save_as(&mut self, target: &Path) -> AppResult<SaveResult> {
        self.save_as_with(target, StagedFile::publish, open_workspace)
    }

    pub(super) fn save_as_with(
        &mut self,
        target: &Path,
        publish: impl FnOnce(StagedFile) -> AppResult<()>,
        open: impl Fn(&Path) -> AppResult<(WorkspaceInfo, WorkFile)>,
    ) -> AppResult<SaveResult> {
        self.ensure_not_current(
            target,
            "지금 열려 있는 작업 파일에는 사본을 저장할 수 없습니다.",
        )?;
        let staged = db::stage_copy(&self.conn, target)?;
        {
            let (_, copy) = open(staged.path())?;
            db::touch(&copy.conn, &db::now())?;
            workspace_info(&copy)?;
        }
        publish(staged)?;
        Ok(SaveResult::after_publish(target, || {
            let (mut info, mut next) = open(target)?;
            // 교체 직후 다른 파일로 바뀌었을 때 기존 키를 넘기지 않는다.
            if let Some(cipher) = &self.cipher {
                if !crypto::verify_key(&next.conn, cipher)? {
                    return Err(workspace_changed_externally());
                }
            } else if next.encrypted {
                return Err(workspace_changed_externally());
            }
            next.cipher = self.cipher.take();
            info.locked = next.locked();
            *self = next;
            Ok(info)
        }))
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResult {
    pub workspace: WorkspaceInfo,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SaveResult {
    Opened { workspace: WorkspaceInfo },
    Saved { path: String, warning: String },
}

impl SaveResult {
    // publish 이후에는 열기 오류가 나도 디스크의 저장은 완료된 상태다.
    fn after_publish(path: &Path, activate: impl FnOnce() -> AppResult<WorkspaceInfo>) -> Self {
        match activate() {
            Ok(workspace) => Self::Opened { workspace },
            Err(error) => Self::Saved {
                path: path.to_string_lossy().into_owned(),
                warning: error.to_string(),
            },
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedFile {
    #[serde(flatten)]
    pub result: SaveResult,
    pub report: ImportReport,
}

/// 화면에서 확인한 XLSX와 고른 진급학년
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XlsxSource {
    pub(super) path: String,
    pub(super) sha256: String,
    pub(super) grade: String,
}

/// 고른 진급학년의 학생이 들어 있는 작업 파일을 만든다. XLSX를 모두 확인한 뒤에 파일을 만들고,
/// 임시 파일에 가져오기까지 마친 다음 바꿔 넣으므로 학생이 없는 파일은 남지 않는다.
pub(crate) fn create(
    state: &AppState,
    session_id: Option<u64>,
    path: &Path,
    source: &XlsxSource,
) -> AppResult<CreatedFile> {
    let title = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "반편성".into());
    let src = Path::new(&source.path);
    let file_name = file_name(src);
    let bytes = xlsx_import::read_xlsx_file(src)?;
    if db::sha256_hex(&bytes) != source.sha256 {
        return Err(AppError::InvalidInput(
            "확인한 뒤 XLSX가 바뀌었습니다. XLSX를 다시 선택해 주세요.".into(),
        ));
    }
    let rows = xlsx_import::parse_roster_bytes(&bytes)?;
    let plan = xlsx_import::plan_import(&file_name, &source.grade, rows)?;
    let result = create_workspace_with(
        state,
        session_id,
        path,
        &title,
        |conn| xlsx_import::apply_import(conn, crypto::PLAIN, &file_name, &bytes, &plan),
        StagedFile::publish,
        open_workspace,
    )?;
    Ok(CreatedFile {
        result,
        report: plan.report,
    })
}

pub(super) fn open_workspace(path: &Path) -> AppResult<(WorkspaceInfo, WorkFile)> {
    let (conn, outcome) = db::open_existing(path)?;
    let wf = WorkFile::new(path.to_path_buf(), conn, outcome.read_only)?;
    Ok((workspace_info(&wf)?, wf))
}

pub(super) fn create_workspace_with(
    state: &AppState,
    session_id: Option<u64>,
    path: &Path,
    title: &str,
    fill: impl FnOnce(&mut Connection) -> AppResult<()>,
    publish: impl FnOnce(StagedFile) -> AppResult<()>,
    open: impl Fn(&Path) -> AppResult<(WorkspaceInfo, WorkFile)>,
) -> AppResult<SaveResult> {
    let mut guard = state.lock_file()?;
    // 첫 화면에서 시작한 생성은 열린 파일이 없어야 한다.
    if guard.as_ref().map(|wf| wf.session_id) != session_id {
        return Err(AppError::InvalidInput(
            "작업 파일이 바뀌었습니다. 다시 시도해 주세요.".into(),
        ));
    }
    let replaces_current = match guard.as_ref() {
        Some(wf) => is_same_file(&wf.path, path)?,
        None => false,
    };
    // 원본을 닫기 전에 새 DB를 실제로 열어 학생을 넣고, 교체 전 임시 경로의 연결을 닫는다.
    let staged = db::stage_new(path, title)?;
    let (_, mut new) = open(staged.path())?;
    fill(&mut new.conn)?;
    workspace_info(&new)?;
    drop(new);
    // Windows에서는 열린 파일을 교체할 수 없다.
    let previous = if replaces_current {
        guard
            .take()
            .map(|mut wf| (wf.path.clone(), wf.cipher.take()))
    } else {
        None
    };
    if let Err(error) = publish(staged) {
        if let Some((previous_path, cipher)) = previous {
            let mut wf = db::open_existing(&previous_path)
                .and_then(|(conn, outcome)| WorkFile::new(previous_path, conn, outcome.read_only))
                .map_err(|e| {
                    AppError::FileClosed(format!(
                        "새 작업 파일을 만들지 못했고, 지금 작업 파일도 다시 열지 못해 닫았습니다. \
                             파일을 다시 열어 주세요. ({error}; {e})"
                    ))
                })?;
            if let Some(cipher) = cipher
                && matches!(crypto::verify_key(&wf.conn, &cipher), Ok(true))
            {
                wf.cipher = Some(cipher);
            }
            *guard = Some(wf);
        }
        return Err(error);
    }

    // 교체가 커밋 지점이다. 여기부터는 원본 경로도 새 DB이므로 이전 키로 복구하지 않는다.
    Ok(SaveResult::after_publish(path, || {
        let (workspace, wf) = open(path)?;
        *guard = Some(wf);
        Ok(workspace)
    }))
}

/// `upgrade`: 이전 형식 파일을 새 형식으로 바꿔도 된다고 사용자가 확인했는지
pub(crate) fn open(state: &AppState, path: &Path, upgrade: bool) -> AppResult<OpenResult> {
    // 새 파일을 먼저 열어 본 뒤에 지금 파일을 닫는다(ClassMix 파일이 아니거나 못 열면 지금 파일을 그대로 둔다).
    let mut guard = state.lock_file()?;
    let (conn, plan) = db::inspect(path)?;
    let wf = WorkFile::new(path.to_path_buf(), conn, plan.read_only())?;
    let (outcome, workspace) = plan.finish(&wf.conn, upgrade, || workspace_info(&wf))?;
    let mut warnings = Vec::new();
    if outcome.newer_version {
        warnings.push("더 새로운 버전의 ClassMix로 저장된 파일이라 읽기 전용으로 열었습니다. 앱을 업데이트해 주세요.".into());
    }
    if let Some(b) = &outcome.backup_path {
        warnings.push(format!(
            "이전 버전 파일을 새 형식으로 바꿨습니다. 원본 사본: {}",
            b.display()
        ));
    }
    *guard = Some(wf);
    Ok(OpenResult {
        workspace,
        warnings,
    })
}

pub(crate) fn save_as(state: &AppState, session_id: u64, target: &Path) -> AppResult<SaveResult> {
    state.with_session(session_id, |wf| wf.save_as(target))
}

pub(crate) fn save_copy(state: &AppState, session_id: u64, target: &Path) -> AppResult<()> {
    state.with_session(session_id, |wf| wf.copy_to(target))
}
