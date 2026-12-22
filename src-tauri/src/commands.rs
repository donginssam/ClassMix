//! Tauri 호출 인자를 작업 파일 기능에 전달하고 앱 설정과 IPC 응답을 처리한다.
use crate::board::NewRule;
use crate::changes::ChangeSet;
use crate::db::FILE_EXTENSION;
use crate::error::AppResult;
use crate::export::ExportReport;
use crate::os_integration::{self, AssociationStatus};
use crate::paths::ensure_extension;
use crate::roster::{PdfApplyReport, PdfLink, PdfRowInput};
use crate::settings::{self, RecentFile};
use crate::workspace::{
    AppState,
    editing::{self, ChangeReceipt},
    lifecycle::{self, CreatedFile, OpenResult, SaveResult, XlsxSource},
    security,
    snapshot::{self, WorkspaceInfo, WorkspaceSnapshot},
    transfer::{self, MergeFile, XlsxPreview},
};
use crate::xlsx_import::GradeCount;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};

fn remember(app: &AppHandle, path: &Path) {
    let sp = settings::settings_path(app);
    let mut s = settings::load_from(&sp);
    settings::push_recent(&mut s, path);
    let _ = settings::save_to(&sp, &s);
}

#[tauri::command]
pub async fn create_work_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    session_id: Option<u64>,
    source: XlsxSource,
) -> AppResult<CreatedFile> {
    let path = ensure_extension(&path, FILE_EXTENSION);
    let created = lifecycle::create(&state, session_id, &path, &source)?;
    remember(&app, &path);
    Ok(created)
}

#[tauri::command]
pub async fn open_work_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    upgrade: bool,
) -> AppResult<OpenResult> {
    let path = PathBuf::from(path);
    let result = lifecycle::open(&state, &path, upgrade)?;
    remember(&app, &path);
    Ok(result)
}

/// 열린 파일을 닫는다. 세션을 주면 그 세션일 때만 닫는다.
#[tauri::command]
pub async fn close_work_file(state: State<'_, AppState>, session_id: Option<u64>) -> AppResult<()> {
    match session_id {
        Some(session_id) => state.close_session(session_id)?,
        None => state.close(),
    }
    Ok(())
}

#[tauri::command]
pub async fn get_workspace_snapshot(
    state: State<'_, AppState>,
    include_history: Option<bool>,
    known_roster_version: Option<String>,
) -> AppResult<Option<WorkspaceSnapshot>> {
    snapshot::workspace_snapshot(
        &state,
        include_history.unwrap_or(true),
        known_roster_version.as_deref(),
    )
}

/// 다른 이름으로 저장: 사본을 만들고 그 파일로 전환한다.
#[tauri::command]
pub async fn save_work_file_as(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: u64,
    path: String,
) -> AppResult<SaveResult> {
    let target = ensure_extension(&path, FILE_EXTENSION);
    let info = lifecycle::save_as(&state, session_id, &target)?;
    remember(&app, &target);
    Ok(info)
}

/// 사본 저장(백업): 지금 파일은 그대로 두고 사본만 만든다.
#[tauri::command]
pub async fn save_work_file_copy(
    state: State<'_, AppState>,
    session_id: u64,
    path: String,
) -> AppResult<String> {
    let target = ensure_extension(&path, FILE_EXTENSION);
    lifecycle::save_copy(&state, session_id, &target)?;
    Ok(target.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn list_recent_files(app: AppHandle) -> AppResult<Vec<RecentFile>> {
    Ok(settings::recent_files(&settings::load_from(
        &settings::settings_path(&app),
    )))
}

#[tauri::command]
pub async fn remove_recent_file(app: AppHandle, path: String) -> AppResult<()> {
    let sp = settings::settings_path(&app);
    let mut s = settings::load_from(&sp);
    settings::remove_recent(&mut s, &path);
    settings::save_to(&sp, &s)
}

/// 작업 파일을 만들기 전에 XLSX에 든 진급학년을 알려 준다. 아무것도 저장하지 않는다.
#[tauri::command]
pub async fn preview_xlsx(path: String) -> AppResult<XlsxPreview> {
    transfer::preview_xlsx_file(Path::new(&path))
}

/// PDF 바이트 앞에 같은 내용의 SHA-256(ASCII 64바이트)을 붙인다.
#[tauri::command]
pub async fn read_pdf_file(path: String) -> AppResult<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(transfer::pdf_preview(
        Path::new(&path),
    )?))
}

#[tauri::command]
pub async fn apply_pdf_mapping(
    state: State<'_, AppState>,
    session_id: u64,
    path: String,
    sha256: String,
    rows: Vec<PdfRowInput>,
    links: Vec<PdfLink>,
) -> AppResult<PdfApplyReport> {
    transfer::apply_pdf_mapping(&state, session_id, path, sha256, rows, links)
}

// ───────────── 반편성 보드(M4~M7) ─────────────

#[tauri::command]
pub async fn apply_change(
    state: State<'_, AppState>,
    session_id: u64,
    change: ChangeSet,
) -> AppResult<Option<ChangeReceipt>> {
    editing::apply_board_change(&state, session_id, &change)
}

#[tauri::command]
pub async fn undo_change(
    state: State<'_, AppState>,
    session_id: u64,
    expected: Option<ChangeReceipt>,
) -> AppResult<Option<String>> {
    editing::undo_board_change(&state, session_id, expected)
}

