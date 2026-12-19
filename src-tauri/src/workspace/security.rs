//! 키 계산으로 잠금을 놓은 뒤 같은 세션인지 확인하고 암호 상태를 바꾼다.
use super::snapshot::{WorkspaceInfo, workspace_info};
use super::{AppState, WorkFile, ensure_session, workspace_changed_externally};
use crate::crypto::{self, Cipher};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::paths::{FileId, StagedFile};
use std::path::PathBuf;

/// 비밀번호를 넣어 잠긴 파일을 연다. 만든 키는 파일을 닫을 때까지 메모리에 둔다.
pub(crate) fn unlock_work_file(
    state: &AppState,
    session_id: u64,
    password: String,
) -> AppResult<WorkspaceInfo> {
    let header = state.with_file_even_locked(|wf| {
        ensure_session(wf, session_id, "다시 시도해 주세요.")?;
        if !wf.locked() {
            return Err(AppError::InvalidInput("이미 열려 있는 파일입니다.".into()));
        }
        let h = crypto::header(&wf.conn)?
            .ok_or_else(|| AppError::Crypto("암호화 설정이 없습니다.".into()))?;
        Ok(h)
    })?;
    // 키 계산(수백 밀리초)은 DB 잠금 밖에서 한다.
    let cipher = crypto::unlock(&header, &password)?;
    state.with_file_even_locked(|wf| {
        ensure_session(wf, session_id, "다시 시도해 주세요.")?;
        wf.cipher = Some(cipher);
        wf.invalidate_roster();
        workspace_info(wf)
    })
}

/// 암호 설정: 새 salt로 키를 만들고 모든 대상 칸을 한꺼번에 암호화한다.
pub(crate) fn enable_encryption(
    state: &AppState,
    session_id: u64,
    password: String,
) -> AppResult<WorkspaceInfo> {
    let (path, generation) = state.with_session(session_id, |wf| {
        if wf.read_only {
            return Err(AppError::ReadOnly);
        }
        if wf.encrypted {
            return Err(AppError::InvalidInput("이미 암호가 걸려 있습니다.".into()));
        }
        Ok((wf.path.clone(), wf.roster_generation))
    })?;
    let (salt, cipher) = crypto::prepare_new_key(&password)?;
    enable_workspace_encryption(state, session_id, path, generation, &salt, cipher)
}

pub(super) fn enable_workspace_encryption(
    state: &AppState,
    session_id: u64,
    path: PathBuf,
    generation: u64,
    salt: &[u8],
    cipher: Cipher,
) -> AppResult<WorkspaceInfo> {
    let mut guard = state.lock_file()?;
    let wf = guard.as_ref().ok_or(AppError::NoOpenFile)?;
    ensure_session(wf, session_id, "다시 시도해 주세요.")?;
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
    resume_after_replace(&mut guard, session_id, path, cipher, published)
}

/// 교체를 시도한 뒤 작업 파일에 다시 연결한다. 실패를 알릴 때는 화면이 아는 세션을 그대로 두거나
/// (교체 실패) 파일을 닫아(`FileClosed`), 화면이 모르는 세션이 열린 채 남지 않게 한다.
pub(super) fn resume_after_replace(
    file: &mut Option<WorkFile>,
    session_id: u64,
    path: PathBuf,
    cipher: Cipher,
    published: AppResult<()>,
) -> AppResult<WorkspaceInfo> {
    let mut next = reopen_after_replace(path, published.is_ok())?;
    if let Err(error) = published {
        // 원래 파일을 다시 연 것이므로 같은 세션에서 이어서 편집하거나 다시 시도할 수 있다.
        next.session_id = session_id;
        *file = Some(next);
        return Err(error);
    }
    if !matches!(crypto::verify_key(&next.conn, &cipher), Ok(true)) {
        return Err(AppError::FileClosed(
            "저장한 파일의 비밀번호를 확인하지 못해 닫았습니다. 파일을 다시 열어 주세요.".into(),
        ));
    }
    next.cipher = Some(cipher);
    let info = workspace_info(&next)?;
    *file = Some(next);
    Ok(info)
}

/// 작업 파일을 다시 연다. 교체에 실패했을 때도 원래 파일을 다시 열기 위해 호출한다. 다시 열지 못하면 이미 닫힌 상태이므로
/// 프런트엔드가 화면을 정리하도록 `FileClosed`로 알린다.
pub(super) fn reopen_after_replace(path: PathBuf, replaced: bool) -> AppResult<WorkFile> {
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

/// 암호 해제: 비밀번호를 다시 확인한 뒤 모든 대상 칸을 한꺼번에 복호화한다.
pub(crate) fn disable_encryption(
    state: &AppState,
    session_id: u64,
    password: String,
) -> AppResult<WorkspaceInfo> {
    let header = state.with_writable_file(session_id, |wf| crypto::required_header(&wf.conn))?;
    let cipher = crypto::unlock(&header, &password)?;
    state.with_writable(session_id, |wf| {
        crypto::disable(&mut wf.conn, &cipher)?;
        wf.encrypted = false;
        wf.cipher = None;
        workspace_info(wf)
    })
}

/// 암호 변경: 현재 비밀번호를 확인하고 새 비밀번호(새 salt)로 모든 자료를 다시 암호화한다.
pub(crate) fn change_password(
    state: &AppState,
    session_id: u64,
    current: String,
    new_password: String,
) -> AppResult<WorkspaceInfo> {
    if current == new_password {
        return Err(AppError::InvalidInput(
            "새 비밀번호가 지금 비밀번호와 같습니다.".into(),
        ));
    }
    let header = state.with_writable_file(session_id, |wf| crypto::required_header(&wf.conn))?;
    // 지금 비밀번호 확인과 새 키 계산은 DB 잠금 밖에서 한다.
    let current_cipher = crypto::unlock(&header, &current)?;
    let (salt, new_cipher) = crypto::prepare_new_key(&new_password)?;
    state.with_writable(session_id, |wf| {
        crypto::change_password(&mut wf.conn, &current_cipher, &salt, &new_cipher)?;
        wf.cipher = Some(new_cipher);
        workspace_info(wf)
    })
}
