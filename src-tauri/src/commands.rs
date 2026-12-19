//! 프런트엔드에서 호출하는 Tauri 커맨드.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::board::{self, BoardData, NewRule};
use crate::changes::{self, ChangeSet, HistoryCache};
use crate::crypto::{self, Cipher, Codec};
use crate::db::{self, FILE_EXTENSION};
use crate::error::{AppError, AppResult};
use crate::export::{self, ExportReport};
use crate::os_integration::{self, AssociationStatus};
use crate::paths::{
    FileId, StagedFile, ensure_extension, file_name, has_extension, is_same_file, read_document,
};
use crate::roster::{self, PdfApplyReport, PdfLink, PdfRowInput};
use crate::settings::{self, RecentFile};
use crate::xlsx_import::{self, GradeCount, GradeOption, ImportReport};

static NEXT_ROSTER_GENERATION: AtomicU64 = AtomicU64::new(1);
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_CHANGE_REVISION: AtomicU64 = AtomicU64::new(1);
const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PDF_ROWS: usize = 10_000;

pub struct WorkFile {
    pub path: PathBuf,
    /// 연 파일의 식별값. 경로의 파일이 바뀌었는지 비교한다(잠금을 풀지 않도록 파일을 열지 않는다).
    file_identity: FileId,
    /// 파일을 열 때마다 새로 정한다. 다른 파일에서 만든 미리보기(PDF 매핑 등)를 거부하는 데 쓴다.
    session_id: u64,
    pub conn: Connection,
    pub read_only: bool,
    /// 암호가 걸린 파일인지(meta에 salt가 있음)
    pub encrypted: bool,
    /// 비밀번호로 만든 키. 파일을 연 동안만 메모리에 두고, 닫으면 버린다(키 내용은 지워짐).
    pub cipher: Option<Cipher>,
    /// 보드를 다시 읽을 때 이력 복호화·파싱을 줄이는 캐시. 파일을 닫으면 함께 버린다.
    pub history_cache: HistoryCache,
    last_change: Option<(u64, changes::UndoTarget)>,
    /// 현재 반·번호·한글 표기 이외의 학생 자료가 바뀌거나 파일을 다시 열면 갱신한다.
    roster_generation: u64,
}

impl WorkFile {
    fn new(path: PathBuf, conn: Connection, read_only: bool) -> AppResult<Self> {
        let encrypted = crypto::header(&conn)?.is_some();
        let file_identity = FileId::of(&path)?;
        Ok(Self {
            path,
            file_identity,
            session_id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            conn,
            read_only,
            encrypted,
            cipher: None,
            history_cache: HistoryCache::default(),
            last_change: None,
            roster_generation: NEXT_ROSTER_GENERATION.fetch_add(1, Ordering::Relaxed),
        })
    }

    fn invalidate_roster(&mut self) {
        self.roster_generation = NEXT_ROSTER_GENERATION.fetch_add(1, Ordering::Relaxed);
    }

    fn locked(&self) -> bool {
        self.encrypted && self.cipher.is_none()
    }

    /// 지금 열린 파일 자리에 덮어쓰지 않도록 막는다.
    fn ensure_not_current(&self, target: &Path, message: &str) -> AppResult<()> {
        if is_same_file(&self.path, target)? {
            return Err(AppError::InvalidInput(message.into()));
        }
        Ok(())
    }

    fn copy_to(&self, target: &Path) -> AppResult<()> {
        self.ensure_not_current(
            target,
            "지금 열려 있는 작업 파일에는 사본을 저장할 수 없습니다.",
        )?;
        db::vacuum_into(&self.conn, target)
    }

    fn save_as(&mut self, target: &Path) -> AppResult<WorkspaceInfo> {
        self.copy_to(target)?;
        let (conn, outcome) = db::open_existing(target)?;
        db::touch(&conn, &db::now())?;
        let mut next = Self::new(target.to_path_buf(), conn, outcome.read_only)?;
        let mut info = workspace_info(&next)?;
        // 사본을 열 준비가 끝나면 같은 키를 넘겨 비밀번호를 다시 묻지 않는다.
        next.cipher = self.cipher.take();
        info.locked = next.locked();
        *self = next;
        Ok(info)
    }
}

/// 열린 파일의 부호기. `wf.conn`을 따로 빌릴 수 있도록 필드만 빌린다.
macro_rules! codec {
    ($wf:expr) => {
        Codec($wf.cipher.as_ref())
    };
}

fn lock<T>(mutex: &Mutex<T>) -> AppResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| AppError::Other("내부 잠금 오류".into()))
}

#[derive(Default)]
pub struct AppState {
    pub file: Mutex<Option<WorkFile>>,
    /// 실행 인자·더블클릭·두 번째 실행으로 받은, 화면이 아직 열지 않은 `.mix` 경로
    pub pending_open: Mutex<Option<PathBuf>>,
}

impl AppState {
    /// 열 파일을 맡겨 둔다(화면이 `take_launch_file`로 가져감).
    pub fn request_open(&self, path: PathBuf) {
        if let Ok(mut p) = self.pending_open.lock() {
            *p = Some(path);
        }
    }

    fn with_file<T>(&self, f: impl FnOnce(&mut WorkFile) -> AppResult<T>) -> AppResult<T> {
        self.with_file_even_locked(|wf| {
            if wf.locked() {
                return Err(AppError::Locked);
            }
            f(wf)
        })
    }

    /// 잠긴 파일이어도 부르는 동작(비밀번호 입력 등)
    fn with_file_even_locked<T>(
        &self,
        f: impl FnOnce(&mut WorkFile) -> AppResult<T>,
    ) -> AppResult<T> {
        let mut guard = self.lock_file()?;
        let wf = guard.as_mut().ok_or(AppError::NoOpenFile)?;
        f(wf)
    }

    /// 배치 외 학생 자료를 바꿀 수 있는 쓰기 경로.
    fn with_writable<T>(&self, f: impl FnOnce(&mut WorkFile) -> AppResult<T>) -> AppResult<T> {
        self.with_writable_file(|wf| {
            wf.invalidate_roster();
            f(wf)
        })
    }

    /// 로스터 버전을 자동으로 갱신하지 않는 쓰기 경로.
    fn with_writable_file<T>(&self, f: impl FnOnce(&mut WorkFile) -> AppResult<T>) -> AppResult<T> {
        self.with_file(|wf| {
            if wf.read_only {
                return Err(AppError::ReadOnly);
            }
            f(wf)
        })
    }

    fn lock_file(&self) -> AppResult<MutexGuard<'_, Option<WorkFile>>> {
        lock(&self.file)
    }

    /// 열린 파일을 닫는다.
    pub fn close(&self) {
        if let Ok(mut guard) = self.lock_file() {
            guard.take();
        }
    }
}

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

