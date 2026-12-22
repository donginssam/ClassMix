//! 나이스 업로드용 XLSX 내보내기.
//!
//! 가져온 원본 XLSX(작업 파일 안 BLOB)를 템플릿으로 열어 `진급반코드`·`진급반번호` 셀 값만 바꾸고,
//! 행 순서·서식·학번 텍스트 형식·열 너비·시트 이름은 그대로 둔다.
//! 원본에 다른 진급학년이 함께 있으면 그 행은 뺀다(나이스는 한 학년만 올려도 받는다).
//! 같은 원본에서 만든 다른 학년 작업 파일을 함께 주면 두 학년을 한 XLSX로 합친다.
//! 저장한 뒤 같은 파일을 다시 읽어 행 수·학번·반·번호가 맞는지 확인한다(왕복 검증).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use rusqlite::Connection;
use serde::Serialize;
use umya_spreadsheet::Workbook;

use crate::crypto::Codec;
use crate::error::{AppError, AppResult};
use crate::paths::StagedFile;
use crate::xlsx_import::{
    GradeCount, MAX_XLSX_BYTES, RosterRow, count_grades, header_columns, load_workbook,
    parse_first_sheet, parse_roster_bytes,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub path: String,
    /// 파일에 담은 진급학년
    pub grades: Vec<String>,
    pub rows: usize,
    pub changed_students: usize,
}

struct Seat {
    row_index: u32,
    student_no: String,
    grade: String,
    class: i64,
    number: i64,
    orig_class: i64,
    orig_number: i64,
}

fn load_seats(conn: &Connection, codec: Codec) -> AppResult<Vec<Seat>> {
    let mut stmt = conn.prepare(
        "SELECT row_index, student_no, cur_class, cur_number, orig_class, orig_number, id, next_grade FROM student ORDER BY row_index",
    )?;
    let mut out = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        out.push(Seat {
            row_index: r.get(0)?,
            student_no: codec.get_text("student.student_no", r.get(6)?, r.get(1)?)?,
            grade: codec.get_text("student.next_grade", r.get(6)?, r.get(7)?)?,
            class: r.get(2)?,
            number: r.get(3)?,
            orig_class: r.get(4)?,
            orig_number: r.get(5)?,
        });
    }
    Ok(out)
}

/// 내보내기를 막는 오류(번호 중복·범위 밖 반)를 확인한다.
fn check_blocking(conn: &Connection, seats: &[Seat]) -> AppResult<()> {
    let class_count: Option<i64> =
        conn.query_row("SELECT class_count FROM meta WHERE id = 1", [], |r| {
            r.get(0)
        })?;
    let class_count =
        class_count.ok_or_else(|| AppError::InvalidInput("XLSX를 먼저 가져와 주세요.".into()))?;
    if seats.is_empty() {
        return Err(AppError::InvalidInput("내보낼 학생이 없습니다.".into()));
    }
    let mut used: HashSet<(i64, i64)> = HashSet::new();
    for s in seats {
        if s.class < 1 || s.class > class_count {
            return Err(AppError::InvalidInput(format!(
                "학번 {}의 반({})이 1~{class_count}반 범위를 벗어났습니다.",
                s.student_no, s.class
            )));
        }
        if s.number < 1 {
            return Err(AppError::InvalidInput(format!(
                "학번 {}의 번호가 잘못되었습니다.",
                s.student_no
            )));
        }
        if !used.insert((s.class, s.number)) {
            return Err(AppError::InvalidInput(format!(
                "{}반 {}번이 두 명 이상입니다.",
                s.class, s.number
            )));
        }
    }
    let mut stmt = conn.prepare("SELECT class, number FROM number_gap")?;
    let gaps = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    for (c, n) in gaps {
        if used.contains(&(c, n)) {
            return Err(AppError::InvalidInput(format!(
                "{c}반 {n}번이 학생과 빈 번호에 함께 쓰였습니다."
            )));
        }
    }
    Ok(())
}

/// 저장된 원본 XLSX 칸의 최대 길이. 암호화된 값은 `<nonce_b64>:<암호문_b64>`이므로
/// 평문 한도(+태그 16바이트)를 base64로 늘린 길이에 nonce(16자)와 `:`를 더한다.
const MAX_STORED_XLSX_LEN: u64 = (MAX_XLSX_BYTES + 16).div_ceil(3) * 4 + 17;