#[tauri::command]
pub async fn redo_change(state: State<'_, AppState>, session_id: u64) -> AppResult<Option<String>> {
    editing::redo_board_change(&state, session_id)
}

#[tauri::command]
pub async fn set_memo(
    state: State<'_, AppState>,
    session_id: u64,
    student_id: i64,
    memo: Option<String>,
) -> AppResult<()> {
    editing::set_memo(&state, session_id, student_id, memo)
}

#[tauri::command]
pub async fn create_rule(
    state: State<'_, AppState>,
    session_id: u64,
    rule: NewRule,
) -> AppResult<i64> {
    editing::create_rule(&state, session_id, rule)
}

#[tauri::command]
pub async fn update_rule(
    state: State<'_, AppState>,
    session_id: u64,
    id: i64,
    enabled: bool,
    reason: Option<String>,
) -> AppResult<()> {
    editing::update_rule(&state, session_id, id, enabled, reason)
}

#[tauri::command]
pub async fn delete_rule(state: State<'_, AppState>, session_id: u64, id: i64) -> AppResult<()> {
    editing::delete_rule(&state, session_id, id)
}

#[tauri::command]
pub async fn resolve_twin_candidates(
    state: State<'_, AppState>,
    session_id: u64,
    register: Vec<Vec<i64>>,
    dismiss: Vec<Vec<i64>>,
) -> AppResult<()> {
    editing::resolve_twin_candidates(&state, session_id, register, dismiss)
}

/// 열린 작업 파일의 원본 XLSX에 든 진급학년과 학생 수
#[tauri::command]
pub async fn source_grades(state: State<'_, AppState>) -> AppResult<Vec<GradeCount>> {
    transfer::source_grades(&state)
}

/// 고른 작업 파일을 지금 파일과 합칠 수 있는지 확인한다. 확인 요청 한 번에만 변환 동의를 적용한다.
#[tauri::command]
pub async fn check_merge_file(
    state: State<'_, AppState>,
    session_id: u64,
    file: MergeFile,
    upgrade: bool,
) -> AppResult<Vec<GradeCount>> {
    transfer::check_merge(&state, session_id, &file, upgrade)
}

#[tauri::command]
pub async fn export_xlsx(
    state: State<'_, AppState>,
    session_id: u64,
    path: String,
    merge: Option<MergeFile>,
) -> AppResult<ExportReport> {
    transfer::export_xlsx(&state, session_id, path, merge)
}

/// 비밀번호를 넣어 잠긴 파일을 연다. 만든 키는 파일을 닫을 때까지 메모리에 둔다.
#[tauri::command]
pub async fn unlock_work_file(
    state: State<'_, AppState>,
    session_id: u64,
    password: String,
) -> AppResult<WorkspaceInfo> {
    security::unlock_work_file(&state, session_id, password)
}

/// 암호 설정: 새 salt로 키를 만들고 모든 대상 칸을 한꺼번에 암호화한다.
#[tauri::command]
pub async fn enable_encryption(
    state: State<'_, AppState>,
    session_id: u64,
    password: String,
) -> AppResult<WorkspaceInfo> {
    security::enable_encryption(&state, session_id, password)
}

/// 암호 해제: 비밀번호를 다시 확인한 뒤 모든 대상 칸을 한꺼번에 복호화한다.
#[tauri::command]
pub async fn disable_encryption(
    state: State<'_, AppState>,
    session_id: u64,
    password: String,
) -> AppResult<WorkspaceInfo> {
    security::disable_encryption(&state, session_id, password)
}

/// 암호 변경: 현재 비밀번호를 확인하고 새 비밀번호(새 salt)로 모든 자료를 다시 암호화한다.
#[tauri::command]
pub async fn change_password(
    state: State<'_, AppState>,
    session_id: u64,
    current: String,
    new_password: String,
) -> AppResult<WorkspaceInfo> {
    security::change_password(&state, session_id, current, new_password)
}

// ───────────── 운영체제 연동(M8) ─────────────

/// 더블클릭·끌어다 놓기(아이콘)·두 번째 실행으로 받은 `.mix` 경로를 한 번만 꺼내 준다.
#[tauri::command]
pub async fn take_launch_file(state: State<'_, AppState>) -> AppResult<Option<String>> {
    Ok(state
        .take_launch_file()?
        .map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn file_association_status() -> AppResult<AssociationStatus> {
    Ok(os_integration::file_association_status())
}

#[tauri::command]
pub async fn register_file_association() -> AppResult<AssociationStatus> {
    os_integration::register()?;
    Ok(os_integration::file_association_status())
}

#[tauri::command]
pub async fn unregister_file_association() -> AppResult<AssociationStatus> {
    os_integration::unregister()?;
    Ok(os_integration::file_association_status())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SamplePaths {
    pub xlsx: String,
    pub pdf: String,
}

/// 개발용: 디버그 빌드에서만 tests/fixtures 샘플 경로를 돌려준다(릴리스 빌드는 항상 None).
#[tauri::command]
pub async fn dev_sample_paths() -> AppResult<Option<SamplePaths>> {
    #[cfg(debug_assertions)]
    {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        let (xlsx, pdf) = (dir.join("sample.xlsx"), dir.join("sample.pdf"));
        if xlsx.is_file() && pdf.is_file() {
            return Ok(Some(SamplePaths {
                xlsx: xlsx.to_string_lossy().to_string(),
                pdf: pdf.to_string_lossy().to_string(),
            }));
        }
    }
    Ok(None)
}
