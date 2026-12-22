use super::*;

/// 학생 없이 파일 교체 절차만 확인한다.
fn create_workspace(state: &AppState, path: &Path, title: &str) -> AppResult<SaveResult> {
    create_workspace_with(
        state,
        Some(session_of(state)),
        path,
        title,
        |_| Ok(()),
        StagedFile::publish,
        open_workspace,
    )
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
        Some(session_of(&state)),
        &path,
        "새",
        |_| Ok(()),
        |_| Err(AppError::Other("교체 실패".into())),
        open_workspace,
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
        Some(session_of(&state)),
        &path,
        "새",
        |_| Ok(()),
        StagedFile::publish,
        |temp| {
            assert_ne!(temp, path);
            let (_, wf) = open_workspace(temp)?;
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
            Some(session_of(&state)),
            &target,
            "새",
            |_| Ok(()),
            StagedFile::publish,
            |p| {
                if p == target {
                    return Err(AppError::Other("재열기 실패".into()));
                }
                open_workspace(p)
            },
        )
        .unwrap();
        assert!(
            matches!(result, SaveResult::Saved { path, warning } if Path::new(&path) == target && warning.contains("재열기 실패"))
        );
        if target == path {
            assert!(state.lock_file().unwrap().is_none());
        } else {
            assert_eq!(open_file_summary(&state), before);
        }
        let (info, _) = open_workspace(&target).unwrap();
        assert_eq!(info.title, "새");
        assert!(!info.encrypted && info.student_count == 0);
    }
}