fn template(conn: &Connection, codec: Codec) -> AppResult<Vec<u8>> {
    // 내용을 메모리로 읽기 전에 SQL에서 길이부터 확인한다.
    let (id, len): (i64, i64) = conn
        .query_row(
            "SELECT id, length(content) FROM source_file WHERE kind = 'xlsx' ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| AppError::InvalidInput("작업 파일에 원본 XLSX가 없습니다.".into()))?;
    if u64::try_from(len).map_or(true, |len| len > MAX_STORED_XLSX_LEN) {
        return Err(AppError::InvalidXlsx(
            "작업 파일에 저장된 원본 XLSX가 지원 크기를 넘습니다.".into(),
        ));
    }
    let raw: rusqlite::types::Value =
        conn.query_row("SELECT content FROM source_file WHERE id = ?1", [id], |r| {
            r.get(0)
        })?;
    codec.get_blob("source_file.content", id, raw)
}

/// 작업 파일의 원본 XLSX에 든 진급학년과 학생 수
pub fn source_grades(conn: &Connection, codec: Codec) -> AppResult<Vec<GradeCount>> {
    Ok(count_grades(&parse_roster_bytes(&template(conn, codec)?)?))
}

/// 한 작업 파일의 배치. 배치·결번·원본을 한 읽기 트랜잭션에서 읽어, 다른 연결의 쓰기가 끼어들어도
/// 같은 시점의 자료를 본다.
fn read_part<T>(
    conn: &Connection,
    codec: Codec,
    more: impl FnOnce(&Connection) -> AppResult<T>,
) -> AppResult<(Vec<Seat>, T)> {
    // 병합 검사 중에는 변환 트랜잭션이 이미 같은 시점의 자료를 보장한다.
    let _snapshot = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let seats = load_seats(conn, codec)?;
    check_blocking(conn, &seats)?;
    let more = more(conn)?;
    Ok((seats, more))
    // 읽기만 했으므로 되돌리며 닫는다.
}

fn grades_of(seats: &[Seat]) -> BTreeSet<String> {
    seats.iter().map(|s| s.grade.clone()).collect()
}

/// 합칠 작업 파일의 학생을 원본 XLSX 행에 맞춘다(행 번호를 원본 기준으로 바꾼다).
/// 두 파일이 같은 명단에서 나왔는지는 파일 해시가 아니라 학번·진급학년으로 확인한다(따로 내려받은 파일도 허용).
fn align_other(current: &[Seat], mut other: Vec<Seat>, rows: &[RosterRow]) -> AppResult<Vec<Seat>> {
    let grades = grades_of(&other);
    if let Some(grade) = grades.intersection(&grades_of(current)).next() {
        return Err(AppError::InvalidInput(format!(
            "지금 파일과 같은 {grade} 작업 파일입니다. 다른 학년 파일을 골라 주세요."
        )));
    }
    let mut row_of: HashMap<(&str, &str), u32> = HashMap::new();
    for r in rows.iter().filter(|r| grades.contains(&r.next_grade)) {
        row_of.insert((&r.student_no, &r.next_grade), r.row_index);
    }
    let in_source = rows
        .iter()
        .filter(|r| grades.contains(&r.next_grade))
        .count();
    let mut aligned = HashSet::new();
    for s in &mut other {
        let row = row_of.get(&(s.student_no.as_str(), s.grade.as_str()));
        s.row_index = match row {
            Some(row) if aligned.insert(*row) => *row,
            _ => return Err(different_source()),
        };
    }
    if aligned.len() != in_source {
        return Err(different_source());
    }
    Ok(other)
}

fn different_source() -> AppError {
    AppError::InvalidInput(
        "두 작업 파일의 학생 명단이 서로 맞지 않아 합칠 수 없습니다. 같은 나이스 XLSX에서 만든 작업 파일인지 확인해 주세요."
            .into(),
    )
}

type Part<'a> = (&'a Connection, Codec<'a>);

/// 내보낼 내용을 모두 확인하고 값을 채운 통합 문서를 만든다(아직 저장하지 않음).
fn prepare(
    conn: &Connection,
    codec: Codec,
    other: Option<Part>,
) -> AppResult<(Workbook, Vec<Seat>)> {
    let (mut seats, bytes) = read_part(conn, codec, |snapshot| template(snapshot, codec))?;
    let mut book = load_workbook(&bytes)?;
    let rows = parse_first_sheet(&book)?;
    if let Some((conn, codec)) = other {
        let (other, ()) = read_part(conn, codec, |_| Ok(()))?;
        let other = align_other(&seats, other, &rows)?;
        seats.extend(other);
    }
    let sheet = book
        .sheet_mut(0)
        .map_err(|e| AppError::Xlsx(e.to_string()))?;
    let cols = header_columns(sheet)?;
    let (col_no, col_class, col_number) = (cols["학번"], cols["진급반코드"], cols["진급반번호"]);

    // 1) 학생 행에 값 쓰기(학번이 원본 행과 같은지 확인)
    for s in &seats {
        let no = sheet.value((col_no, s.row_index)).trim().to_string();
        if no != s.student_no {
            return Err(AppError::Other(format!(
                "원본 XLSX {}행의 학번({no})이 작업 파일({})과 다릅니다.",
                s.row_index, s.student_no
            )));
        }
        sheet
            .cell_mut((col_class, s.row_index))
            .set_value_number(s.class as f64);
        sheet
            .cell_mut((col_number, s.row_index))
            .set_value_number(s.number as f64);
    }

    // 2) 내보내는 학년의 행은 모두 학생으로 저장했으므로, 이어지지 않은 행이 있으면 원본과 작업 파일이 어긋난 것이다.
    let used: HashSet<u32> = seats.iter().map(|s| s.row_index).collect();
    let grades = grades_of(&seats);
    let (stray, excluded): (Vec<&RosterRow>, Vec<&RosterRow>) = rows
        .iter()
        .filter(|r| !used.contains(&r.row_index))
        .partition(|r| grades.contains(&r.next_grade));
    if !stray.is_empty() {
        return Err(AppError::Other(format!(
            "원본 XLSX의 {}행이 작업 파일의 학생과 이어지지 않습니다.",
            stray
                .iter()
                .take(5)
                .map(|r| r.row_index.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }

    // 3) 다른 학년 행 빼기. 아래에서부터 이어진 행끼리 묶어 지워, 지울 행 번호가 밀리지 않게 한다.
    let mut excluded: Vec<u32> = excluded.iter().map(|r| r.row_index).collect();
    excluded.sort_unstable();
    for run in excluded.chunk_by(|a, b| a + 1 == *b).rev() {
        sheet.remove_row(run[0], run.len() as u32);
    }
    Ok((book, seats))
}

/// 합칠 작업 파일이 지금 파일과 맞는지 미리 확인하고, 그 파일의 학년과 학생 수를 돌려준다.
pub fn check_merge(conn: &Connection, codec: Codec, other: Part) -> AppResult<Vec<GradeCount>> {
    let current = read_part(conn, codec, |_| Ok(()))?.0;
    let current = grades_of(&current);
    let (_, seats) = prepare(conn, codec, Some(other))?;
    Ok(grades_of(&seats)
        .into_iter()
        .filter(|g| !current.contains(g))
        .map(|grade| GradeCount {
            students: seats.iter().filter(|s| s.grade == grade).count(),
            grade,
        })
        .collect())
}

/// `other`를 주면 그 작업 파일의 학년까지 한 XLSX에 담는다.
pub fn export_xlsx(
    conn: &Connection,
    codec: Codec,
    other: Option<Part>,
    path: &Path,
) -> AppResult<ExportReport> {
    let (book, seats) = prepare(conn, codec, other)?;

    // 임시 파일에 쓴 뒤 바꿔치기(쓰다가 실패해도 기존 파일이 깨지지 않게)
    let mut staged = StagedFile::new(path)?;
    umya_spreadsheet::writer::xlsx::write_writer(&book, staged.writer())
        .map_err(|e| AppError::Xlsx(format!("저장하지 못했습니다: {e}")))?;
    drop(book);

    // 왕복 검증
    let verify = || -> AppResult<()> {
        let mut output = Vec::new();
        staged
            .reopen()?
            .take(MAX_XLSX_BYTES + 1)
            .read_to_end(&mut output)?;
        let rows = parse_roster_bytes(&output)?;
        if rows.len() != seats.len() {
            return Err(AppError::Other(format!(
                "왕복 검증 실패: 행 수가 다릅니다(파일 {} / 학생 {}).",
                rows.len(),
                seats.len()
            )));
        }
        let expected: HashMap<(&str, &str), (i64, i64)> = seats
            .iter()
            .map(|s| {
                (
                    (s.student_no.as_str(), s.grade.as_str()),
                    (s.class, s.number),
                )
            })
            .collect();
        for r in &rows {
            match expected.get(&(r.student_no.as_str(), r.next_grade.as_str())) {
                Some(&(c, n)) if r.next_class == Some(c) && r.next_number == Some(n) => {}
                Some(_) => {
                    return Err(AppError::Other(format!(
                        "왕복 검증 실패: 학번 {}의 반·번호가 다르게 저장되었습니다.",
                        r.student_no
                    )));
                }
                None => {
                    return Err(AppError::Other(format!(
                        "왕복 검증 실패: 작업 파일에 없는 학번 {}이 있습니다.",
                        r.student_no
                    )));
                }
            }
        }
        Ok(())
    };
    verify()?;
    staged.publish()?;

    crate::db::touch(conn, &crate::db::now()).ok();

    Ok(ExportReport {
        path: path.to_string_lossy().to_string(),
        grades: grades_of(&seats).into_iter().collect(),
        rows: seats.len(),
        changed_students: seats
            .iter()
            .filter(|s| (s.class, s.number) != (s.orig_class, s.orig_number))
            .count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::{self, ChangeSet, NumberingChange, Seat as S, StudentMove};
    use crate::crypto::PLAIN;
    use crate::test_support::{fixture, grade_db, sample_db, two_grade_bytes};
    use crate::xlsx_import::parse_roster;

    #[test]
    fn oversized_stored_source_is_rejected_before_reading() {
        let (dir, conn) = sample_db();
        conn.execute(
            "UPDATE source_file SET content = zeroblob(?1) WHERE kind = 'xlsx'",
            [MAX_STORED_XLSX_LEN as i64 + 1],
        )
        .unwrap();
        let out = dir.path().join("큰 원본.xlsx");
        let Err(AppError::InvalidXlsx(message)) = export_xlsx(&conn, PLAIN, None, &out) else {
            panic!("저장된 원본이 너무 크면 거부해야 합니다.");
        };
        assert!(message.contains("지원 크기"));
        assert!(!out.exists());
    }

    #[test]
    fn unchanged_export_matches_original() {
        let (dir, conn) = sample_db();
        let out = dir.path().join("한글 폴더/업로드.xlsx");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let rep = export_xlsx(&conn, PLAIN, None, &out).unwrap();
        assert_eq!((rep.rows, rep.changed_students), (240, 0));

        let orig: Vec<_> = parse_roster(&fixture())
            .unwrap()
            .into_iter()
            .filter(|r| r.prev_grade == "1학년")
            .collect();
        let got = parse_roster(&out).unwrap();
        assert_eq!(got.len(), orig.len());
        for (a, b) in orig.iter().zip(&got) {
            assert_eq!(
                (
                    &a.student_no,
                    &a.name,
                    &a.prev_course,
                    &a.prev_grade,
                    a.prev_class,
                    a.prev_number,
                    &a.next_course,
                    &a.next_grade,
                    a.next_class,
                    a.next_number
                ),
                (
                    &b.student_no,
                    &b.name,
                    &b.prev_course,
                    &b.prev_grade,
                    b.prev_class,
                    b.prev_number,
                    &b.next_course,
                    &b.next_grade,
                    b.next_class,
                    b.next_number
                )
            );
        }

        // 양식 보존: 시트 이름, 학번 텍스트 형식, 열 너비
        let src = umya_spreadsheet::reader::xlsx::read(fixture()).unwrap();
        let dst = umya_spreadsheet::reader::xlsx::read(&out).unwrap();
        let (s0, d0) = (src.sheet(0).unwrap(), dst.sheet(0).unwrap());
        assert_eq!(s0.name(), d0.name());
        let fmt = |ws: &umya_spreadsheet::Worksheet| {
            ws.cell((1, 2)).and_then(|c| {
                c.style()
                    .number_format()
                    .map(|f| f.format_code().to_string())
            })
        };
        assert_eq!(fmt(s0), fmt(d0));
        assert_eq!(fmt(d0).as_deref(), Some("@"));
        for col in ["A", "B", "I", "J"] {
            assert_eq!(
                s0.column_dimension(col).map(|c| c.width()),
                d0.column_dimension(col).map(|c| c.width())
            );
        }
    }

    #[test]
    fn exports_changed_seats_as_numbers() {
        let (dir, mut conn) = sample_db();
        let (id, c, n, no): (i64, i64, i64, String) = conn
            .query_row(
                "SELECT id, cur_class, cur_number, student_no FROM student WHERE cur_class = 1 ORDER BY cur_number DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        let cs = ChangeSet {
            action: "move".into(),
            label: "x".into(),
            students: vec![StudentMove {
                student_id: id,
                from: S { c, n },
                to: S { c: 2, n: 50 },
            }],
            gaps: vec![],
            numbering: vec![NumberingChange {
                class: 2,
                from: "original".into(),
                to: "sorted".into(),
            }],
            transfers: vec![],
            readings: vec![],
        };
        changes::apply_change(&mut conn, PLAIN, &cs).unwrap();
        let out = dir.path().join("o.xlsx");
        let rep = export_xlsx(&conn, PLAIN, None, &out).unwrap();
        assert_eq!(rep.changed_students, 1);
        let row = parse_roster(&out)
            .unwrap()
            .into_iter()
            .find(|r| r.student_no == no)
            .unwrap();
        assert_eq!((row.next_class, row.next_number), (Some(2), Some(50)));
        // 숫자형으로 저장(문자열 '02' 아님)
        let book = umya_spreadsheet::reader::xlsx::read(&out).unwrap();
        let ws = book.sheet(0).unwrap();
        let cols = header_columns(ws).unwrap();
        let r = (2..=ws.highest_column_and_row().1)
            .find(|r| ws.value((cols["학번"], *r)).trim() == no)
            .unwrap();
        let cell = ws.cell((cols["진급반코드"], r)).unwrap();
        assert_eq!(cell.data_type(), "n");
    }

    /// 원본 XLSX에 학생과 이어지지 않는 행이 있으면(작업 파일이 어긋남) 지우지 않고 멈춘다.
    #[test]
    fn refuses_rows_without_student() {
        let (dir, conn) = sample_db();
        conn.execute("DELETE FROM student WHERE row_index = 3", [])
            .unwrap();
        let out = dir.path().join("o.xlsx");
        let err = export_xlsx(&conn, PLAIN, None, &out).unwrap_err();
        assert!(
            err.to_string()
                .contains("3행이 작업 파일의 학생과 이어지지 않습니다")
        );
        assert!(!out.exists());
    }

    #[test]
    fn blocks_duplicate_seats() {
        let (dir, conn) = sample_db();
        conn.execute(
            "UPDATE student SET cur_class = 1, cur_number = 1 WHERE id IN (1, 2)",
            [],
        )
        .unwrap();
        let err = export_xlsx(&conn, PLAIN, None, &dir.path().join("x.xlsx")).unwrap_err();
        assert!(err.to_string().contains("두 명 이상"));
        assert!(!dir.path().join("x.xlsx").exists());
    }

    type Row = (String, String, String, Option<i64>, Option<i64>);
    fn rows_of(rows: Vec<RosterRow>) -> Vec<Row> {
        rows.into_iter()
            .map(|r| {
                (
                    r.student_no,
                    r.name,
                    r.next_grade,
                    r.next_class,
                    r.next_number,
                )
            })
            .collect()
    }

    /// 작업 파일의 첫 학생을 1반 99번으로 옮긴다.
    fn move_first(conn: &Connection) {
        conn.execute(
            "UPDATE student SET cur_class = 1, cur_number = 99 WHERE id = 1",
            [],
        )
        .unwrap();
    }

    #[test]
    fn exports_only_the_grade_of_the_work_file() {
        let dir = tempfile::tempdir().unwrap();
        let source = rows_of(parse_roster_bytes(&two_grade_bytes()).unwrap());
        for grade in ["2학년", "3학년"] {
            let conn = grade_db(dir.path(), &format!("{grade}.mix"), grade);
            let counts: Vec<_> = source_grades(&conn, PLAIN)
                .unwrap()
                .into_iter()
                .map(|g| (g.grade, g.students))
                .collect();
            assert_eq!(counts, [("2학년".into(), 120), ("3학년".into(), 120)]);
            let out = dir.path().join(format!("{grade}.xlsx"));
            let rep = export_xlsx(&conn, PLAIN, None, &out).unwrap();
            assert_eq!((rep.grades, rep.rows), (vec![grade.to_string()], 120));
            let expected: Vec<_> = source.iter().filter(|r| r.2 == grade).cloned().collect();
            assert_eq!(rows_of(parse_roster(&out).unwrap()), expected);
            // 뺀 행이 빈 줄로 남지 않는다.
            let book = umya_spreadsheet::reader::xlsx::read(&out).unwrap();
            assert_eq!(book.sheet(0).unwrap().highest_column_and_row().1, 121);
        }
    }

    #[test]
    fn merges_two_grades_into_one_file_in_source_order() {
        let dir = tempfile::tempdir().unwrap();
        let second = grade_db(dir.path(), "2.mix", "2학년");
        let mut third = grade_db(dir.path(), "3.mix", "3학년");
        move_first(&second);
        move_first(&third);
        // 합칠 파일에 암호가 걸려 있어도 합칠 수 있다.
        let (salt, cipher) = crate::crypto::prepare_new_key("교무실-비밀번호").unwrap();
        crate::crypto::enable(&mut third, &salt, &cipher).unwrap();
        let locked = Codec(Some(&cipher));

        let found = check_merge(&second, PLAIN, (&third, locked)).unwrap();
        assert_eq!((found[0].grade.as_str(), found[0].students), ("3학년", 120));

        let mut expected = rows_of(parse_roster_bytes(&two_grade_bytes()).unwrap());
        for grade in ["2학년", "3학년"] {
            let row = expected.iter_mut().find(|r| r.2 == grade).unwrap();
            (row.3, row.4) = (Some(1), Some(99));
        }
        // 어느 파일을 열어 두고 합쳐도 결과가 같다.
        for (name, current, other) in [
            ("a.xlsx", (&second, PLAIN), (&third, locked)),
            ("b.xlsx", (&third, locked), (&second, PLAIN)),
        ] {
            let out = dir.path().join(name);
            let rep = export_xlsx(current.0, current.1, Some(other), &out).unwrap();
            assert_eq!((rep.rows, rep.changed_students), (240, 2));
            assert_eq!(rep.grades, ["2학년", "3학년"]);
            assert_eq!(rows_of(parse_roster(&out).unwrap()), expected);
        }
    }

    #[test]
    fn refuses_to_merge_unrelated_or_invalid_files() {
        let dir = tempfile::tempdir().unwrap();
        let second = grade_db(dir.path(), "2.mix", "2학년");
        let same = grade_db(dir.path(), "2b.mix", "2학년");
        let third = grade_db(dir.path(), "3.mix", "3학년");
        let out = dir.path().join("o.xlsx");
        let error = |current: &Connection, other: &Connection| {
            let e = export_xlsx(current, PLAIN, Some((other, PLAIN)), &out).unwrap_err();
            assert!(check_merge(current, PLAIN, (other, PLAIN)).is_err());
            assert!(!out.exists());
            e.to_string()
        };
        assert!(error(&second, &same).contains("같은 2학년"));
        // 한 학년만 든 다른 원본에서 만든 파일
        let (_sample_dir, sample) = sample_db();
        assert!(error(&sample, &third).contains("명단이 서로 맞지 않아"));
        // 합칠 파일의 번호 중복도 막는다.
        third
            .execute("UPDATE student SET cur_class = 1, cur_number = 1", [])
            .unwrap();
        assert!(error(&second, &third).contains("두 명 이상"));
        // 합칠 파일에 학생이 모자라면 조용히 빼지 않는다.
        let short = grade_db(dir.path(), "3b.mix", "3학년");
        short
            .execute("DELETE FROM student WHERE id = 5", [])
            .unwrap();
        assert!(error(&second, &short).contains("명단이 서로 맞지 않아"));
    }
}
