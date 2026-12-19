use super::*;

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
    let result = enable_workspace_encryption(
        &state,
        session_of(&state),
        path.clone(),
        generation,
        &salt,
        cipher,
    );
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
    let info = enable_workspace_encryption(
        &state,
        session_of(&state),
        path.clone(),
        generation,
        &salt,
        cipher,
    )
    .unwrap();
    assert!(info.encrypted && !info.locked);
    assert_eq!(info.title, "새 작업");
    state.close();

    let (conn, _) = db::open_existing(&path).unwrap();
    assert!(WorkFile::new(path, conn, false).unwrap().locked());
}

#[test]
fn locked_file_refuses_every_data_command_until_unlocked() {
    let (_d, _p, state) = locked_state();
    // 잠긴 동안: 일반 동작은 모두 Locked
    assert!(matches!(state.with_file(|_| Ok(())), Err(AppError::Locked)));
    assert!(matches!(
        state.with_writable(session_of(&state), |_| Ok(())),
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
        state.with_writable(session_of(&state), |_| Ok(())),
        Err(AppError::ReadOnly)
    ));
}

#[test]
fn failed_encryption_replace_keeps_the_session_so_it_can_be_retried() {
    let (dir, conn) = crate::test_support::sample_db();
    drop(conn);
    let path = dir.path().join("t.mix");
    let (state, _) = encryption_state(&path);
    let session = session_of(&state);
    let (_, cipher) = crypto::prepare_new_key(TEST_PASSWORD).unwrap();
    {
        // Windows처럼 연결을 닫은 뒤 교체가 거부된 상황
        let mut guard = state.lock_file().unwrap();
        drop(guard.take());
        let failed = Err(AppError::Other("교체 실패".into()));
        let result = resume_after_replace(&mut guard, session, path.clone(), cipher, failed);
        assert!(matches!(result, Err(AppError::Other(_))));
    }
    assert_eq!(open_file_summary(&state), (path, session, false, 240));
    set_memo(&state, session, 1, Some("이어서 편집".into())).unwrap();
    let info = enable_encryption(&state, session, TEST_PASSWORD.into()).unwrap();
    assert!(info.encrypted && !info.locked);
}

#[test]
fn unverified_encryption_replace_closes_the_file() {
    let (dir, conn) = crate::test_support::sample_db();
    drop(conn);
    let path = dir.path().join("t.mix");
    let (state, _) = encryption_state(&path);
    let session = session_of(&state);
    // 교체한 자리에 이 키로 암호화하지 않은 파일이 있다.
    let (_, cipher) = crypto::prepare_new_key(TEST_PASSWORD).unwrap();
    let mut guard = state.lock_file().unwrap();
    drop(guard.take());
    let result = resume_after_replace(&mut guard, session, path, cipher, Ok(()));
    assert!(matches!(result, Err(AppError::FileClosed(_))));
    assert!(guard.is_none());
}