fn workspace_info(wf: &WorkFile) -> AppResult<WorkspaceInfo> {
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

fn remember(app: &AppHandle, path: &Path) {
    let sp = settings::settings_path(app);
    let mut s = settings::load_from(&sp);
    settings::push_recent(&mut s, path);
    let _ = settings::save_to(&sp, &s);
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResult {
    pub workspace: WorkspaceInfo,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum CreateResult {
    Opened { workspace: WorkspaceInfo },
    Saved { path: String, warning: String },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedFile {
    #[serde(flatten)]
    pub result: CreateResult,
    pub report: ImportReport,
}

/// 화면에서 확인한 XLSX와 고른 진급학년
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XlsxSource {
    path: String,
    sha256: String,
    grade: String,
}

/// 고른 진급학년의 학생이 들어 있는 작업 파일을 만든다. XLSX를 모두 확인한 뒤에 파일을 만들고,
/// 임시 파일에 가져오기까지 마친 다음 바꿔 넣으므로 학생이 없는 파일은 남지 않는다.
#[tauri::command]
pub async fn create_work_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    source: XlsxSource,
) -> AppResult<CreatedFile> {
    let path = ensure_extension(&path, FILE_EXTENSION);
    let title = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "반편성".into());
    let created = create_from_xlsx(&state, &path, &title, &source)?;
    remember(&app, &path);
    Ok(created)
}

fn create_from_xlsx(
    state: &AppState,
    path: &Path,
    title: &str,
    source: &XlsxSource,
) -> AppResult<CreatedFile> {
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
        path,
        title,
        |conn| xlsx_import::apply_import(conn, crypto::PLAIN, &file_name, &bytes, &plan),
        StagedFile::publish,
        open_created,
    )?;
    Ok(CreatedFile {
        result,
        report: plan.report,
    })
}

fn open_created(path: &Path) -> AppResult<(WorkspaceInfo, WorkFile)> {
    let (conn, outcome) = db::open_existing(path)?;
    let wf = WorkFile::new(path.to_path_buf(), conn, outcome.read_only)?;
    Ok((workspace_info(&wf)?, wf))
}

fn create_workspace_with(
    state: &AppState,
    path: &Path,
    title: &str,
    fill: impl FnOnce(&mut Connection) -> AppResult<()>,
    publish: impl FnOnce(StagedFile) -> AppResult<()>,
    open: impl Fn(&Path) -> AppResult<(WorkspaceInfo, WorkFile)>,
) -> AppResult<CreateResult> {
    let mut guard = state.lock_file()?;
    let replaces_current = match guard.as_ref() {
        Some(wf) => is_same_file(&wf.path, path)?,
        None => false,
    };
    // 원본을 닫기 전에 새 DB를 실제로 열어 학생을 넣고, 교체 전 임시 경로의 연결을 닫는다.
    let staged = db::stage_new(path, title)?;
    let (_, mut new) = open(staged.path())?;
    fill(&mut new.conn)?;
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
    Ok(match open(path) {
        Ok((workspace, wf)) => {
            *guard = Some(wf);
            CreateResult::Opened { workspace }
        }
        Err(error) => CreateResult::Saved {
            path: path.to_string_lossy().into_owned(),
            warning: error.to_string(),
        },
    })
}

#[tauri::command]
pub async fn open_work_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> AppResult<OpenResult> {
    let path = PathBuf::from(path);
    // 새 파일을 먼저 열어 본 뒤에 지금 파일을 닫는다(ClassMix 파일이 아니거나 못 열면 지금 파일을 그대로 둔다).
    let (conn, outcome) = db::open_existing(&path)?;
    let wf = WorkFile::new(path.clone(), conn, outcome.read_only)?;
    let workspace = workspace_info(&wf)?;
    state.close();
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
    *state.lock_file()? = Some(wf);
    remember(&app, &path);
    Ok(OpenResult {
        workspace,
        warnings,
    })
}

#[tauri::command]
pub async fn close_work_file(state: State<'_, AppState>) -> AppResult<()> {
    state.close();
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    workspace: WorkspaceInfo,
    board: Option<BoardData>,
    roster_version: Option<String>,
}

fn workspace_snapshot(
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

#[tauri::command]
pub async fn get_workspace_snapshot(
    state: State<'_, AppState>,
    include_history: Option<bool>,
    known_roster_version: Option<String>,
) -> AppResult<Option<WorkspaceSnapshot>> {
    workspace_snapshot(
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
    path: String,
) -> AppResult<WorkspaceInfo> {
    let target = ensure_extension(&path, FILE_EXTENSION);
    let info = state.with_file(|wf| wf.save_as(&target))?;
    remember(&app, &target);
    Ok(info)
}

/// 사본 저장(백업): 지금 파일은 그대로 두고 사본만 만든다.
#[tauri::command]
pub async fn save_work_file_copy(state: State<'_, AppState>, path: String) -> AppResult<String> {
    let target = ensure_extension(&path, FILE_EXTENSION);
    state.with_file(|wf| {
        wf.copy_to(&target)?;
        Ok(target.to_string_lossy().to_string())
    })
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct XlsxPreview {
    pub sha256: String,
    pub grades: Vec<GradeOption>,
}

/// 작업 파일을 만들기 전에 XLSX에 든 진급학년을 알려 준다. 아무것도 저장하지 않는다.
#[tauri::command]
pub async fn preview_xlsx(path: String) -> AppResult<XlsxPreview> {
    preview_xlsx_file(Path::new(&path))
}

fn preview_xlsx_file(path: &Path) -> AppResult<XlsxPreview> {
    let bytes = xlsx_import::read_xlsx_file(path)?;
    let rows = xlsx_import::parse_roster_bytes(&bytes)?;
    Ok(XlsxPreview {
        sha256: db::sha256_hex(&bytes),
        grades: xlsx_import::preview_grades(&file_name(path), &rows)?,
    })
}

/// PDF 바이트 앞에 같은 내용의 SHA-256(ASCII 64바이트)을 붙인다.
#[tauri::command]
pub async fn read_pdf_file(path: String) -> AppResult<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(pdf_preview(Path::new(&path))?))
}

fn pdf_preview(path: &Path) -> AppResult<Vec<u8>> {
    let mut bytes = read_pdf(path)?;
    let mut response = db::sha256_hex(&bytes).into_bytes();
    response.append(&mut bytes);
    Ok(response)
}

fn read_pdf(path: &Path) -> AppResult<Vec<u8>> {
    if !has_extension(path, "pdf") {
        return Err(AppError::InvalidInput("PDF 파일이 아닙니다.".into()));
    }
    read_document(path, MAX_PDF_BYTES, "PDF")
}

/// 검토한 PDF와 같은 내용일 때만 바이트를 돌려준다. 확인한 해시는 저장할 때 그대로 쓴다.
fn read_reviewed_pdf(path: &Path, expected_sha256: &str) -> AppResult<Vec<u8>> {
    let bytes = read_pdf(path)?;
    if db::sha256_hex(&bytes) != expected_sha256 {
        return Err(AppError::InvalidInput(
            "검토한 뒤 PDF가 바뀌었습니다. PDF를 다시 불러와 주세요.".into(),
        ));
    }
    Ok(bytes)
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
    if rows.len() > MAX_PDF_ROWS || links.len() > rows.len() {
        return Err(AppError::InvalidInput(
            "반영할 PDF 학생 행 또는 연결이 너무 많습니다.".into(),
        ));
    }
    let src = PathBuf::from(&path);
    let file_name = file_name(&src);
    let bytes = read_reviewed_pdf(&src, &sha256)?;
    state.with_writable_file(|wf| {
        // 학생 id는 파일마다 1부터 매기므로, 다른 파일에서 만든 매핑이면 엉뚱한 학생에게 기록된다.
        ensure_session(wf, session_id, "PDF를 다시 불러와 주세요.")?;
        let report = roster::apply_pdf(
            &mut wf.conn,
            codec!(wf),
            &file_name,
            &bytes,
            &sha256,
            &rows,
            &links,
        )?;
        wf.invalidate_roster();
        Ok(report)
    })
}

// ───────────── 반편성 보드(M4~M7) ─────────────

#[tauri::command]
pub async fn apply_change(
    state: State<'_, AppState>,
    session_id: u64,
    change: ChangeSet,
) -> AppResult<Option<ChangeReceipt>> {
    apply_board_change(&state, session_id, &change)
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeReceipt {
    session_id: u64,
    revision: u64,
}

fn apply_board_change(
    state: &AppState,
    session_id: u64,
    change: &ChangeSet,
) -> AppResult<Option<ChangeReceipt>> {
    // 변경 묶음이 바꾸는 학생 값은 모두 배치 조회에 포함된다.
    state.with_writable_file(|wf| {
        ensure_session(wf, session_id, "변경을 다시 시도해 주세요.")?;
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

#[tauri::command]
pub async fn undo_change(
    state: State<'_, AppState>,
    expected: Option<ChangeReceipt>,
) -> AppResult<Option<String>> {
    undo_board_change(&state, expected)
}

fn undo_board_change(
    state: &AppState,
    expected: Option<ChangeReceipt>,
) -> AppResult<Option<String>> {
    state.with_writable_file(|wf| {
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

#[tauri::command]
pub async fn redo_change(state: State<'_, AppState>) -> AppResult<Option<String>> {
    state.with_writable_file(|wf| {
        let label = changes::redo(&mut wf.conn, codec!(wf))?;
        wf.last_change = None;
        Ok(label)
    })
}

#[tauri::command]
pub async fn set_memo(
    state: State<'_, AppState>,
    student_id: i64,
    memo: Option<String>,
) -> AppResult<()> {
    state.with_writable(|wf| board::set_memo(&wf.conn, codec!(wf), student_id, memo))
}

#[tauri::command]
pub async fn create_rule(state: State<'_, AppState>, rule: NewRule) -> AppResult<i64> {
    state.with_writable(|wf| board::create_rule(&mut wf.conn, codec!(wf), &rule))
}

#[tauri::command]
pub async fn update_rule(
    state: State<'_, AppState>,
    id: i64,
    enabled: bool,
    reason: Option<String>,
) -> AppResult<()> {
    state.with_writable(|wf| board::update_rule(&wf.conn, codec!(wf), id, enabled, reason))
}

#[tauri::command]
pub async fn delete_rule(state: State<'_, AppState>, id: i64) -> AppResult<()> {
    state.with_writable(|wf| board::delete_rule(&wf.conn, id))
}

#[tauri::command]
pub async fn resolve_twin_candidates(
    state: State<'_, AppState>,
    register: Vec<Vec<i64>>,
    dismiss: Vec<Vec<i64>>,
) -> AppResult<()> {
    state.with_writable(|wf| {
        board::resolve_twin_candidates(&mut wf.conn, codec!(wf), &register, &dismiss)
    })
}

/// 함께 내보낼 다른 학년 작업 파일
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeFile {
    path: String,
    password: Option<String>,
}

/// 합칠 작업 파일을 연다. 지금 파일을 바꾸지 않고, 암호가 걸려 있으면 비밀번호가 필요하다(없으면 `Locked`).
fn open_merge_file(
    state: &AppState,
    session_id: u64,
    file: &MergeFile,
) -> AppResult<(Connection, Option<Cipher>)> {
    let path = Path::new(&file.path);
    state.with_file(|wf| {
        ensure_session(wf, session_id, "내보내기를 다시 시도해 주세요.")?;
        wf.ensure_not_current(
            path,
            "지금 열려 있는 작업 파일입니다. 다른 학년 파일을 골라 주세요.",
        )
    })?;
    let (conn, _) = db::open_existing(path)?;
    let cipher = match (crypto::header(&conn)?, file.password.as_deref()) {
        (None, _) => None,
        (Some(_), None) => return Err(AppError::Locked),
        (Some(header), Some(password)) => Some(crypto::unlock(&header, password)?),
    };
    Ok((conn, cipher))
}

/// 열린 작업 파일의 원본 XLSX에 든 진급학년과 학생 수
#[tauri::command]
pub async fn source_grades(state: State<'_, AppState>) -> AppResult<Vec<GradeCount>> {
    state.with_file(|wf| export::source_grades(&wf.conn, codec!(wf)))
}

/// 고른 작업 파일을 지금 파일과 합칠 수 있는지 확인한다. 아무것도 저장하지 않는다.
#[tauri::command]
pub async fn check_merge_file(
    state: State<'_, AppState>,
    session_id: u64,
    file: MergeFile,
) -> AppResult<Vec<GradeCount>> {
    check_merge(&state, session_id, &file)
}

fn check_merge(state: &AppState, session_id: u64, file: &MergeFile) -> AppResult<Vec<GradeCount>> {
    let (conn, cipher) = open_merge_file(state, session_id, file)?;
    state.with_file(|wf| {
        ensure_session(wf, session_id, "내보내기를 다시 시도해 주세요.")?;
        export::check_merge(&wf.conn, codec!(wf), (&conn, Codec(cipher.as_ref())))
    })
}

#[tauri::command]
pub async fn export_xlsx(
    state: State<'_, AppState>,
    session_id: u64,
    path: String,
    merge: Option<MergeFile>,
) -> AppResult<ExportReport> {
    let target = ensure_extension(&path, "xlsx");
    let other = merge
        .map(|file| open_merge_file(&state, session_id, &file))
        .transpose()?;
    state.with_file(|wf| {
        ensure_session(wf, session_id, "내보내기를 다시 시도해 주세요.")?;
        wf.ensure_not_current(&target, "작업 파일 자리에 저장할 수 없습니다.")?;
        let other = other
            .as_ref()
            .map(|(conn, cipher)| (conn, Codec(cipher.as_ref())));
        export::export_xlsx(&wf.conn, codec!(wf), other, &target)
    })
}

// ───────────── 암호화 ─────────────

/// 동작을 시작한 작업 파일 세션과 지금 열린 세션이 같은지 확인한다.
fn ensure_session(wf: &WorkFile, session_id: u64, retry: &str) -> AppResult<()> {
    if wf.session_id != session_id {
        return Err(AppError::InvalidInput(format!(
            "작업 파일이 바뀌었습니다. {retry}"
        )));
    }
    Ok(())
}

fn same_file(wf: &WorkFile, path: &Path) -> AppResult<()> {
    if wf.path != path {
        return Err(AppError::Other(
            "작업 중 파일이 바뀌었습니다. 다시 시도해 주세요.".into(),
        ));
    }
    Ok(())
}

/// 비밀번호를 넣어 잠긴 파일을 연다. 만든 키는 파일을 닫을 때까지 메모리에 둔다.
#[tauri::command]
pub async fn unlock_work_file(
    state: State<'_, AppState>,
    password: String,
) -> AppResult<WorkspaceInfo> {
    let (path, header) = state.with_file_even_locked(|wf| {
        if !wf.locked() {
            return Err(AppError::InvalidInput("이미 열려 있는 파일입니다.".into()));
        }
        let h = crypto::header(&wf.conn)?
            .ok_or_else(|| AppError::Crypto("암호화 설정이 없습니다.".into()))?;
        Ok((wf.path.clone(), h))
    })?;
    // 키 계산(수백 밀리초)은 DB 잠금 밖에서 한다.
    let cipher = crypto::unlock(&header, &password)?;
    state.with_file_even_locked(|wf| {
        same_file(wf, &path)?;
        wf.cipher = Some(cipher);
        wf.invalidate_roster();
        workspace_info(wf)
    })
}

/// 암호 설정: 새 salt로 키를 만들고 모든 대상 칸을 한꺼번에 암호화한다.
#[tauri::command]
pub async fn enable_encryption(
    state: State<'_, AppState>,
    password: String,
) -> AppResult<WorkspaceInfo> {
    let (path, generation) = state.with_file(|wf| {
        if wf.read_only {
            return Err(AppError::ReadOnly);
        }
        if wf.encrypted {
            return Err(AppError::InvalidInput("이미 암호가 걸려 있습니다.".into()));
        }
        Ok((wf.path.clone(), wf.roster_generation))
    })?;
    let (salt, cipher) = crypto::prepare_new_key(&password)?;
    enable_workspace_encryption(&state, path, generation, &salt, cipher)
}

fn enable_workspace_encryption(
    state: &AppState,
    path: PathBuf,
    generation: u64,
    salt: &[u8],
    cipher: Cipher,
) -> AppResult<WorkspaceInfo> {
    let mut guard = state.lock_file()?;
    let wf = guard.as_ref().ok_or(AppError::NoOpenFile)?;
    same_file(wf, &path)?;
    if wf.roster_generation != generation || wf.encrypted || wf.read_only {
        return Err(AppError::InvalidInput(
            "작업 중 파일이 바뀌었습니다. 다시 시도해 주세요.".into(),
        ));
    }
    let mut staged = Some(StagedFile::new(&path)?);
    {
        // 복사부터 교체까지 원본을 배타 잠금으로 묶는다. 그 사이 다른 PC의 커밋은 잠금에 막혀
        // 교체 전 원본에 들어갔다가 사라지지 않는다. 잠근 뒤에 파일과 열린 곳을 다시 확인한다.
        let source = crypto::lock_source(&wf.conn)?;
        // 핸들을 열었다 닫으면 유닉스에서 방금 잡은 잠금이 풀리므로 파일을 열지 않고 비교한다.
        if wf.file_identity != FileId::of(&path)? {
            return Err(workspace_changed_externally());
        }
        let file = staged.as_ref().ok_or(AppError::NoOpenFile)?;
        crypto::stage_encryption(&source, file, salt, &cipher)?;
        // Windows가 아니면 열린 파일도 교체할 수 있으므로 잠금을 쥔 채 교체한다. 실패하면 원본은 그대로다.
        #[cfg(not(windows))]
        staged.take().ok_or(AppError::NoOpenFile)?.publish()?;
        // 원본에는 쓴 것이 없으므로 트랜잭션은 되돌리며 닫는다.
        drop(source);
    }

    // Windows는 열린 DB를 교체할 수 없어 연결을 닫은 뒤 교체한다. 이때 다른 PC가 파일을 열고 있으면
    // 그쪽 핸들이 교체를 막으므로 변경이 사라지지 않는다. 실패하면 기존 파일에 다시 연결한다.
    drop(guard.take());
    let published = staged.map_or(Ok(()), StagedFile::publish);
    let mut next = reopen_after_replace(path, published.is_ok())?;
    let verification = if published.is_ok() {
        crypto::verify_key(&next.conn, &cipher)
    } else {
        Ok(false)
    };
    if matches!(verification, Ok(true)) {
        next.cipher = Some(cipher);
    }
    *guard = Some(next);
    published?;
    if !verification? {
        return Err(AppError::Crypto(
            "저장한 파일의 비밀번호를 확인하지 못했습니다. 다시 열어 주세요.".into(),
        ));
    }
    workspace_info(guard.as_ref().ok_or(AppError::NoOpenFile)?)
}

/// 작업 파일을 다시 연다. 교체에 실패했을 때도 원래 파일을 다시 열기 위해 호출한다. 다시 열지 못하면 이미 닫힌 상태이므로
/// 프런트엔드가 화면을 정리하도록 `FileClosed`로 알린다.
fn reopen_after_replace(path: PathBuf, replaced: bool) -> AppResult<WorkFile> {
    db::open_existing(&path)
        .and_then(|(conn, outcome)| WorkFile::new(path, conn, outcome.read_only))
        .map_err(|e| {
            let done = if replaced {
                "암호는 설정되었지만"
            } else {
                "암호를 설정하지 못했고"
            };
            AppError::FileClosed(format!(
                "{done} 작업 파일을 다시 열지 못해 닫았습니다. 파일을 다시 열어 주세요. ({e})"
            ))
        })
}

fn workspace_changed_externally() -> AppError {
    AppError::InvalidInput("다른 곳에서 작업 파일이 바뀌었습니다. 다시 열어 주세요.".into())
}

/// 암호 해제: 비밀번호를 다시 확인한 뒤 모든 대상 칸을 한꺼번에 복호화한다.
#[tauri::command]
pub async fn disable_encryption(
    state: State<'_, AppState>,
    password: String,
) -> AppResult<WorkspaceInfo> {
    let (path, header) =
        state.with_writable(|wf| Ok((wf.path.clone(), crypto::required_header(&wf.conn)?)))?;
    let cipher = crypto::unlock(&header, &password)?;
    state.with_writable(|wf| {
        same_file(wf, &path)?;
        crypto::disable(&mut wf.conn, &cipher)?;
        wf.encrypted = false;
        wf.cipher = None;
        workspace_info(wf)
    })
}

/// 암호 변경: 현재 비밀번호를 확인하고 새 비밀번호(새 salt)로 모든 자료를 다시 암호화한다.
#[tauri::command]
pub async fn change_password(
    state: State<'_, AppState>,
    current: String,
    new_password: String,
) -> AppResult<WorkspaceInfo> {
    if current == new_password {
        return Err(AppError::InvalidInput(
            "새 비밀번호가 지금 비밀번호와 같습니다.".into(),
        ));
    }
    let (path, header) =
        state.with_writable(|wf| Ok((wf.path.clone(), crypto::required_header(&wf.conn)?)))?;
    // 지금 비밀번호 확인과 새 키 계산은 DB 잠금 밖에서 한다.
    let current_cipher = crypto::unlock(&header, &current)?;
    let (salt, new_cipher) = crypto::prepare_new_key(&new_password)?;
    state.with_writable(|wf| {
        same_file(wf, &path)?;
        crypto::change_password(&mut wf.conn, &current_cipher, &salt, &new_cipher)?;
        wf.cipher = Some(new_cipher);
        workspace_info(wf)
    })
}

// ───────────── 운영체제 연동(M8) ─────────────

/// 더블클릭·끌어다 놓기(아이콘)·두 번째 실행으로 받은 `.mix` 경로를 한 번만 꺼내 준다.
#[tauri::command]
pub async fn take_launch_file(state: State<'_, AppState>) -> AppResult<Option<String>> {
    let mut p = lock(&state.pending_open)?;
    Ok(p.take().map(|p| p.to_string_lossy().to_string()))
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

#[cfg(test)]
mod tests {
    use super::*;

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

    /// 학생 없이 파일 교체 절차만 확인한다.
    fn create_workspace(state: &AppState, path: &Path, title: &str) -> AppResult<CreateResult> {
        create_workspace_with(
            state,
            path,
            title,
            |_| Ok(()),
            StagedFile::publish,
            open_created,
        )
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

    #[test]
    fn failed_create_keeps_the_open_file_and_its_key() {
        let (dir, path, state) = unlocked_state();
        let before = open_file_summary(&state);
        let target = dir.path().join("없는 폴더").join("새.mix");
        assert!(create_workspace(&state, &target, "새").is_err());
        assert_eq!(open_file_summary(&state), before);
        assert_eq!(before.0, path);
        assert!(!before.2 && before.3 == 240);
    }

    #[cfg(unix)]
    #[test]
    fn unwritable_staging_directory_keeps_the_open_session() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, path, state) = unlocked_state();
        let before = open_file_summary(&state);
        let mode = |m| std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m));
        mode(0o555).unwrap();
        let result = create_workspace(&state, &path, "새");
        mode(0o755).unwrap();
        assert!(result.is_err());
        assert_eq!(open_file_summary(&state), before);
    }

    #[test]
    fn failed_replace_of_the_open_file_reopens_it_with_the_same_key() {
        let (_dir, path, state) = unlocked_state();
        let (_, session, _, _) = open_file_summary(&state);
        let original = std::fs::read(&path).unwrap();
        let result = create_workspace_with(
            &state,
            &path,
            "새",
            |_| Ok(()),
            |_| Err(AppError::Other("교체 실패".into())),
            open_created,
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(result.is_err());
        let (reopened, next_session, locked, students) = open_file_summary(&state);
        assert_eq!(reopened, path);
        assert_ne!(next_session, session, "닫았다가 다시 열었으므로 새 세션");
        assert!(!locked, "같은 키로 다시 열려 비밀번호를 다시 묻지 않는다");
        assert_eq!(students, 240, "기존 파일 내용은 그대로");
    }

    #[test]
    fn failed_staged_validation_preserves_disk_and_session() {
        let (_dir, path, state) = unlocked_state();
        let before = open_file_summary(&state);
        let original = std::fs::read(&path).unwrap();
        let result = create_workspace_with(
            &state,
            &path,
            "새",
            |_| Ok(()),
            StagedFile::publish,
            |temp| {
                assert_ne!(temp, path);
                let (_, wf) = open_created(temp)?;
                wf.conn.execute("DELETE FROM meta", [])?;
                Ok((workspace_info(&wf)?, wf))
            },
        );
        assert!(matches!(result, Err(AppError::Db(_))));
        assert_eq!(open_file_summary(&state), before);
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn failed_reopen_after_create_reports_committed_database() {
        let (dir, path, state) = unlocked_state();
        let before = open_file_summary(&state);
        for target in [dir.path().join("다른.mix"), path.clone()] {
            let result = create_workspace_with(
                &state,
                &target,
                "새",
                |_| Ok(()),
                StagedFile::publish,
                |p| {
                    if p == target {
                        return Err(AppError::Other("재열기 실패".into()));
                    }
                    open_created(p)
                },
            )
            .unwrap();
            assert!(
                matches!(result, CreateResult::Saved { path, warning } if Path::new(&path) == target && warning.contains("재열기 실패"))
            );
            if target == path {
                assert!(state.lock_file().unwrap().is_none());
            } else {
                assert_eq!(open_file_summary(&state), before);
            }
            let (info, _) = open_created(&target).unwrap();
            assert_eq!(info.title, "새");
            assert!(!info.encrypted && info.student_count == 0);
        }
    }

    #[test]
    fn creating_over_the_open_file_replaces_it() {
        let (_dir, path, state) = unlocked_state();
        let CreateResult::Opened { workspace: info } =
            create_workspace(&state, &path, "새").unwrap()
        else {
            panic!("새 파일 열기 실패")
        };
        assert!(!info.encrypted && info.student_count == 0);
        let (opened, _, locked, students) = open_file_summary(&state);
        assert_eq!(opened, path);
        assert!(!locked && students == 0);
    }

    #[test]
    fn creating_elsewhere_switches_to_the_new_file() {
        let (dir, _path, state) = unlocked_state();
        let target = dir.path().join("새.mix");
        create_workspace(&state, &target, "새").unwrap();
        let (opened, _, locked, students) = open_file_summary(&state);
        assert_eq!(opened, target);
        assert!(!locked && students == 0);
    }

    fn encryption_state(path: &Path) -> (AppState, u64) {
        let conn = db::open_existing(path).unwrap().0;
        let wf = WorkFile::new(path.to_path_buf(), conn, false).unwrap();
        let generation = wf.roster_generation;
        let state = AppState {
            file: Mutex::new(Some(wf)),
            ..AppState::default()
        };
        (state, generation)
    }

    #[test]
    fn encryption_does_not_replace_while_another_connection_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("작업.mix");
        drop(db::create_new(&path, "작업").unwrap());
        let other = db::open_existing(&path).unwrap().0;
        let (state, generation) = encryption_state(&path);

        // 다른 연결이 쓰기 트랜잭션을 쥐고 있으면 배타 잠금을 얻지 못해 교체하지 않는다.
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (salt, cipher) = crypto::prepare_new_key(TEST_PASSWORD).unwrap();
        let result = enable_workspace_encryption(&state, path.clone(), generation, &salt, cipher);
        assert!(
            matches!(&result, Err(AppError::Db(e)) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)),
            "잠금 대기 실패여야 합니다"
        );
        other.execute_batch("ROLLBACK").unwrap();
        state.close();
        let (conn, _) = db::open_existing(&path).unwrap();
        assert!(!WorkFile::new(path, conn, false).unwrap().encrypted);
    }

    #[test]
    fn previews_from_another_open_session_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("세션.mix");
        drop(db::create_new(&path, "세션").unwrap());
        let open = || WorkFile::new(path.clone(), db::open_existing(&path).unwrap().0, false);
        let first = open().unwrap();
        let second = open().unwrap();
        // 같은 파일을 다시 열어도 세션은 바뀐다.
        assert_ne!(first.session_id, second.session_id);
        assert_eq!(
            workspace_info(&second).unwrap().session_id,
            second.session_id
        );
        assert!(ensure_session(&second, second.session_id, "").is_ok());
        let Err(err) = ensure_session(&second, first.session_id, "PDF를 다시 불러와 주세요.")
        else {
            panic!("다른 세션의 미리보기는 거부해야 합니다.");
        };
        assert!(err.to_string().contains("PDF를 다시"), "{err}");
    }

    #[test]
    fn creates_a_work_file_for_the_chosen_grade() {
        let dir = tempfile::tempdir().unwrap();
        let xlsx = dir.path().join("두 학년.xlsx");
        std::fs::write(&xlsx, crate::test_support::two_grade_bytes()).unwrap();
        let preview = preview_xlsx_file(&xlsx).unwrap();
        assert_eq!(preview.grades.len(), 2);
        let source = |grade: &str, sha256: &str| XlsxSource {
            path: xlsx.to_string_lossy().into_owned(),
            sha256: sha256.into(),
            grade: grade.into(),
        };
        let state = AppState::default();
        let path = dir.path().join("3학년.mix");

        // 확인한 뒤 바뀐 XLSX나 없는 학년이면 파일을 만들지 않는다.
        for bad in [
            source("3학년", "다른 해시"),
            source("1학년", &preview.sha256),
        ] {
            assert!(create_from_xlsx(&state, &path, "3학년", &bad).is_err());
            assert!(!path.exists() && state.lock_file().unwrap().is_none());
        }

        let created =
            create_from_xlsx(&state, &path, "3학년", &source("3학년", &preview.sha256)).unwrap();
        assert_eq!(created.report.imported, 120);
        // 화면이 기대하는 모양: status·workspace·report가 한 단계에 있다.
        let json = serde_json::to_value(&created).unwrap();
        assert_eq!(json["status"], "opened");
        assert_eq!(json["workspace"]["targetGrade"], "3학년");
        assert_eq!(json["report"]["otherGrades"][0]["grade"], "2학년");
        let (opened, _, locked, students) = open_file_summary(&state);
        assert_eq!((opened, locked, students), (path, false, 120));
    }

    #[test]
    fn failed_import_leaves_no_file_and_keeps_the_open_one() {
        let (dir, _, state) = unlocked_state();
        let before = open_file_summary(&state);
        let target = dir.path().join("새.mix");
        let result = create_workspace_with(
            &state,
            &target,
            "새",
            |_| Err(AppError::Other("가져오기 실패".into())),
            StagedFile::publish,
            open_created,
        );
        assert!(result.is_err() && !target.exists());
        assert_eq!(open_file_summary(&state), before);
    }

    #[test]
    fn merge_file_asks_for_its_password_and_rejects_the_open_file() {
        use crate::test_support::grade_db;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("2.mix");
        let wf = WorkFile::new(path.clone(), grade_db(dir.path(), "2.mix", "2학년"), false);
        let wf = wf.unwrap();
        let session = wf.session_id;
        let state = AppState {
            file: Mutex::new(Some(wf)),
            ..AppState::default()
        };
        let mut third = grade_db(dir.path(), "3.mix", "3학년");
        let (salt, cipher) = crypto::prepare_new_key(TEST_PASSWORD).unwrap();
        crypto::enable(&mut third, &salt, &cipher).unwrap();
        drop(third);

        let third = dir.path().join("3.mix");
        let check = |path: &Path, password: Option<&str>| {
            let file = MergeFile {
                path: path.to_string_lossy().into_owned(),
                password: password.map(str::to_string),
            };
            check_merge(&state, session, &file)
        };
        assert!(matches!(check(&third, None), Err(AppError::Locked)));
        assert!(matches!(
            check(&third, Some("틀린 비밀번호")),
            Err(AppError::WrongPassword)
        ));
        let found = check(&third, Some(TEST_PASSWORD)).unwrap();
        assert_eq!((found[0].grade.as_str(), found[0].students), ("3학년", 120));
        assert!(matches!(check(&path, None), Err(AppError::InvalidInput(_))));
    }

    #[test]
    fn pdf_preview_can_only_be_applied_to_the_bytes_it_displayed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("selected.pdf");
        let original = include_bytes!("../../tests/fixtures/sample.pdf");
        std::fs::write(&path, original).unwrap();
        let preview = pdf_preview(&path).unwrap();
        let (hash, bytes) = preview.split_at(64);
        let hash = std::str::from_utf8(hash).unwrap();
        assert_eq!(bytes, original);
        assert_eq!(read_reviewed_pdf(&path, hash).unwrap(), bytes);

        let mut replacement = original.to_vec();
        let last = replacement.last_mut().unwrap();
        *last ^= 1;
        std::fs::write(&path, replacement).unwrap();
        assert!(matches!(
            read_reviewed_pdf(&path, hash),
            Err(AppError::InvalidInput(_))
        ));
    }

    fn reading_change(from: Option<&str>, to: &str) -> ChangeSet {
        ChangeSet {
            action: "set_reading".into(),
            label: to.into(),
            students: vec![],
            gaps: vec![],
            numbering: vec![],
            readings: vec![changes::ReadingChange {
                student_id: 1,
                from: from.map(str::to_owned),
                to: Some(to.into()),
            }],
        }
    }

    #[test]
    fn conditional_undo_only_reverts_the_change_returned_for_that_session() {
        let (dir, conn) = crate::test_support::sample_db();
        let path = dir.path().join("t.mix");
        let wf = WorkFile::new(path.clone(), conn, false).unwrap();
        let session = wf.session_id;
        let state = AppState {
            file: Mutex::new(Some(wf)),
            ..AppState::default()
        };
        let first = apply_board_change(&state, session, &reading_change(None, "가람"))
            .unwrap()
            .unwrap();
        let second_change = reading_change(Some("가람"), "나래");
        let second = apply_board_change(&state, session, &second_change)
            .unwrap()
            .unwrap();
        assert_eq!(undo_board_change(&state, Some(first)).unwrap(), None);
        assert_eq!(
            undo_board_change(&state, Some(second)).unwrap().as_deref(),
            Some("나래")
        );
        assert_eq!(undo_board_change(&state, Some(first)).unwrap(), None);

        // 다시 적용하며 이전 이력 ID를 재사용해도 이전 알림은 무효다.
        let third = apply_board_change(&state, session, &second_change)
            .unwrap()
            .unwrap();
        assert_eq!(undo_board_change(&state, Some(second)).unwrap(), None);
        assert_eq!(
            undo_board_change(&state, Some(third)).unwrap().as_deref(),
            Some("나래")
        );

        let (conn, _) = db::open_existing(&path).unwrap();
        let next = WorkFile::new(path, conn, false).unwrap();
        let next_session = next.session_id;
        *state.lock_file().unwrap() = Some(next);
        assert!(matches!(
            apply_board_change(&state, session, &second_change),
            Err(AppError::InvalidInput(_))
        ));
        let fourth = apply_board_change(&state, next_session, &second_change)
            .unwrap()
            .unwrap();
        assert_eq!(undo_board_change(&state, Some(third)).unwrap(), None);
        assert_eq!(
            undo_board_change(&state, Some(fourth)).unwrap().as_deref(),
            Some("나래")
        );
    }

    #[test]
    fn conditional_undo_rejects_a_history_id_reused_by_another_connection() {
        let (dir, conn) = crate::test_support::sample_db();
        let path = dir.path().join("t.mix");
        let (mut other, _) = db::open_existing(&path).unwrap();
        let wf = WorkFile::new(path, conn, false).unwrap();
        let session = wf.session_id;
        let state = AppState {
            file: Mutex::new(Some(wf)),
            ..AppState::default()
        };
        let receipt = apply_board_change(&state, session, &reading_change(None, "가람"))
            .unwrap()
            .unwrap();

        assert_eq!(
            changes::undo(&mut other, crypto::PLAIN).unwrap().as_deref(),
            Some("가람")
        );
        changes::apply_change(&mut other, crypto::PLAIN, &reading_change(None, "나래")).unwrap();

        assert_eq!(undo_board_change(&state, Some(receipt)).unwrap(), None);
        let recent = changes::history(&other, crypto::PLAIN, 2).unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].id, 1);
        assert_eq!(recent[0].label, "나래");
        assert!(!recent[0].undone);
        assert_eq!(
            undo_board_change(&state, None).unwrap().as_deref(),
            Some("나래")
        );
    }

    #[test]
    fn failed_reopen_after_replace_reports_a_closed_file() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("사라진 파일.mix");
        let Err(AppError::FileClosed(message)) = reopen_after_replace(missing.clone(), true) else {
            panic!("다시 열지 못하면 닫힌 파일로 알려야 합니다.");
        };
        assert!(message.contains("암호는 설정되었지만"), "{message}");
        let Err(err) = reopen_after_replace(missing, false) else {
            panic!("다시 열지 못하면 오류여야 합니다.");
        };
        assert_eq!(err.code(), "file_closed");
        assert!(err.to_string().contains("암호를 설정하지 못했고"));
    }

    #[test]
    fn enabling_workspace_encryption_keeps_the_work_file_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("새 작업.mix");
        let conn = db::create_new(&path, "새 작업").unwrap();
        let wf = WorkFile::new(path.clone(), conn, false).unwrap();
        let generation = wf.roster_generation;
        let state = AppState {
            file: Mutex::new(Some(wf)),
            ..AppState::default()
        };
        let (salt, cipher) = crypto::prepare_new_key(TEST_PASSWORD).unwrap();
        let info =
            enable_workspace_encryption(&state, path.clone(), generation, &salt, cipher).unwrap();
        assert!(info.encrypted && !info.locked);
        assert_eq!(info.title, "새 작업");
        state.close();

        let (conn, _) = db::open_existing(&path).unwrap();
        assert!(WorkFile::new(path, conn, false).unwrap().locked());
    }

    #[test]
    fn workspace_snapshot_reads_history_details_only_when_requested() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.mix");
        let conn = db::create_new(&path, "t").unwrap();
        let payload =
            r#"{"action":"move","label":"반 이동","students":[],"gaps":[],"numbering":[]}"#;
        conn.execute(
            "INSERT INTO change_log (id, seq, action, payload, undone, created_at)
             VALUES (1, 1, 'move', ?1, 0, '2026-01-01')",
            [payload],
        )
        .unwrap();
        let state = AppState::default();
        *state.file.lock().unwrap() = Some(WorkFile::new(path, conn, false).unwrap());

        let board = workspace_snapshot(&state, false, None)
            .unwrap()
            .unwrap()
            .board
            .unwrap();
        assert!(board.history.is_none());
        assert!(board.can_undo && !board.can_redo);

        let board = workspace_snapshot(&state, true, None)
            .unwrap()
            .unwrap()
            .board
            .unwrap();
        assert_eq!(board.history.unwrap()[0].label, "반 이동");
        state
            .with_file(|wf| {
                wf.conn.execute(
                    "UPDATE change_log SET payload = 'invalid JSON', undone = 1 WHERE id = 1",
                    [],
                )?;
                Ok(())
            })
            .unwrap();

        let board = workspace_snapshot(&state, false, None)
            .unwrap()
            .unwrap()
            .board
            .unwrap();
        assert!(board.history.is_none());
        assert!(!board.can_undo && board.can_redo);
        assert!(workspace_snapshot(&state, true, None).is_err());
    }

    #[test]
    fn workspace_snapshot_reuses_roster_for_placement_edits_until_other_data_changes() {
        let (_dir, path, state) = locked_state();
        state
            .with_file_even_locked(|wf| {
                let header = crypto::header(&wf.conn)?.unwrap();
                wf.cipher = Some(crypto::unlock(&header, TEST_PASSWORD)?);
                Ok(())
            })
            .unwrap();
        let initial = workspace_snapshot(&state, false, None).unwrap().unwrap();
        let version = initial.roster_version.as_deref();
        let students = initial.board.unwrap().students.unwrap();
        let student = students.iter().find(|s| s.name == "GRACE BRIAR").unwrap();
        let id = student.id;
        let reading = ChangeSet {
            action: "set_reading".into(),
            label: "한글 표기".into(),
            students: vec![],
            gaps: vec![],
            numbering: vec![],
            readings: vec![changes::ReadingChange {
                student_id: id,
                from: student.sort_name.clone(),
                to: Some("그레이스".into()),
            }],
        };
        state
            .with_writable_file(|wf| changes::apply_change(&mut wf.conn, codec!(wf), &reading))
            .unwrap();
        let snapshot = workspace_snapshot(&state, true, version).unwrap().unwrap();
        assert_eq!(snapshot.roster_version.as_deref(), version);
        let board = snapshot.board.unwrap();
        assert!(board.students.is_none());
        let places = board.student_placements.unwrap();
        assert_eq!(places.len(), students.len());
        assert_eq!(
            places.iter().find(|p| p.0 == id).unwrap().3.as_deref(),
            Some("그레이스")
        );
        assert!(board.can_undo && !board.can_redo);
        assert_eq!(board.history.unwrap()[0].label, "한글 표기");

        state
            .with_writable_file(|wf| changes::undo(&mut wf.conn, codec!(wf)))
            .unwrap();
        let board = workspace_snapshot(&state, false, version)
            .unwrap()
            .unwrap()
            .board
            .unwrap();
        assert_eq!(
            board
                .student_placements
                .unwrap()
                .into_iter()
                .find(|p| p.0 == id)
                .unwrap()
                .3,
            student.sort_name
        );
        assert!(!board.can_undo && board.can_redo);

        state
            .with_writable(|wf| board::set_memo(&wf.conn, codec!(wf), id, Some("메모".into())))
            .unwrap();
        let snapshot = workspace_snapshot(&state, false, version).unwrap().unwrap();
        assert_ne!(snapshot.roster_version.as_deref(), version);
        let list = snapshot.board.unwrap().students.unwrap();
        assert_eq!(
            list.iter().find(|s| s.id == id).unwrap().memo.as_deref(),
            Some("메모")
        );

        Connection::open(path)
            .unwrap()
            .execute("UPDATE student SET gender = '남' WHERE id = ?1", [id])
            .unwrap();
        let fresh = workspace_snapshot(&state, false, snapshot.roster_version.as_deref())
            .unwrap()
            .unwrap();
        assert_ne!(fresh.roster_version, snapshot.roster_version);
        let list = fresh.board.unwrap().students.unwrap();
        assert_eq!(
            list.iter().find(|s| s.id == id).unwrap().gender.as_deref(),
            Some("남")
        );
    }

    #[test]
    fn locked_file_refuses_every_data_command_until_unlocked() {
        let (_d, _p, state) = locked_state();
        // 잠긴 동안: 일반 동작은 모두 Locked
        assert!(matches!(state.with_file(|_| Ok(())), Err(AppError::Locked)));
        assert!(matches!(
            state.with_writable(|_| Ok(())),
            Err(AppError::Locked)
        ));
        // 화면이 잠김을 알 수 있도록 정보는 읽힌다(학생 자료는 없음)
        let snapshot = workspace_snapshot(&state, true, None).unwrap().unwrap();
        assert!(snapshot.board.is_none());
        let info = snapshot.workspace;
        assert!(info.encrypted && info.locked);
        assert_eq!(info.student_count, 240);
        assert_eq!(info.xlsx_file_name.as_deref(), Some("sample.xlsx"));

        // 비밀번호로 연 뒤에는 동작하고 자료가 읽힌다
        let header = state
            .with_file_even_locked(|wf| Ok(crypto::header(&wf.conn)?.unwrap()))
            .unwrap();
        assert!(matches!(
            crypto::unlock(&header, "틀린-비밀번호-입니다"),
            Err(AppError::WrongPassword)
        ));
        let cipher = crypto::unlock(&header, TEST_PASSWORD).unwrap();
        state
            .with_file_even_locked(|wf| {
                wf.cipher = Some(cipher);
                Ok(())
            })
            .unwrap();
        let students = state
            .with_file(|wf| roster::list_students(&wf.conn, codec!(wf)))
            .unwrap();
        assert_eq!(students.len(), 240);
        assert!(students.iter().any(|s| s.name == "GRACE BRIAR"));
        let snapshot = workspace_snapshot(&state, true, None).unwrap().unwrap();
        assert_eq!(snapshot.board.unwrap().students.unwrap().len(), 240);
        assert!(snapshot.workspace.encrypted && !snapshot.workspace.locked);
    }

    #[test]
    fn closing_drops_the_key_and_reopening_locks_again() {
        let (_d, path, state) = locked_state();
        let header = state
            .with_file_even_locked(|wf| Ok(crypto::header(&wf.conn)?.unwrap()))
            .unwrap();
        let cipher = crypto::unlock(&header, TEST_PASSWORD).unwrap();
        state
            .with_file_even_locked(|wf| {
                wf.cipher = Some(cipher);
                Ok(())
            })
            .unwrap();
        state.close();
        assert!(matches!(
            state.with_file(|_| Ok(())),
            Err(AppError::NoOpenFile)
        ));
        // 다시 열면 키 없이 시작한다(잠김)
        let (conn, _) = db::open_existing(&path).unwrap();
        *state.file.lock().unwrap() = Some(WorkFile::new(path.clone(), conn, false).unwrap());
        assert!(matches!(state.with_file(|_| Ok(())), Err(AppError::Locked)));
    }

    #[test]
    fn read_only_encrypted_file_can_be_unlocked_but_not_changed() {
        let (_d, path, state) = locked_state();
        state.close();
        let conn =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        *state.file.lock().unwrap() = Some(WorkFile::new(path.clone(), conn, true).unwrap());
        let header = state
            .with_file_even_locked(|wf| Ok(crypto::header(&wf.conn)?.unwrap()))
            .unwrap();
        let cipher = crypto::unlock(&header, TEST_PASSWORD).unwrap();
        state
            .with_file_even_locked(|wf| {
                wf.cipher = Some(cipher);
                Ok(())
            })
            .unwrap();
        // 읽기는 되고, 바꾸는 동작은 ReadOnly
        assert_eq!(
            state
                .with_file(|wf| roster::list_students(&wf.conn, codec!(wf)))
                .unwrap()
                .len(),
            240
        );
        assert!(matches!(
            state.with_writable(|_| Ok(())),
            Err(AppError::ReadOnly)
        ));
    }

    #[test]
    fn copying_work_file_rejects_another_path_to_the_same_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.mix");
        let conn = db::create_new(&path, "t").unwrap();
        let wf = WorkFile::new(path.clone(), conn, false).unwrap();
        let subdir = dir.path().join("subdir");
        std::fs::create_dir(&subdir).unwrap();
        let alternate_path = subdir.join("..").join("original.mix");
        assert_ne!(path, alternate_path);

        assert!(matches!(
            wf.copy_to(&alternate_path),
            Err(AppError::InvalidInput(_))
        ));
        let case_variant = path.with_file_name("ORIGINAL.mix");
        if case_variant.exists() {
            assert!(matches!(
                wf.copy_to(&case_variant),
                Err(AppError::InvalidInput(_))
            ));
        }
        let backup = dir.path().join("backup.mix");
        wf.copy_to(&backup).unwrap();
        assert!(backup.is_file());
    }

    #[test]
    fn save_as_switches_files_only_after_copy_succeeds_and_keeps_the_key() {
        let (dir, path, state) = locked_state();
        state
            .with_file_even_locked(|wf| {
                let header = crypto::header(&wf.conn)?.unwrap();
                wf.cipher = Some(crypto::unlock(&header, TEST_PASSWORD)?);
                // 예전 버전이 남긴 동시 열기 표시(PC 이름)
                wf.conn
                    .execute("UPDATE meta SET opened_by = 'test' WHERE id = 1", [])?;
                Ok(())
            })
            .unwrap();

        let invalid = dir.path().join("no-such-directory").join("copy.mix");
        assert!(state.with_file(|wf| wf.save_as(&invalid)).is_err());
        assert_eq!(state.with_file(|wf| Ok(wf.path.clone())).unwrap(), path);

        let target = dir.path().join("copy.mix");
        let info = state.with_file(|wf| wf.save_as(&target)).unwrap();
        assert!(info.encrypted && !info.locked);
        assert_eq!(state.with_file(|wf| Ok(wf.path.clone())).unwrap(), target);
        let snapshot = workspace_snapshot(&state, true, None).unwrap().unwrap();
        assert_eq!(snapshot.board.unwrap().students.unwrap().len(), 240);

        // 새 파일에는 예전 동시 열기 표시가 따라가지 않는다.
        let opened_by: Option<String> = state
            .with_file(|wf| {
                Ok(wf
                    .conn
                    .query_row("SELECT opened_by FROM meta WHERE id = 1", [], |r| r.get(0))?)
            })
            .unwrap();
        assert!(opened_by.is_none());
    }
}
