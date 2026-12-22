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
            upgrade: false,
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