#[test]
fn creating_over_the_open_file_replaces_it() {
    let (_dir, path, state) = unlocked_state();
    let SaveResult::Opened { workspace: info } = create_workspace(&state, &path, "새").unwrap()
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
        assert!(create(&state, None, &path, &bad).is_err());
        assert!(!path.exists() && state.lock_file().unwrap().is_none());
    }

    let created = create(&state, None, &path, &source("3학년", &preview.sha256)).unwrap();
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
        Some(session_of(&state)),
        &target,
        "새",
        |_| Err(AppError::Other("가져오기 실패".into())),
        StagedFile::publish,
        open_workspace,
    );
    assert!(result.is_err() && !target.exists());
    assert_eq!(open_file_summary(&state), before);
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
fn save_as_failures_before_publish_preserve_target_and_active_file() {
    let (dir, _, state) = unlocked_state();
    let before = open_file_summary(&state);
    let target = dir.path().join("기존.mix");
    drop(db::create_new(&target, "기존").unwrap());
    let original = std::fs::read(&target).unwrap();

    // 임시 DB에서 수정 시각을 갱신할 때 실제 SQLite 쓰기 실패를 일으킨다.
    let result = state.with_session(before.1, |wf| {
        wf.save_as_with(&target, StagedFile::publish, |temp| {
            assert_ne!(temp, target);
            let copy = open_workspace(temp)?;
            copy.1.conn.execute_batch("PRAGMA query_only = ON")?;
            Ok(copy)
        })
    });
    assert!(matches!(result, Err(AppError::Db(_))));
    assert_eq!(std::fs::read(&target).unwrap(), original);
    assert_eq!(open_file_summary(&state), before);

    let result = state.with_session(before.1, |wf| {
        wf.save_as_with(
            &target,
            |_| Err(AppError::Other("교체 실패".into())),
            open_workspace,
        )
    });
    assert!(matches!(result, Err(AppError::Other(_))));
    assert_eq!(std::fs::read(&target).unwrap(), original);
    assert_eq!(open_file_summary(&state), before);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn save_as_reopen_failure_keeps_source_and_complete_encrypted_copy() {
    let (dir, _, state) = unlocked_state();
    let before = open_file_summary(&state);
    let target = dir.path().join("사본.mix");
    drop(db::create_new(&target, "기존").unwrap());
    let result = state
        .with_session(before.1, |wf| {
            wf.save_as_with(&target, StagedFile::publish, |path| {
                if path == target {
                    return Err(AppError::Other("재열기 실패".into()));
                }
                open_workspace(path)
            })
        })
        .unwrap();
    assert!(
        matches!(result, SaveResult::Saved { path, warning } if Path::new(&path) == target && warning.contains("재열기 실패"))
    );
    assert_eq!(open_file_summary(&state), before);
    let (info, copy) = open_workspace(&target).unwrap();
    assert!(info.encrypted && info.locked);
    state
        .with_session(before.1, |wf| {
            let source = roster::list_students(&wf.conn, codec!(wf))?;
            let saved = roster::list_students(&copy.conn, codec!(wf))?;
            assert_eq!(source.len(), 240);
            assert_eq!(
                serde_json::to_value(source).unwrap(),
                serde_json::to_value(saved).unwrap()
            );
            Ok(())
        })
        .unwrap();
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
    assert!(save_as(&state, session_of(&state), &invalid).is_err());
    assert_eq!(state.with_file(|wf| Ok(wf.path.clone())).unwrap(), path);

    let target = dir.path().join("copy.mix");
    let SaveResult::Opened { workspace: info } =
        save_as(&state, session_of(&state), &target).unwrap()
    else {
        panic!("사본을 열지 못함")
    };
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

#[test]
fn open_copy_save_as_and_close_keep_their_session_contract() {
    let (dir, conn) = crate::test_support::sample_db();
    drop(conn);
    let state = AppState::default();
    let original = dir.path().join("t.mix");
    let backup = dir.path().join("백업.mix");
    let next = dir.path().join("새.mix");
    state.request_open(original.clone());
    assert_eq!(state.take_launch_file().unwrap().as_ref(), Some(&original));
    assert!(state.take_launch_file().unwrap().is_none());
    let opened = open(&state, &original, false).unwrap();
    let session = opened.workspace.session_id;
    let before = open_file_summary(&state);
    assert_eq!(before.3, 240);
    assert!(open(&state, &next, false).is_err());
    assert_eq!(open_file_summary(&state), before);

    save_copy(&state, session, &backup).unwrap();
    assert_eq!(open_file_summary(&state), before);
    let saved = save_as(&state, session, &next).unwrap();
    let json = serde_json::to_value(saved).unwrap();
    let switched = session_of(&state);
    assert_ne!(session, switched);
    assert_eq!(json["status"], "opened");
    assert_eq!(json["workspace"]["sessionId"], switched);
    assert_eq!(json["workspace"]["studentCount"], 240);
    assert_eq!(open_file_summary(&state).0, next);
    let bytes = std::fs::read(&backup).unwrap();
    assert!(save_as(&state, session, &backup).is_err());
    assert_eq!(std::fs::read(&backup).unwrap(), bytes);
    state.close();
    assert!(workspace_snapshot(&state, true, None).unwrap().is_none());
    assert!(matches!(
        save_copy(&state, switched, &backup),
        Err(AppError::NoOpenFile)
    ));
    assert_eq!(
        open(&state, &backup, false)
            .unwrap()
            .workspace
            .student_count,
        240
    );
}

#[test]
fn closing_an_unreadable_session_allows_creating_from_the_start_screen() {
    let (dir, _, state) = unlocked_state();
    let session = session_of(&state);
    state
        .with_file(|wf| {
            wf.conn
                .execute("UPDATE student SET name = '손상' WHERE id = 1", [])?;
            Ok(())
        })
        .unwrap();
    assert!(workspace_snapshot(&state, false, None).is_err());

    // 다른 세션을 닫으라는 늦은 요청은 무시한다.
    state.close_session(session + 1).unwrap();
    assert_eq!(session_of(&state), session);
    state.close_session(session).unwrap();
    let target = dir.path().join("새.mix");
    create_workspace_with(
        &state,
        None,
        &target,
        "새",
        |_| Ok(()),
        StagedFile::publish,
        open_workspace,
    )
    .unwrap();
    assert_eq!(open_file_summary(&state).0, target);
}
