//! 나이스 진급반편성 XLSX 가져오기.
//!
//! 1. `parse_roster`: 첫 시트를 헤더 이름으로 읽어 행 목록을 만든다(순수 함수).
//! 2. `preview_grades`: 파일에 든 진급학년을 알려 준다. 나이스 파일에는 2·3학년이 함께 들어 있다.
//! 3. `plan_import`: 고른 진급학년의 행만 검증해 저장할 학생·경고를 정한다(순수 함수).
//!    현행 나이스 진급반편성 파일에는 전입·전출 행이 없으므로 그 학년의 모든 행이 대상이다.
//! 4. `apply_import`: 한 트랜잭션으로 DB에 저장한다(원본 BLOB, 학생, 반 상태, 가져온 결번, 동명이인 규칙).

use std::collections::{BTreeMap, HashMap};
use std::io::{self, Cursor, Read};
use std::path::Path;

use rusqlite::{Connection, params};
use serde::Serialize;
use umya_spreadsheet::{Workbook, reader::xlsx};

use crate::crypto::Codec;
use crate::db::{insert_source_file, next_id, now, sha256_hex, write_tx};
use crate::error::{AppError, AppResult};
use crate::names::{collapse_spaces, same_name_key};
use crate::paths::read_document;

pub const MAX_XLSX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_XLSX_EXPANDED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_XLSX_PART_BYTES: u64 = 32 * 1024 * 1024;
const MAX_XLSX_PARTS: usize = 1024;
const MAX_SHEET_ROWS: u32 = 10_001;
const MAX_SHEET_COLUMNS: u32 = 1024;
/// 통합 문서 전체의 셀·공유 문자열 수. 학생 1,000명 × 50열의 10배 정도 여유.
const MAX_XLSX_CELLS: u64 = 500_000;
const MAX_XLSX_STRINGS: u64 = 500_000;
pub const MAX_CLASS_COUNT: i64 = 100;
/// 수동 편집(`changes::MAX_MANUAL_GAP_NUMBER`, 프런트엔드 `MAX_STUDENT_NUMBER`)과 같은 한도.
const MAX_IMPORTED_NUMBER: i64 = crate::changes::MAX_MANUAL_GAP_NUMBER;
const MAX_IMPORT_GAPS: usize = 20_000;

pub const HEADERS: [&str; 10] = [
    "학번",
    "성명",
    "이전주야과정구분",
    "이전학년",
    "이전반",
    "이전번호",
    "진급주야과정구분",
    "진급학년",
    "진급반코드",
    "진급반번호",
];

#[derive(Debug, Clone)]
pub struct RosterRow {
    /// 엑셀 행 번호(1부터, 헤더가 1행)
    pub row_index: u32,
    pub student_no: String,
    pub name: String,
    pub prev_course: String,
    pub prev_grade: String,
    pub prev_class: Option<i64>,
    pub prev_number: Option<i64>,
    pub next_course: String,
    pub next_grade: String,
    pub next_class: Option<i64>,
    pub next_number: Option<i64>,
    /// 숫자로 해석할 수 없었던 칸(열 이름)
    pub bad_numbers: Vec<&'static str>,
}

fn parse_int(raw: &str) -> Result<Option<i64>, ()> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if let Ok(v) = s.parse::<i64>() {
        return Ok(Some(v));
    }
    match s.parse::<f64>() {
        Ok(f) if f.fract() == 0.0 && f.abs() < 1e12 => Ok(Some(f as i64)),
        _ => Err(()),
    }
}

/// 1행에서 필수 헤더의 열 번호를 찾는다(열 순서가 바뀌어도 동작). 없으면 오류.
pub fn header_columns(
    sheet: &umya_spreadsheet::Worksheet,
) -> AppResult<HashMap<&'static str, u32>> {
    let (max_col, max_row) = sheet.highest_column_and_row();
    if max_col > MAX_SHEET_COLUMNS || max_row > MAX_SHEET_ROWS {
        return Err(AppError::InvalidXlsx(
            "XLSX 첫 시트의 행 또는 열이 너무 많습니다.".into(),
        ));
    }
    let mut col_of: HashMap<&'static str, u32> = HashMap::new();
    for col in 1..=max_col {
        let header: String = sheet
            .value((col, 1))
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if let Some(h) = HEADERS.iter().find(|h| **h == header) {
            col_of.entry(h).or_insert(col);
        }
    }
    let missing: Vec<&str> = HEADERS
        .iter()
        .copied()
        .filter(|h| !col_of.contains_key(h))
        .collect();
    if !missing.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "나이스 진급반편성 양식이 아닙니다. 1행에 다음 열이 없습니다: {}",
            missing.join(", ")
        )));
    }
    Ok(col_of)
}

