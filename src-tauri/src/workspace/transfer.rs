//! XLSX와 PDF 미리보기, 매핑 및 학년 병합 내보내기.
use super::{AppState, WorkFile, snapshot::workspace_info};
use crate::crypto;
use crate::error::{AppError, AppResult};
use crate::export::{self, ExportReport};
use crate::paths::{ensure_extension, file_name, has_extension, read_document};
use crate::roster::{self, PdfApplyReport, PdfLink, PdfRowInput};
use crate::xlsx_import::{GradeCount, GradeOption};
use crate::{db, xlsx_import};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PDF_ROWS: usize = 10_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct XlsxPreview {
    pub sha256: String,
    pub grades: Vec<GradeOption>,
}

pub(crate) fn preview_xlsx_file(path: &Path) -> AppResult<XlsxPreview> {
    let bytes = xlsx_import::read_xlsx_file(path)?;
    let rows = xlsx_import::parse_roster_bytes(&bytes)?;
    Ok(XlsxPreview {
        sha256: db::sha256_hex(&bytes),
        grades: xlsx_import::preview_grades(&file_name(path), &rows)?,
    })
}

pub(crate) fn pdf_preview(path: &Path) -> AppResult<Vec<u8>> {
    let mut bytes = read_pdf(path)?;
    let mut response = db::sha256_hex(&bytes).into_bytes();
    response.append(&mut bytes);
    Ok(response)
}

fn read_pdf(path: &Path) -> AppResult<Vec<u8>> {
    if !has_extension(path, "pdf") {
        return Err(AppError::InvalidInput("PDF 파일이 아닙니다.".into()));
    }
    read_document(path, MAX_PDF_BYTES, "PDF")
}

/// 검토한 PDF와 같은 내용일 때만 바이트를 돌려준다. 확인한 해시는 저장할 때 그대로 쓴다.
pub(super) fn read_reviewed_pdf(path: &Path, expected_sha256: &str) -> AppResult<Vec<u8>> {
    let bytes = read_pdf(path)?;
    if db::sha256_hex(&bytes) != expected_sha256 {
        return Err(AppError::InvalidInput(
            "검토한 뒤 PDF가 바뀌었습니다. PDF를 다시 불러와 주세요.".into(),
        ));
    }
    Ok(bytes)
}

pub(crate) fn apply_pdf_mapping(
    state: &AppState,
    session_id: u64,
    path: String,
    sha256: String,
    rows: Vec<PdfRowInput>,
    links: Vec<PdfLink>,
) -> AppResult<PdfApplyReport> {
    if rows.len() > MAX_PDF_ROWS || links.len() > rows.len() {
        return Err(AppError::InvalidInput(
            "반영할 PDF 학생 행 또는 연결이 너무 많습니다.".into(),
        ));
    }
    let src = PathBuf::from(&path);
    let file_name = file_name(&src);
    let bytes = read_reviewed_pdf(&src, &sha256)?;
    state.with_writable_file(session_id, |wf| {
        let report = roster::apply_pdf(
            &mut wf.conn,
            codec!(wf),
            &file_name,
            &bytes,
            &sha256,
            &rows,
            &links,
        )?;
        wf.invalidate_roster();
        Ok(report)
    })
}

/// 함께 내보낼 다른 학년 작업 파일
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeFile {
    pub(super) path: String,
    pub(super) password: Option<String>,
}

/// 세션 잠금을 유지한 채 암호와 병합 가능 여부까지 확인한 뒤에만 변환한다.
pub(super) fn with_merge_file<T>(
    state: &AppState,
    session_id: u64,
    file: &MergeFile,
    upgrade: bool,
    check: impl FnOnce(&WorkFile, &WorkFile) -> AppResult<T>,
) -> AppResult<T> {
    state.with_session(session_id, |wf| {
        let path = Path::new(&file.path);
        wf.ensure_not_current(
            path,
            "지금 열려 있는 작업 파일입니다. 다른 학년 파일을 골라 주세요.",
        )?;
        let (conn, plan) = db::inspect(path)?;
        let mut other = WorkFile::new(path.to_path_buf(), conn, plan.read_only())?;
        if let Some(header) = crypto::header(&other.conn)? {
            let password = file.password.as_deref().ok_or(AppError::Locked)?;
            other.cipher = Some(crypto::unlock(&header, password)?);
        }
        let (_, result) = plan.finish(&other.conn, upgrade, || {
            workspace_info(&other)?;
            check(wf, &other)
        })?;
        Ok(result)
    })
}

/// 열린 작업 파일의 원본 XLSX에 든 진급학년과 학생 수
pub(crate) fn source_grades(state: &AppState) -> AppResult<Vec<GradeCount>> {
    state.with_file(|wf| export::source_grades(&wf.conn, codec!(wf)))
}

pub(crate) fn check_merge(
    state: &AppState,
    session_id: u64,
    file: &MergeFile,
    upgrade: bool,
) -> AppResult<Vec<GradeCount>> {
    with_merge_file(state, session_id, file, upgrade, |wf, other| {
        export::check_merge(&wf.conn, codec!(wf), (&other.conn, codec!(other)))
    })
}

pub(crate) fn export_xlsx(
    state: &AppState,
    session_id: u64,
    path: String,
    merge: Option<MergeFile>,
) -> AppResult<ExportReport> {
    let target = ensure_extension(&path, "xlsx");
    let export = |wf: &WorkFile, other: Option<&WorkFile>| {
        wf.ensure_not_current(&target, "작업 파일 자리에 저장할 수 없습니다.")?;
        let part = other.map(|other| (&other.conn, codec!(other)));
        export::export_xlsx(&wf.conn, codec!(wf), part, &target)
    };
    match merge {
        Some(file) => with_merge_file(state, session_id, &file, false, |wf, other| {
            export(wf, Some(other))
        }),
        None => state.with_session(session_id, |wf| export(wf, None)),
    }
}
