//! 작업 파일의 연결, 세션, 잠금을 소유한다. 명령은 세션을 검증하는 작업 함수만 호출한다.
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::changes::{self, HistoryCache};
use crate::crypto::{self, Cipher};
use crate::error::{AppError, AppResult};
use crate::paths::{FileId, is_same_file};

static NEXT_ROSTER_GENERATION: AtomicU64 = AtomicU64::new(1);
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

struct WorkFile {
    path: PathBuf,
    /// 연 파일의 식별값. 경로의 파일이 바뀌었는지 비교한다(잠금을 풀지 않도록 파일을 열지 않는다).
    file_identity: FileId,
    /// 파일을 열 때마다 새로 정한다. 다른 파일에서 만든 미리보기(PDF 매핑 등)를 거부하는 데 쓴다.
    session_id: u64,
    conn: Connection,
    read_only: bool,
    /// 암호가 걸린 파일인지(meta에 salt가 있음)
    encrypted: bool,
    /// 비밀번호로 만든 키. 파일을 연 동안만 메모리에 두고, 닫으면 버린다(키 내용은 지워짐).
    cipher: Option<Cipher>,
    /// 보드를 다시 읽을 때 이력 복호화·파싱을 줄이는 캐시. 파일을 닫으면 함께 버린다.
    history_cache: HistoryCache,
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
}

/// 열린 파일의 부호기. `wf.conn`을 따로 빌릴 수 있도록 필드만 빌린다.
macro_rules! codec {
    ($wf:expr) => {
        $crate::crypto::Codec($wf.cipher.as_ref())
    };
}

fn lock<T>(mutex: &Mutex<T>) -> AppResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| AppError::Other("내부 잠금 오류".into()))
}

#[derive(Default)]
pub struct AppState {
    file: Mutex<Option<WorkFile>>,
    /// 실행 인자·더블클릭·두 번째 실행으로 받은, 화면이 아직 열지 않은 `.mix` 경로
    pending_open: Mutex<Option<PathBuf>>,
}

impl AppState {
    /// 열 파일을 맡겨 둔다(화면이 `take_launch_file`로 가져감).
    pub fn request_open(&self, path: PathBuf) {
        if let Ok(mut p) = self.pending_open.lock() {
            *p = Some(path);
        }
    }

    pub fn take_launch_file(&self) -> AppResult<Option<PathBuf>> {
        Ok(lock(&self.pending_open)?.take())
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

    // 검사와 작업은 같은 잠금 안에서 실행한다. 같은 경로를 다시 열어도 세션이 다르다.
    fn with_session<T>(
        &self,
        session_id: u64,
        f: impl FnOnce(&mut WorkFile) -> AppResult<T>,
    ) -> AppResult<T> {
        self.with_file(|wf| {
            ensure_session(wf, session_id, "작업을 다시 시도해 주세요.")?;
            f(wf)
        })
    }

    /// 배치 외 학생 자료를 바꿀 수 있는 쓰기 경로.
    fn with_writable<T>(
        &self,
        session_id: u64,
        f: impl FnOnce(&mut WorkFile) -> AppResult<T>,
    ) -> AppResult<T> {
        self.with_writable_file(session_id, |wf| {
            wf.invalidate_roster();
            f(wf)
        })
    }

    /// 로스터 버전을 자동으로 갱신하지 않는 쓰기 경로.
    fn with_writable_file<T>(
        &self,
        session_id: u64,
        f: impl FnOnce(&mut WorkFile) -> AppResult<T>,
    ) -> AppResult<T> {
        self.with_session(session_id, |wf| {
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

    /// 그 세션이 열려 있을 때만 닫는다. 그 사이 연 다른 파일은 건드리지 않는다.
    pub(crate) fn close_session(&self, session_id: u64) -> AppResult<()> {
        self.lock_file()?.take_if(|wf| wf.session_id == session_id);
        Ok(())
    }
}

/// 동작을 시작한 작업 파일 세션과 지금 열린 세션이 같은지 확인한다.
fn ensure_session(wf: &WorkFile, session_id: u64, retry: &str) -> AppResult<()> {
    if wf.session_id != session_id {
        return Err(AppError::InvalidInput(format!(
            "작업 파일이 바뀌었습니다. {retry}"
        )));
    }
    Ok(())
}

fn workspace_changed_externally() -> AppError {
    AppError::InvalidInput("다른 곳에서 작업 파일이 바뀌었습니다. 다시 열어 주세요.".into())
}

pub(crate) mod editing;
pub(crate) mod lifecycle;
pub(crate) mod security;
pub(crate) mod snapshot;
pub(crate) mod transfer;

#[cfg(test)]
mod tests;