/// 첫 시트를 읽어 행 목록으로 바꾼다. 필수 헤더가 없으면 오류.
#[cfg(test)]
pub fn parse_roster(path: &Path) -> AppResult<Vec<RosterRow>> {
    parse_roster_bytes(&read_xlsx_file(path)?)
}

pub fn read_xlsx_file(path: &Path) -> AppResult<Vec<u8>> {
    read_document(path, MAX_XLSX_BYTES, "XLSX")
}

pub fn parse_roster_bytes(bytes: &[u8]) -> AppResult<Vec<RosterRow>> {
    parse_first_sheet(&load_workbook(bytes)?)
}

/// 가져오기·내보내기 모두 동일한 ZIP 한도와 매크로 정책을 적용한다.
pub fn load_workbook(bytes: &[u8]) -> AppResult<Workbook> {
    let too_large =
        || AppError::InvalidXlsx("XLSX의 크기 또는 압축을 푼 내용이 너무 큽니다.".into());
    let archive_error = |e: zip::result::ZipError| AppError::Xlsx(e.to_string());
    if bytes.len() as u64 > MAX_XLSX_BYTES {
        return Err(too_large());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(archive_error)?;
    if archive.len() > MAX_XLSX_PARTS {
        return Err(too_large());
    }
    let mut remaining = MAX_XLSX_EXPANDED_BYTES;
    let (mut cells, mut strings) = (0u64, 0u64);
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(archive_error)?;
        let name = entry.name().map_err(archive_error)?.to_ascii_lowercase();
        if name.ends_with("vbaproject.bin")
            || name.ends_with("jsaproject.bin")
            || name.starts_with("xl/macrosheets/")
        {
            return Err(macro_error());
        }
        let limit = remaining.min(MAX_XLSX_PART_BYTES);
        if entry.size() > limit {
            return Err(too_large());
        }
        // 압축을 푸는 동안 행·셀·공유 문자열 태그를 세어, umya가 구조체를 만들기 전에 막는다.
        // 콘텐츠 형식과 관계 목록은 부품 이름과 관계없이 매크로 형식을 선언하므로 내용도 본다.
        let declares_types = name == "[content_types].xml" || name.ends_with(".rels");
        let mut tags = XmlTagCounter {
            captured: declares_types.then(Vec::new),
            ..XmlTagCounter::default()
        };
        let read = io::copy(&mut entry.by_ref().take(limit + 1), &mut tags)?;
        if read > limit {
            return Err(too_large());
        }
        remaining -= read;
        if let Some(text) = &tags.captured {
            let text = text.to_ascii_lowercase();
            if MACRO_TYPE_MARKERS
                .iter()
                .any(|marker| text.windows(marker.len()).any(|w| w == marker.as_bytes()))
            {
                return Err(macro_error());
            }
        }
        cells += tags.cells;
        strings += tags.strings;
        if tags.rows > MAX_SHEET_ROWS.into() || cells > MAX_XLSX_CELLS || strings > MAX_XLSX_STRINGS
        {
            return Err(AppError::InvalidXlsx(
                "XLSX의 행, 셀 또는 문자열 수가 너무 많습니다.".into(),
            ));
        }
    }
    let book =
        xlsx::read_reader(Cursor::new(bytes), true).map_err(|e| AppError::Xlsx(e.to_string()))?;
    if book.has_macros() || book.has_jsa_macros() {
        return Err(macro_error());
    }
    Ok(book)
}

/// XML 시작 태그를 지역 이름(접두사 제외)으로 센다. 시트가 어느 경로에 있든 모든 구성 요소에
/// 적용하며, 주석 안의 태그까지 세는 쪽으로 넉넉하게 계산한다.
#[derive(Default)]
struct XmlTagCounter {
    /// Some이면 읽은 내용을 그대로 모은다(부품 크기 한도 안에서).
    captured: Option<Vec<u8>>,
    in_name: bool,
    name: [u8; 8],
    len: usize,
    rows: u64,
    cells: u64,
    strings: u64,
}

impl XmlTagCounter {
    fn end_name(&mut self) {
        // 이름이 버퍼보다 길면 len이 버퍼 크기를 넘어 어떤 이름과도 맞지 않는다.
        if let Some(name) = self.name.get(..self.len) {
            let local = name.rsplit(|b| *b == b':').next().unwrap_or(name);
            match local {
                b"row" => self.rows += 1,
                b"c" => self.cells += 1,
                b"si" => self.strings += 1,
                _ => {}
            }
        }
        self.in_name = false;
    }
}

