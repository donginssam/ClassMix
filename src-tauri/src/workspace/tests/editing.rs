use super::*;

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

fn reading_change(from: Option<&str>, to: &str) -> ChangeSet {
    ChangeSet {
        action: "set_reading".into(),
        label: to.into(),
        students: vec![],
        gaps: vec![],
        numbering: vec![],
        transfers: vec![],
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
    assert_eq!(
        undo_board_change(&state, session, Some(first)).unwrap(),
        None
    );
    assert_eq!(
        undo_board_change(&state, session, Some(second))
            .unwrap()
            .as_deref(),
        Some("나래")
    );
    assert_eq!(
        undo_board_change(&state, session, Some(first)).unwrap(),
        None
    );

    // 다시 적용하며 이전 이력 ID를 재사용해도 이전 알림은 무효다.
    let third = apply_board_change(&state, session, &second_change)
        .unwrap()
        .unwrap();
    assert_eq!(
        undo_board_change(&state, session, Some(second)).unwrap(),
        None
    );
    assert_eq!(
        undo_board_change(&state, session, Some(third))
            .unwrap()
            .as_deref(),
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
    assert_eq!(
        undo_board_change(&state, next_session, Some(third)).unwrap(),
        None
    );
    assert_eq!(
        undo_board_change(&state, next_session, Some(fourth))
            .unwrap()
            .as_deref(),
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

    assert_eq!(
        undo_board_change(&state, session, Some(receipt)).unwrap(),
        None
    );
    let recent = changes::history(&other, crypto::PLAIN, 2).unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].id, 1);
    assert_eq!(recent[0].label, "나래");
    assert!(!recent[0].undone);
    assert_eq!(
        undo_board_change(&state, session, None).unwrap().as_deref(),
        Some("나래")
    );
}

#[test]
fn delayed_writes_cannot_modify_reopened_session() {
    let (dir, conn) = crate::test_support::sample_db();
    let path = dir.path().join("t.mix");
    drop(conn);
    let state = AppState::default();
    let stale = open(&state, &path, false).unwrap().workspace.session_id;
    let current = open(&state, &path, false).unwrap().workspace.session_id;
    assert_ne!(stale, current);
    let change = apply_board_change(&state, current, &reading_change(None, "가람"))
        .unwrap()
        .unwrap();
    let target = dir.path().join("사본.mix");
    let original = std::fs::read(&path).unwrap();
    let generation = state.with_file(|wf| Ok(wf.roster_generation)).unwrap();
    assert!(matches!(
        set_memo(&state, stale, 1, Some("이전 세션".into())),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        save_as(&state, stale, &target),
        Err(AppError::InvalidInput(_))
    ));
    assert!(matches!(
        save_copy(&state, stale, &target),
        Err(AppError::InvalidInput(_))
    ));
    assert!(!target.exists());
    for expected in [None, Some(stale)] {
        assert!(matches!(
            create_workspace_with(
                &state,
                expected,
                &path,
                "새",
                |_| Ok(()),
                StagedFile::publish,
                open_workspace
            ),
            Err(AppError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        undo_board_change(&state, stale, None),
        Err(AppError::InvalidInput(_))
    ));
    assert_eq!(
        state.with_file(|wf| Ok(wf.roster_generation)).unwrap(),
        generation
    );
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(
        undo_board_change(&state, current, Some(change))
            .unwrap()
            .is_some()
    );
    let undone = std::fs::read(&path).unwrap();
    assert!(matches!(
        redo_board_change(&state, stale),
        Err(AppError::InvalidInput(_))
    ));
    assert_eq!(std::fs::read(&path).unwrap(), undone);
    assert!(redo_board_change(&state, current).unwrap().is_some());
}

#[test]
fn switched_file_rejects_previous_sessions_edits_before_validation_or_writes() {
    fn rejected<T>(result: AppResult<T>) {
        assert!(
            matches!(result, Err(AppError::InvalidInput(message)) if message.contains("작업 파일이 바뀌었습니다"))
        );
    }
    let (dir, conn) = crate::test_support::sample_db();
    drop(conn);
    let state = AppState::default();
    let previous = open(&state, &dir.path().join("t.mix"), false)
        .unwrap()
        .workspace
        .session_id;
    let path = dir.path().join("다른.mix");
    let SaveResult::Opened { workspace } = save_as(&state, previous, &path).unwrap() else {
        panic!("사본 열기 실패")
    };
    let before = std::fs::read(&path).unwrap();
    let version = workspace_snapshot(&state, false, None)
        .unwrap()
        .unwrap()
        .roster_version;
    rejected(set_memo(&state, previous, 1, Some("이전 파일".into())));
    rejected(create_rule(
        &state,
        previous,
        board::NewRule {
            kind: "group".into(),
            reason: None,
            members: vec![],
        },
    ));
    rejected(update_rule(&state, previous, 1, true, None));
    rejected(delete_rule(&state, previous, 1));
    rejected(resolve_twin_candidates(
        &state,
        previous,
        vec![vec![1, 2]],
        vec![],
    ));
    rejected(apply_board_change(
        &state,
        previous,
        &reading_change(None, "가람"),
    ));
    rejected(undo_board_change(&state, previous, None));
    rejected(redo_board_change(&state, previous));
    rejected(enable_encryption(&state, previous, TEST_PASSWORD.into()));
    rejected(disable_encryption(&state, previous, TEST_PASSWORD.into()));
    rejected(change_password(
        &state,
        previous,
        TEST_PASSWORD.into(),
        "새 암호".into(),
    ));
    rejected(unlock_work_file(&state, previous, TEST_PASSWORD.into()));
    let pdf = dir.path().join("학생.pdf");
    let bytes = include_bytes!("../../../../tests/fixtures/sample.pdf");
    std::fs::write(&pdf, bytes).unwrap();
    rejected(apply_pdf_mapping(
        &state,
        previous,
        pdf.to_string_lossy().into_owned(),
        db::sha256_hex(bytes),
        vec![],
        vec![],
    ));
    let output = dir.path().join("내보내기.xlsx");
    rejected(export_xlsx(
        &state,
        previous,
        output.to_string_lossy().into_owned(),
        None,
    ));
    assert!(!output.exists());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(
        workspace_snapshot(&state, false, None)
            .unwrap()
            .unwrap()
            .roster_version,
        version
    );
    set_memo(&state, workspace.session_id, 1, Some("현재 파일".into())).unwrap();
}
