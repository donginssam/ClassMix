//! 여러 모듈의 테스트가 함께 쓰는 샘플 작업 파일 준비 도우미.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::crypto::PLAIN;
use crate::xlsx_import::{
    apply_import, header_columns, load_workbook, parse_first_sheet, parse_roster,
    parse_roster_bytes, plan_import,
};

/// 저장소에 들어 있는 샘플 나이스 XLSX(학생 240명)
pub fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/sample.xlsx")
}

/// 빈 작업 파일에 샘플 XLSX를 평문으로 가져온다.
pub fn import_sample(conn: &mut Connection) {
    let plan = plan_import("sample.xlsx", "2학년", parse_roster(&fixture()).unwrap()).unwrap();
    let bytes = std::fs::read(fixture()).unwrap();
    apply_import(conn, PLAIN, "sample.xlsx", &bytes, &plan).unwrap();
}

/// 샘플을 가져온 새 작업 파일(임시 폴더의 `t.mix`)
pub fn sample_db() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = crate::db::create_new(&dir.path().join("t.mix"), "t").unwrap();
    import_sample(&mut conn);
    (dir, conn)
}

/// 실제 나이스 파일처럼 2·3학년이 함께 든 XLSX. 샘플의 절반(짝수 행)을 3학년으로 바꾸고, 두 학년이
/// 같은 반·번호를 쓰도록 학년·반마다 1번부터 다시 매긴다.
pub fn two_grade_bytes() -> Vec<u8> {
    let mut book = load_workbook(&std::fs::read(fixture()).unwrap()).unwrap();
    let rows = parse_first_sheet(&book).unwrap();
    let sheet = book.sheet_mut(0).unwrap();
    let cols = header_columns(sheet).unwrap();
    let mut last: HashMap<(bool, i64), i64> = HashMap::new();
    for r in &rows {
        let third = r.row_index % 2 == 0;
        let number = last.entry((third, r.next_class.unwrap())).or_default();
        *number += 1;
        sheet
            .cell_mut((cols["진급반번호"], r.row_index))
            .set_value_number(*number as f64);
        if third {
            sheet
                .cell_mut((cols["진급학년"], r.row_index))
                .set_value_string("3학년");
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    umya_spreadsheet::writer::xlsx::write_writer(&book, &mut out).unwrap();
    out.into_inner()
}

/// 2·3학년 XLSX에서 한 학년만 가져온 새 작업 파일
pub fn grade_db(dir: &Path, name: &str, grade: &str) -> Connection {
    let bytes = two_grade_bytes();
    let plan = plan_import("두 학년.xlsx", grade, parse_roster_bytes(&bytes).unwrap()).unwrap();
    let mut conn = crate::db::create_new(&dir.join(name), "t").unwrap();
    apply_import(&mut conn, PLAIN, "두 학년.xlsx", &bytes, &plan).unwrap();
    conn
}