impl io::Write for XmlTagCounter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(captured) = &mut self.captured {
            captured.extend_from_slice(buf);
        }
        for &b in buf {
            if self.in_name {
                if b.is_ascii_whitespace() || b == b'>' || b == b'/' {
                    self.end_name();
                } else if let Some(slot) = self.name.get_mut(self.len) {
                    *slot = b;
                    self.len += 1;
                } else {
                    self.len = usize::MAX;
                }
            }
            if !self.in_name && b == b'<' {
                self.in_name = true;
                self.len = 0;
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `[Content_Types].xml`·`.rels`에서 매크로 부품을 가리키는 형식(소문자).
/// - `vbaproject`: VBA 프로젝트 콘텐츠 형식·관계 형식
/// - `jsaproject`: ONLYOFFICE 매크로 관계 형식
/// - `macroenabled`: `.xlsm`·`.xltm` 통합 문서 본문 형식
/// - `macrosheet`: Excel 4.0 매크로 시트(`xlMacrosheet`, `xlIntlMacrosheet`, `macrosheet+xml`)
const MACRO_TYPE_MARKERS: [&str; 4] = ["vbaproject", "jsaproject", "macroenabled", "macrosheet"];

fn macro_error() -> AppError {
    AppError::InvalidXlsx(
        "매크로가 포함된 파일입니다. 나이스에서 내려받은 XLSX를 선택해 주세요.".into(),
    )
}

pub fn parse_first_sheet(book: &Workbook) -> AppResult<Vec<RosterRow>> {
    let sheet = book.sheet(0).map_err(|e| AppError::Xlsx(e.to_string()))?;
    let (_, max_row) = sheet.highest_column_and_row();
    let col_of = header_columns(sheet)?;

    let text = |h: &str, row: u32| -> String { sheet.value((col_of[h], row)).trim().to_string() };
    let mut rows = Vec::new();
    for row in 2..=max_row {
        let values: Vec<String> = HEADERS.iter().map(|h| text(h, row)).collect();
        if values.iter().all(|v| v.is_empty()) {
            continue;
        }
        let mut bad = Vec::new();
        let mut int = |h: &'static str| -> Option<i64> {
            match parse_int(&text(h, row)) {
                Ok(v) => v,
                Err(()) => {
                    bad.push(h);
                    None
                }
            }
        };
        let prev_class = int("이전반");
        let prev_number = int("이전번호");
        let next_class = int("진급반코드");
        let next_number = int("진급반번호");
        rows.push(RosterRow {
            row_index: row,
            student_no: text("학번", row),
            // 성명은 원문 그대로 보관(앞뒤 공백 포함). 비교에는 name_norm을 쓴다.
            name: sheet.value((col_of["성명"], row)),
            prev_course: text("이전주야과정구분", row),
            prev_grade: text("이전학년", row),
            prev_class,
            prev_number,
            next_course: text("진급주야과정구분", row),
            next_grade: text("진급학년", row),
            next_class,
            next_number,
            bad_numbers: bad,
        });
    }
    Ok(rows)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassSummary {
    pub class: i64,
    pub count: usize,
    /// 가져온 나이스 번호의 결번(마지막 번호 이전)
    pub gaps: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeCount {
    /// XLSX `진급학년` 값 그대로(비어 있을 수 있음)
    pub grade: String,
    pub students: usize,
}

/// 진급학년별 학생 수(학년 순)
pub fn count_grades(rows: &[RosterRow]) -> Vec<GradeCount> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in rows {
        *counts.entry(r.next_grade.as_str()).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(grade, students)| GradeCount {
            grade: grade.to_string(),
            students,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeOption {
    pub grade: String,
    pub students: usize,
    pub class_count: i64,
    /// 이 학년을 가져올 수 없는 이유. 다른 학년은 가져올 수 있다.
    pub error: Option<String>,
}

/// 작업 파일을 만들기 전에 어느 진급학년을 고를 수 있는지 확인한다.
pub fn preview_grades(file_name: &str, rows: &[RosterRow]) -> AppResult<Vec<GradeOption>> {
    if rows.is_empty() {
        return Err(AppError::InvalidXlsx("가져올 학생이 없습니다.".into()));
    }
    Ok(count_grades(rows)
        .into_iter()
        .map(|GradeCount { grade, students }| {
            let (class_count, error) = match plan_import(file_name, &grade, rows.to_vec()) {
                Ok(plan) => (plan.report.class_count, None),
                Err(e) => (0, Some(e.to_string())),
            };
            GradeOption {
                grade,
                students,
                class_count,
                error,
            }
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub file_name: String,
    pub total_rows: usize,
    pub imported: usize,
    pub warnings: Vec<String>,
    pub target_grade: String,
    /// 같은 XLSX에 있지만 이 작업 파일에는 넣지 않은 진급학년
    pub other_grades: Vec<GradeCount>,
    pub class_count: i64,
    pub classes: Vec<ClassSummary>,
    /// 자동으로 분리 규칙을 만든 동명이인 그룹(성명 목록)
    pub same_name_groups: Vec<Vec<String>>,
    /// 성명에 로마자가 있는 학생 수(한글 표기 입력 대상)
    pub roman_name_count: usize,
}

#[derive(Debug)]
pub struct ImportPlan {
    pub students: Vec<RosterRow>,
    pub report: ImportReport,
}

fn list_rows(rows: &[&RosterRow]) -> String {
    let shown: Vec<String> = rows
        .iter()
        .take(5)
        .map(|r| format!("{}행({})", r.row_index, collapse_spaces(&r.name)))
        .collect();
    let more = if rows.len() > 5 {
        format!(" 외 {}건", rows.len() - 5)
    } else {
        String::new()
    };
    format!("{}{}", shown.join(", "), more)
}

/// 진급학년이 `grade`인 행만 검증해 저장할 학생과 보고서를 만든다. 반·번호는 학년마다 따로 매겨지므로
/// 다른 학년 행은 중복 검사에도 넣지 않는다.
pub fn plan_import(file_name: &str, grade: &str, rows: Vec<RosterRow>) -> AppResult<ImportPlan> {
    let total_rows = rows.len();
    let (students, others): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|r| r.next_grade == grade);
    let other_grades = count_grades(&others);

    if students.is_empty() {
        return Err(AppError::InvalidXlsx("가져올 학생이 없습니다.".into()));
    }

    // 오류: 숫자 칸 형식
    let bad: Vec<&RosterRow> = students
        .iter()
        .filter(|r| !r.bad_numbers.is_empty())
        .collect();
    if !bad.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "반·번호 칸에 숫자가 아닌 값이 있습니다: {}",
            list_rows(&bad)
        )));
    }
    // 오류: 학번·성명 누락
    let no_id: Vec<&RosterRow> = students
        .iter()
        .filter(|r| r.student_no.is_empty() || r.name.trim().is_empty())
        .collect();
    if !no_id.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "학번 또는 성명이 비어 있습니다: {}",
            list_rows(&no_id)
        )));
    }
    // 오류: 이전학적 누락
    let no_prev: Vec<&RosterRow> = students
        .iter()
        .filter(|r| r.prev_class.is_none() || r.prev_number.is_none())
        .collect();
    if !no_prev.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "이전반·이전번호가 비어 있습니다: {}",
            list_rows(&no_prev)
        )));
    }
    // 오류: 학번 중복
    let mut by_no: HashMap<&str, Vec<&RosterRow>> = HashMap::new();
    for r in &students {
        by_no.entry(r.student_no.as_str()).or_default().push(r);
    }
    let dup_no: Vec<&RosterRow> = by_no
        .values()
        .filter(|v| v.len() > 1)
        .flatten()
        .copied()
        .collect();
    if !dup_no.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "학번이 중복됩니다: {}",
            list_rows(&dup_no)
        )));
    }
    // 오류: 진급반 미편성 (나이스 기본 편성 전 파일)
    let unassigned: Vec<&RosterRow> = students
        .iter()
        .filter(|r| !matches!((r.next_class, r.next_number), (Some(c), Some(n)) if c > 0 && n > 0))
        .collect();
    if !unassigned.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "진급반코드·진급반번호가 비어 있는 학생이 있습니다. 나이스에서 기본 편성을 마친 뒤 내려받은 파일인지 확인해 주세요. ({})",
            list_rows(&unassigned)
        )));
    }
    let out_of_range: Vec<&RosterRow> = students
        .iter()
        .filter(|r| {
            r.next_class.is_some_and(|c| c > MAX_CLASS_COUNT)
                || r.next_number.is_some_and(|n| n > MAX_IMPORTED_NUMBER)
        })
        .collect();
    if !out_of_range.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "진급반코드는 {MAX_CLASS_COUNT}, 진급반번호는 {MAX_IMPORTED_NUMBER}까지 지원합니다. ({})",
            list_rows(&out_of_range)
        )));
    }
    // 오류: 같은 반 번호 중복
    let mut by_seat: BTreeMap<(i64, i64), Vec<&RosterRow>> = BTreeMap::new();
    for r in &students {
        by_seat
            .entry((r.next_class.unwrap(), r.next_number.unwrap()))
            .or_default()
            .push(r);
    }
    let dup_seat: Vec<&RosterRow> = by_seat
        .values()
        .filter(|v| v.len() > 1)
        .flatten()
        .copied()
        .collect();
    if !dup_seat.is_empty() {
        return Err(AppError::InvalidXlsx(format!(
            "같은 반에 같은 진급반번호가 있습니다: {}",
            list_rows(&dup_seat)
        )));
    }

    // 경고
    let mut warnings = Vec::new();
    let mut by_prev: BTreeMap<(i64, i64), Vec<&RosterRow>> = BTreeMap::new();
    for r in &students {
        by_prev
            .entry((r.prev_class.unwrap(), r.prev_number.unwrap()))
            .or_default()
            .push(r);
    }
    for ((c, n), v) in &by_prev {
        if v.len() > 1 {
            let names: Vec<String> = v.iter().map(|r| collapse_spaces(&r.name)).collect();
            warnings.push(format!(
                "이전 {c}반 {n}번이 {}명입니다({}). PDF 매핑은 진급반·번호와 성명으로 하므로 영향이 없습니다.",
                v.len(),
                names.join(", ")
            ));
        }
    }
    // 반별 요약과 결번
    let class_count = students
        .iter()
        .filter_map(|r| r.next_class)
        .max()
        .unwrap_or(0);
    let mut classes = Vec::new();
    let mut remaining_gaps = MAX_IMPORT_GAPS;
    for class in 1..=class_count {
        let mut nums: Vec<i64> = students
            .iter()
            .filter(|r| r.next_class == Some(class))
            .filter_map(|r| r.next_number)
            .collect();
        nums.sort_unstable();
        let last = nums.last().copied().unwrap_or(0);
        let gaps: Vec<i64> = (1..last)
            .filter(|n| nums.binary_search(n).is_err())
            .take(remaining_gaps + 1)
            .collect();
        remaining_gaps = remaining_gaps
            .checked_sub(gaps.len())
            .ok_or_else(|| AppError::InvalidXlsx("XLSX에 가져올 결번이 너무 많습니다.".into()))?;
        if nums.is_empty() {
            warnings.push(format!("{class}반에 학생이 없습니다."));
        }
        classes.push(ClassSummary {
            class,
            count: nums.len(),
            gaps,
        });
    }

    // 동명이인
    let mut by_name: BTreeMap<String, Vec<&RosterRow>> = BTreeMap::new();
    for r in &students {
        by_name.entry(same_name_key(&r.name)).or_default().push(r);
    }
    let same_name_groups: Vec<Vec<String>> = by_name
        .values()
        .filter(|v| v.len() > 1)
        .map(|v| v.iter().map(|r| collapse_spaces(&r.name)).collect())
        .collect();

    let roman_name_count = students
        .iter()
        .filter(|r| r.name.chars().any(|c| c.is_ascii_alphabetic()))
        .count();

    let report = ImportReport {
        file_name: file_name.to_string(),
        total_rows,
        imported: students.len(),
        warnings,
        target_grade: grade.to_string(),
        other_grades,
        class_count,
        classes,
        same_name_groups,
        roman_name_count,
    };
    Ok(ImportPlan { students, report })
}

