use super::*;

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
        check_merge(&state, session, &file, false)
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
    let original = include_bytes!("../../../../tests/fixtures/sample.pdf");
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

fn legacy_grade(path: &Path, grade: &str) {
    use crate::xlsx_import::{apply_import, parse_roster_bytes, plan_import};
    let mut conn = Connection::open(path).unwrap();
    conn.execute_batch(include_str!("../../schema_v1.sql"))
        .unwrap();
    conn.pragma_update(None, "application_id", db::APPLICATION_ID)
        .unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    conn.execute_batch("INSERT INTO meta (id,title,app_version,created_at,updated_at) VALUES (1,'old','0.2.0','x','x')").unwrap();
    let bytes = crate::test_support::two_grade_bytes();
    let plan = plan_import("test.xlsx", grade, parse_roster_bytes(&bytes).unwrap()).unwrap();
    apply_import(&mut conn, crypto::PLAIN, "test.xlsx", &bytes, &plan).unwrap();
}

fn merge_input(path: &Path) -> MergeFile {
    MergeFile {
        path: path.to_string_lossy().into_owned(),
        password: None,
    }
}

#[test]
fn migration_rejects_invalid_workspace_and_incompatible_merge_without_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.mix");
    legacy_grade(&path, "2학년");
    let state = AppState::default();
    drop(crate::test_support::grade_db(
        dir.path(),
        "current.mix",
        "2학년",
    ));
    open(&state, &dir.path().join("current.mix"), false).unwrap();
    let current = open_file_summary(&state);
    let before = std::fs::read(&path).unwrap();
    assert!(
        matches!(check_merge(&state, current.1, &merge_input(&path), true), Err(AppError::InvalidInput(msg)) if msg.contains("같은 2학년"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE meta SET class_count=0")
        .unwrap();
    let invalid = std::fs::read(&path).unwrap();
    assert!(
        matches!(open(&state, &path, true), Err(AppError::InvalidInput(msg)) if msg.contains("반 수"))
    );
    assert_eq!(std::fs::read(&path).unwrap(), invalid);
    assert_eq!(open_file_summary(&state), current);
    assert!(!dir.path().join("old.bak.mix").exists());
}

#[test]
fn merge_consent_does_not_follow_a_replacement_file_into_export() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.mix");
    legacy_grade(&path, "3학년");
    let state = AppState::default();
    drop(crate::test_support::grade_db(
        dir.path(),
        "current.mix",
        "2학년",
    ));
    let session = open(&state, &dir.path().join("current.mix"), false)
        .unwrap()
        .workspace
        .session_id;
    let file = merge_input(&path);
    assert!(matches!(
        check_merge(&state, session, &file, false),
        Err(AppError::NeedsUpgrade)
    ));
    let grades = check_merge(&state, session, &file, true).unwrap();
    assert_eq!(grades[0].students, 120);
    drop(db::open_existing(&path).unwrap());
    std::fs::copy(dir.path().join("old.bak.mix"), &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let target = dir.path().join("out.xlsx");
    assert!(matches!(
        export_xlsx(
            &state,
            session,
            target.to_string_lossy().into_owned(),
            Some(file)
        ),
        Err(AppError::NeedsUpgrade)
    ));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!target.exists());
    assert!(!dir.path().join("old.bak2.mix").exists());
}

#[test]
fn queued_merge_upgrade_rechecks_session_after_concurrent_switch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.mix");
    legacy_grade(&path, "3학년");
    let before = std::fs::read(&path).unwrap();
    let state = AppState::default();
    drop(crate::test_support::grade_db(
        dir.path(),
        "current.mix",
        "2학년",
    ));
    let current = dir.path().join("current.mix");
    let session = open(&state, &current, false).unwrap().workspace.session_id;
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let mut guard = state.lock_file().unwrap();
        let pending = scope.spawn(|| {
            barrier.wait();
            check_merge(&state, session, &merge_input(&path), true)
        });
        barrier.wait();
        // 같은 경로를 다시 연 세션으로 교체한 뒤 대기 중인 요청을 풀어 준다.
        *guard = Some(
            WorkFile::new(
                current.clone(),
                db::open_existing(&current).unwrap().0,
                false,
            )
            .unwrap(),
        );
        drop(guard);
        assert!(
            matches!(pending.join().unwrap(), Err(AppError::InvalidInput(msg)) if msg.contains("바뀌었습니다"))
        );
    });
    assert_ne!(session_of(&state), session);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!dir.path().join("old.bak.mix").exists());
}

#[test]
fn merge_holds_session_until_migration_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.mix");
    legacy_grade(&path, "3학년");
    let state = AppState::default();
    let current = dir.path().join("current.mix");
    drop(db::create_new(&current, "current").unwrap());
    let session = open(&state, &current, false).unwrap().workspace.session_id;
    std::thread::scope(|scope| {
        let switch = with_merge_file(&state, session, &merge_input(&path), true, |_, other| {
            assert!(!other.conn.is_autocommit());
            let (send, receive) = std::sync::mpsc::channel();
            let state = &state;
            let current = &current;
            let switch = scope.spawn(move || {
                send.send(matches!(
                    state.file.try_lock(),
                    Err(std::sync::TryLockError::WouldBlock)
                ))
                .unwrap();
                open(state, current, false).unwrap().workspace.session_id
            });
            assert!(receive.recv().unwrap());
            Ok(switch)
        })
        .unwrap();
        assert_ne!(switch.join().unwrap(), session);
    });
    drop(db::open_existing(&path).unwrap());
}
