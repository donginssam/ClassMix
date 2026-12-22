use super::*;

#[test]
fn workspace_snapshot_reads_history_details_only_when_requested() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.mix");
    let conn = db::create_new(&path, "t").unwrap();
    let payload = r#"{"action":"move","label":"반 이동","students":[],"gaps":[],"numbering":[]}"#;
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
        transfers: vec![],
        readings: vec![changes::ReadingChange {
            student_id: id,
            from: student.sort_name.clone(),
            to: Some("그레이스".into()),
        }],
    };
    state
        .with_writable_file(session_of(&state), |wf| {
            changes::apply_change(&mut wf.conn, codec!(wf), &reading)
        })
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
        .with_writable_file(session_of(&state), |wf| {
            changes::undo(&mut wf.conn, codec!(wf))
        })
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
        .with_writable(session_of(&state), |wf| {
            board::set_memo(&wf.conn, codec!(wf), id, Some("메모".into()))
        })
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