/// DB에 저장한다. 이미 학생이 있는 파일이면 거절한다(다시 가져오려면 새 작업 파일을 만든다).
pub fn apply_import(
    conn: &mut Connection,
    codec: Codec,
    file_name: &str,
    bytes: &[u8],
    plan: &ImportPlan,
) -> AppResult<()> {
    let ts = now();
    let tx = write_tx(conn)?;
    // 확인과 쓰기 사이에 다른 연결이 끼어들지 않도록 트랜잭션 안에서 확인한다.
    let existing: i64 = tx.query_row("SELECT COUNT(*) FROM student", [], |r| r.get(0))?;
    if existing > 0 {
        return Err(AppError::InvalidInput(
            "이미 XLSX를 가져온 작업 파일입니다. 다른 XLSX로 작업하려면 새 반편성 파일을 만들어 주세요.".into(),
        ));
    }
    insert_source_file(
        &tx,
        codec,
        "xlsx",
        file_name,
        bytes,
        &sha256_hex(bytes),
        &ts,
    )?;

    let mut ids: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = tx.prepare(
            "INSERT INTO student (id, row_index, student_no, name, name_norm, prev_course, prev_grade, prev_class, prev_number,
                                  next_course, next_grade, orig_class, orig_number, cur_class, cur_number)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?12, ?13)",
        )?;
        let first_id = next_id(&tx, "student")?;
        for (i, r) in plan.students.iter().enumerate() {
            let id = first_id + i as i64;
            stmt.execute(params![
                id,
                r.row_index,
                codec.text("student.student_no", id, &r.student_no)?,
                codec.text("student.name", id, &r.name)?,
                codec.text("student.name_norm", id, &collapse_spaces(&r.name))?,
                codec.text("student.prev_course", id, &r.prev_course)?,
                codec.text("student.prev_grade", id, &r.prev_grade)?,
                codec.opt_int("student.prev_class", id, r.prev_class)?,
                codec.opt_int("student.prev_number", id, r.prev_number)?,
                codec.text("student.next_course", id, &r.next_course)?,
                codec.text("student.next_grade", id, &r.next_grade)?,
                r.next_class,
                r.next_number,
            ])?;
            ids.insert(r.student_no.clone(), id);
        }
    }

    let mut by_class: HashMap<i64, Vec<&RosterRow>> = HashMap::new();
    for student in &plan.students {
        by_class
            .entry(student.next_class.unwrap())
            .or_default()
            .push(student);
    }
    for group in by_class.values_mut() {
        group.sort_unstable_by_key(|r| r.next_number);
    }
    for c in &plan.report.classes {
        tx.execute(
            "INSERT INTO class_state (class, numbering) VALUES (?1, 'original')",
            params![c.class],
        )?;
        // 가져온 결번은 빈 번호로 보관해 나중에 재정렬해도 사라지지 않게 한다.
        let group = by_class
            .get(&c.class)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for gap in &c.gaps {
            let preceding = group.partition_point(|r| r.next_number.unwrap_or(0) < *gap);
            let anchor = preceding
                .checked_sub(1)
                .map(|i| group[i])
                .map(|r| collapse_spaces(&r.name))
                .unwrap_or_default();
            let gid = next_id(&tx, "number_gap")?;
            tx.execute(
                "INSERT INTO number_gap (id, class, number, anchor_key, origin, created_at) VALUES (?1, ?2, ?3, ?4, 'import', ?5)",
                params![gid, c.class, gap, codec.text("number_gap.anchor_key", gid, &anchor)?, ts],
            )?;
        }
    }

    // 동명이인 분리 규칙 자동 생성
    let mut by_name: BTreeMap<String, Vec<&RosterRow>> = BTreeMap::new();
    for r in &plan.students {
        by_name.entry(same_name_key(&r.name)).or_default().push(r);
    }
    for group in by_name.values().filter(|v| v.len() > 1) {
        let rule_id = next_id(&tx, "separation_rule")?;
        tx.execute(
            "INSERT INTO separation_rule (id, kind, origin, enabled, reason, created_at) VALUES (?1, 'same_name', 'auto', 1, ?2, ?3)",
            params![rule_id, codec.text("separation_rule.reason", rule_id, "동명이인")?, ts],
        )?;
        for r in group {
            tx.execute(
                "INSERT INTO separation_member (rule_id, student_id, role) VALUES (?1, ?2, 'member')",
                params![rule_id, ids[&r.student_no]],
            )?;
        }
    }

    tx.execute(
        "UPDATE meta SET target_grade = ?1, class_count = ?2, updated_at = ?3 WHERE id = 1",
        params![plan.report.target_grade, plan.report.class_count, ts],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::PLAIN;
    use crate::test_support::fixture;

    #[test]
    fn parses_sample() {
        let rows = parse_roster(&fixture()).unwrap();
        assert_eq!(rows.len(), 240);
        let first = &rows[0];
        assert_eq!(first.student_no, "2026510398");
        assert_eq!(first.name, "갈매기");
        assert_eq!((first.prev_class, first.prev_number), (Some(1), Some(1)));
        assert_eq!((first.next_class, first.next_number), (Some(2), Some(1)));
    }

    #[test]
    fn plans_sample_import() {
        let plan = plan_import("sample.xlsx", "2학년", parse_roster(&fixture()).unwrap()).unwrap();
        let r = &plan.report;
        assert_eq!((r.total_rows, r.imported), (240, 240));
        assert_eq!(r.class_count, 8);
        assert_eq!(r.target_grade, "2학년");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert!(r.classes.iter().all(|c| c.count == 30 && c.gaps.is_empty()));
        // 동명이인 12그룹(각 2명)
        assert_eq!(r.same_name_groups.len(), 12);
        assert!(r.same_name_groups.iter().all(|g| g.len() == 2));
        assert_eq!(r.roman_name_count, 45);
    }

    #[test]
    fn checks_supported_class_and_number_before_building_summaries() {
        let rows = parse_roster(&fixture()).unwrap();
        let mut above_class = rows.clone();
        above_class[0].next_class = Some(MAX_CLASS_COUNT + 1);
        assert!(plan_import("sample.xlsx", "2학년", above_class).is_err());
        let mut above_number = rows;
        above_number[0].next_number = Some(MAX_IMPORTED_NUMBER + 1);
        assert!(plan_import("sample.xlsx", "2학년", above_number).is_err());
    }

    fn zip_with(name: &str, content: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(content).unwrap();
        archive.finish().unwrap().into_inner()
    }

    fn assert_too_many(bytes: &[u8]) {
        let Err(AppError::InvalidXlsx(message)) = load_workbook(bytes) else {
            panic!("행·셀 한도를 넘으면 파싱 전에 거부해야 합니다.");
        };
        assert!(message.contains("너무 많습니다"), "{message}");
    }

    #[test]
    fn counts_rows_cells_and_strings_while_unzipping() {
        // 파일 위치와 네임스페이스 접두사와 관계없이 센다.
        let rows = "<x:row/>".repeat(MAX_SHEET_ROWS as usize + 1);
        assert_too_many(&zip_with("xl/other/data.xml", rows.as_bytes()));
        let cells = "<c r=\"A1\"/>".repeat(MAX_XLSX_CELLS as usize + 1);
        assert_too_many(&zip_with("xl/worksheets/sheet1.xml", cells.as_bytes()));
        let strings = "<si><t>a</t></si>".repeat(MAX_XLSX_STRINGS as usize + 1);
        assert_too_many(&zip_with("xl/sharedStrings.xml", strings.as_bytes()));

        let mut counter = XmlTagCounter::default();
        io::Write::write_all(
            &mut counter,
            b"<?xml?><row r=\"1\"><c><v>1</v></c><col/><cols></cols><cell/></row>",
        )
        .unwrap();
        assert_eq!((counter.rows, counter.cells, counter.strings), (1, 1, 0));
        // 실제 파일은 한도 안에 있다.
        assert!(load_workbook(&std::fs::read(fixture()).unwrap()).is_ok());
    }

    #[test]
    fn rejects_macro_parts_declared_under_other_names() {
        let cases = [
            (
                "[Content_Types].xml",
                r#"<Override PartName="/xl/data.bin" ContentType="application/vnd.ms-office.vbaProject"/>"#,
            ),
            (
                "[Content_Types].xml",
                r#"<Override PartName="/xl/workbook.xml" ContentType="application/vnd.ms-excel.sheet.macroEnabled.main+xml"/>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationship Type="http://schemas.microsoft.com/office/2006/relationships/xlMacrosheet" Target="other/m1.xml"/>"#,
            ),
        ];
        for (name, content) in cases {
            let Err(AppError::InvalidXlsx(message)) =
                load_workbook(&zip_with(name, content.as_bytes()))
            else {
                panic!("{name}: 매크로 형식을 거부해야 합니다.");
            };
            assert!(message.contains("매크로"), "{name}: {message}");
        }
    }

    #[test]
    fn rejects_xlsx_with_a_macro_project_part() {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        archive
            .start_file(
                "xl/vbaProject.bin",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        let workbook = archive.finish().unwrap().into_inner();
        let Err(AppError::InvalidXlsx(message)) = load_workbook(&workbook) else {
            panic!("매크로 구성 요소를 거부해야 합니다.");
        };
        assert!(message.contains("매크로"));
    }

    /// 샘플에는 없는 경우를 행을 고쳐 확인한다: 나이스 번호 결번, 이전학적 중복, 앞뒤 공백 이름.
    #[test]
    fn plans_numbering_gaps_duplicate_prev_seats_and_spaces() {
        let mut rows = parse_roster(&fixture()).unwrap();
        // 고구마(진급 8-1), GRACE BRIAR(진급 5-2) 행을 빼서 결번을 만든다.
        assert_eq!(
            (rows[1].next_class, rows[1].next_number),
            (Some(8), Some(1))
        );
        assert_eq!(
            (rows[2].next_class, rows[2].next_number),
            (Some(5), Some(2))
        );
        rows.drain(1..3);
        // 이전학적 중복
        rows[2].prev_class = rows[1].prev_class;
        rows[2].prev_number = rows[1].prev_number;
        // 앞뒤 공백
        rows[3].name = format!("{} ", rows[3].name);
        let norm3 = collapse_spaces(&rows[3].name);

        let plan = plan_import("x.xlsx", "2학년", rows).unwrap();
        let r = &plan.report;
        assert_eq!(r.imported, 238);
        assert_eq!(
            r.warnings.iter().filter(|w| w.starts_with("이전 ")).count(),
            1
        );
        let gaps: Vec<(i64, Vec<i64>)> = r
            .classes
            .iter()
            .filter(|c| !c.gaps.is_empty())
            .map(|c| (c.class, c.gaps.clone()))
            .collect();
        assert_eq!(gaps, vec![(5, vec![2]), (8, vec![1])]);

        let dir = tempfile::tempdir().unwrap();
        let mut conn = crate::db::create_new(&dir.path().join("t.mix"), "t").unwrap();
        apply_import(&mut conn, PLAIN, "x.xlsx", b"PK", &plan).unwrap();
        let gaps: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM number_gap WHERE origin='import'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(gaps, 2);
        let norm: String = conn
            .query_row(
                "SELECT name_norm FROM student WHERE name LIKE '% '",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(norm, norm3);
    }

    /// 실제 나이스 파일처럼 2·3학년이 함께 있으면 고른 학년만 가져온다.
    #[test]
    fn splits_a_file_with_two_grades() {
        let rows = parse_roster_bytes(&crate::test_support::two_grade_bytes()).unwrap();
        let grades = preview_grades("두 학년.xlsx", &rows).unwrap();
        let summary: Vec<_> = grades
            .iter()
            .map(|g| (g.grade.as_str(), g.students, g.class_count, &g.error))
            .collect();
        assert_eq!(
            summary,
            vec![("2학년", 120, 8, &None), ("3학년", 120, 8, &None)]
        );

        let plan = plan_import("두 학년.xlsx", "3학년", rows.clone()).unwrap();
        assert!(plan.students.iter().all(|r| r.next_grade == "3학년"));
        assert_eq!(plan.report.target_grade, "3학년");
        assert_eq!((plan.report.total_rows, plan.report.imported), (240, 120));
        assert_eq!(
            plan.report.other_grades,
            vec![GradeCount {
                grade: "2학년".into(),
                students: 120
            }]
        );

        // 한 학년이 미편성이어도 다른 학년은 가져올 수 있다.
        let mut partial = rows;
        for r in partial.iter_mut().filter(|r| r.next_grade == "3학년") {
            r.next_class = None;
        }
        let grades = preview_grades("x.xlsx", &partial).unwrap();
        assert!(grades[0].error.is_none());
        assert!(grades[1].error.as_ref().unwrap().contains("기본 편성"));
        assert!(plan_import("x.xlsx", "2학년", partial.clone()).is_ok());
        assert!(plan_import("x.xlsx", "1학년", partial).is_err());
    }

    #[test]
    fn previews_a_single_grade_file_with_one_option() {
        let grades = preview_grades("sample.xlsx", &parse_roster(&fixture()).unwrap()).unwrap();
        assert_eq!(grades.len(), 1);
        assert_eq!(
            (grades[0].grade.as_str(), grades[0].students),
            ("2학년", 240)
        );
        assert!(preview_grades("x.xlsx", &[]).is_err());
    }

    #[test]
    fn rejects_missing_previous_seat() {
        let mut rows = parse_roster(&fixture()).unwrap();
        rows[0].prev_class = None;
        let err = plan_import("x.xlsx", "2학년", rows).unwrap_err();
        assert!(err.to_string().contains("이전반·이전번호가 비어 있습니다"));
    }

    #[test]
    fn rejects_unassigned_file() {
        let mut rows = parse_roster(&fixture()).unwrap();
        rows[0].next_class = None;
        let err = plan_import("x.xlsx", "2학년", rows).unwrap_err();
        assert!(err.to_string().contains("기본 편성"));
    }

    #[test]
    fn applies_to_new_work_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = crate::db::create_new(&dir.path().join("t.mix"), "t").unwrap();
        let bytes = std::fs::read(fixture()).unwrap();
        let plan =
            plan_import("sample.xlsx", "2학년", parse_roster_bytes(&bytes).unwrap()).unwrap();
        apply_import(&mut conn, PLAIN, "sample.xlsx", &bytes, &plan).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM student", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 240);
        let rules: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM separation_rule WHERE kind='same_name'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rules, 12);
        let gaps: i64 = conn
            .query_row("SELECT COUNT(*) FROM number_gap", [], |r| r.get(0))
            .unwrap();
        assert_eq!(gaps, 0);
        let (no, name, norm): (String, String, String) = conn
            .query_row(
                "SELECT student_no, name, name_norm FROM student WHERE student_no='2026802400'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (no.as_str(), name.as_str(), norm.as_str()),
            ("2026802400", "GRACE BRIAR", "GRACE BRIAR")
        );
        // 두 번 가져오기 거절
        assert!(apply_import(&mut conn, PLAIN, "sample.xlsx", &bytes, &plan).is_err());
    }
}
