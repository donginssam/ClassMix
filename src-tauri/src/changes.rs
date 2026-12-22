//! 반편성 변경(바꾸기·이동·번호·빈 번호·한글 표기)과 되돌리기/다시 실행.
//!
//! 새 상태 계산(재정렬, 번호 밀기 등)은 프런트엔드 순수 함수에서 수행하고, 여기서는
//! 계산 결과를 "변경 묶음"(`ChangeSet`)으로 받아 한 트랜잭션에 적용하고 `change_log`에 남긴다.
//! 변경 묶음은 바꾸기 전·후 값을 모두 담고 있어, 되돌리기는 전·후를 뒤집어 적용하면 된다.
//! 적용 전에 "바꾸기 전" 값이 지금 DB와 같은지 확인해 어긋난 상태 위에 덮어쓰지 않는다.

use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::crypto::Codec;
use crate::db::{data_version, next_id, now, touch, write_tx};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    pub c: i64,
    pub n: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudentMove {
    pub student_id: i64,
    pub from: Seat,
    pub to: Seat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GapRow {
    pub number: i64,
    pub anchor_key: String,
    pub planned_name: Option<String>,
    pub origin: String,
    #[serde(default)]
    pub created_at: Option<String>,
}

/// 한 반의 빈 번호 전체(전·후). 빈 번호는 번호가 서로 얽혀 바뀌므로 반 단위로 통째로 바꾼다.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClassGaps {
    pub class: i64,
    pub before: Vec<GapRow>,
    pub after: Vec<GapRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NumberingChange {
    pub class: i64,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadingChange {
    pub student_id: i64,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferChange {
    pub student_id: i64,
    pub from: bool,
    pub to: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSet {
    /// 'swap' | 'move' | 'renumber' | 'set_number' | 'gap_add' | 'gap_remove' | 'gap_edit' | 'set_reading' | 'set_transfer' | 'reset'
    pub action: String,
    /// 이력에 보여 줄 설명. 예) "김나래 3반 → 5반"
    pub label: String,
    #[serde(default)]
    pub students: Vec<StudentMove>,
    #[serde(default)]
    pub gaps: Vec<ClassGaps>,
    #[serde(default)]
    pub numbering: Vec<NumberingChange>,
    #[serde(default)]
    pub readings: Vec<ReadingChange>,
    /// 전출 예정 표시. v1 파일의 이력에는 없다.
    #[serde(default)]
    pub transfers: Vec<TransferChange>,
}

const ACTIONS: &[&str] = &[
    "swap",
    "move",
    "renumber",
    "set_number",
    "gap_add",
    "gap_remove",
    "gap_edit",
    "set_reading",
    "set_transfer",
    "reset",
];

impl ChangeSet {
    fn is_empty(&self) -> bool {
        self.students.iter().all(|m| m.from == m.to)
            && self.gaps.iter().all(|g| g.before == g.after)
            && self.numbering.iter().all(|n| n.from == n.to)
            && self.readings.iter().all(|r| r.from == r.to)
            && self.transfers.iter().all(|t| t.from == t.to)
    }

    /// 전·후를 뒤집은 변경 묶음(되돌리기용)
    fn inverse(&self) -> ChangeSet {
        ChangeSet {
            action: self.action.clone(),
            label: self.label.clone(),
            students: self
                .students
                .iter()
                .map(|m| StudentMove {
                    student_id: m.student_id,
                    from: m.to,
                    to: m.from,
                })
                .collect(),
            gaps: self
                .gaps
                .iter()
                .map(|g| ClassGaps {
                    class: g.class,
                    before: g.after.clone(),
                    after: g.before.clone(),
                })
                .collect(),
            numbering: self
                .numbering
                .iter()
                .map(|n| NumberingChange {
                    class: n.class,
                    from: n.to.clone(),
                    to: n.from.clone(),
                })
                .collect(),
            readings: self
                .readings
                .iter()
                .map(|r| ReadingChange {
                    student_id: r.student_id,
                    from: r.to.clone(),
                    to: r.from.clone(),
                })
                .collect(),
            transfers: self
                .transfers
                .iter()
                .map(|t| TransferChange {
                    student_id: t.student_id,
                    from: t.to,
                    to: t.from,
                })
                .collect(),
        }
    }
}

/// 직접 만드는 빈 번호의 가장 큰 번호(프런트엔드 `MAX_STUDENT_NUMBER`와 같음).
pub const MAX_MANUAL_GAP_NUMBER: i64 = 99;

fn stale() -> AppError {
    AppError::InvalidInput(
        "화면의 반편성 상태가 파일과 다릅니다. 화면을 새로 고친 뒤 다시 시도해 주세요.".into(),
    )
}

fn normalize_reading(s: &Option<String>) -> Option<String> {
    s.as_ref()
        .map(|v| v.chars().filter(|c| !c.is_whitespace()).collect::<String>())
        .filter(|v| !v.is_empty())
}

fn gap_sort_key(g: &GapRow) -> (i64, String, Option<String>, String) {
    (
        g.number,
        g.anchor_key.clone(),
        g.planned_name.clone(),
        g.origin.clone(),
    )
}

fn current_gaps(tx: &Transaction, codec: Codec, class: i64) -> AppResult<Vec<GapRow>> {
    let mut stmt = tx.prepare(
        "SELECT number, anchor_key, planned_name, origin, created_at, id FROM number_gap WHERE class = ?1 ORDER BY number",
    )?;
    let mut out = Vec::new();
    let mut rows = stmt.query(params![class])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(5)?;
        out.push(GapRow {
            number: r.get(0)?,
            anchor_key: codec.get_text("number_gap.anchor_key", id, r.get(1)?)?,
            planned_name: codec.get_opt_text("number_gap.planned_name", id, r.get(2)?)?,
            origin: r.get(3)?,
            created_at: r.get(4)?,
        });
    }
    Ok(out)
}

/// 변경 묶음을 트랜잭션 안에서 적용한다. "바꾸기 전" 값이 지금 상태와 다르면 오류.
/// 새 변경일 때만 검사하는 제한(되돌리기·다시 실행은 이미 저장된 상태를 되살리므로 검사하지 않는다).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Replay {
    New,
    History,
}

/// 99번을 넘는 직접 만든 빈 번호 수
fn manual_gaps_over_limit(rows: &[GapRow]) -> usize {
    rows.iter()
        .filter(|r| r.origin == "manual" && r.number > MAX_MANUAL_GAP_NUMBER)
        .count()
}

fn apply_in_tx(
    tx: &Transaction,
    codec: Codec,
    cs: &ChangeSet,
    class_count: i64,
    replay: Replay,
) -> AppResult<()> {
    for m in &cs.students {
        let cur: Option<(i64, i64)> = tx
            .query_row(
                "SELECT cur_class, cur_number FROM student WHERE id = ?1",
                params![m.student_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((c, n)) = cur else {
            return Err(AppError::InvalidInput(format!(
                "학생을 찾을 수 없습니다: {}",
                m.student_id
            )));
        };
        if (c, n) != (m.from.c, m.from.n) {
            return Err(stale());
        }
        if m.to.c < 1 || m.to.c > class_count || m.to.n < 1 {
            return Err(AppError::InvalidInput(format!(
                "반·번호가 범위를 벗어났습니다: {}반 {}번",
                m.to.c, m.to.n
            )));
        }
        tx.execute(
            "UPDATE student SET cur_class = ?1, cur_number = ?2 WHERE id = ?3",
            params![m.to.c, m.to.n, m.student_id],
        )?;
    }

    for g in &cs.gaps {
        let mut now_rows: Vec<_> = current_gaps(tx, codec, g.class)?
            .iter()
            .map(gap_sort_key)
            .collect();
        let mut before: Vec<_> = g.before.iter().map(gap_sort_key).collect();
        now_rows.sort();
        before.sort();
        if now_rows != before {
            return Err(stale());
        }
        // 새 변경은 99번을 넘는 직접 만든 빈 번호를 늘릴 수 없다. 이전 버전에서 이미 저장한 것은
        // 그대로 두고(이름 바꾸기 등은 허용), 되돌리기·다시 실행은 저장된 상태를 되살리므로 검사하지 않는다.
        if replay == Replay::New
            && manual_gaps_over_limit(&g.after) > manual_gaps_over_limit(&g.before)
        {
            return Err(AppError::InvalidInput(format!(
                "빈 번호는 {MAX_MANUAL_GAP_NUMBER}번까지만 만들 수 있습니다."
            )));
        }
        tx.execute("DELETE FROM number_gap WHERE class = ?1", params![g.class])?;
        let ts = now();
        for row in &g.after {
            if !matches!(row.origin.as_str(), "manual" | "import") || row.number < 1 {
                return Err(AppError::InvalidInput(
                    "빈 번호 값이 잘못되었습니다.".into(),
                ));
            }
            let gid = next_id(tx, "number_gap")?;
            tx.execute(
                "INSERT INTO number_gap (id, class, number, anchor_key, planned_name, origin, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    gid,
                    g.class,
                    row.number,
                    codec.text("number_gap.anchor_key", gid, &row.anchor_key)?,
                    codec.opt_text("number_gap.planned_name", gid, row.planned_name.as_deref())?,
                    row.origin,
                    row.created_at.clone().unwrap_or_else(|| ts.clone())
                ],
            )?;
        }
    }

    for nc in &cs.numbering {
        if !matches!(nc.to.as_str(), "original" | "sorted") {
            return Err(AppError::InvalidInput(
                "번호 상태 값이 잘못되었습니다.".into(),
            ));
        }
        let cur: Option<String> = tx
            .query_row(
                "SELECT numbering FROM class_state WHERE class = ?1",
                params![nc.class],
                |r| r.get(0),
            )
            .optional()?;
        if cur.as_deref().unwrap_or("original") != nc.from {
            return Err(stale());
        }
        tx.execute(
            "INSERT INTO class_state (class, numbering) VALUES (?1, ?2)
             ON CONFLICT(class) DO UPDATE SET numbering = excluded.numbering",
            params![nc.class, nc.to],
        )?;
    }

    for rc in &cs.readings {
        let raw: Option<Value> = tx
            .query_row(
                "SELECT sort_name FROM student WHERE id = ?1",
                params![rc.student_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else {
            return Err(AppError::InvalidInput(format!(
                "학생을 찾을 수 없습니다: {}",
                rc.student_id
            )));
        };
        let cur = codec.get_opt_text("student.sort_name", rc.student_id, raw)?;
        if normalize_reading(&cur) != normalize_reading(&rc.from) {
            return Err(stale());
        }
        if let Some(v) = normalize_reading(&rc.to)
            && !v.chars().all(|c| ('가'..='힣').contains(&c))
        {
            return Err(AppError::InvalidInput(
                "한글 표기는 한글(완성형)만 입력할 수 있습니다.".into(),
            ));
        }
        tx.execute(
            "UPDATE student SET sort_name = ?1 WHERE id = ?2",
            params![
                codec.opt_text(
                    "student.sort_name",
                    rc.student_id,
                    normalize_reading(&rc.to).as_deref()
                )?,
                rc.student_id
            ],
        )?;
    }

    for t in &cs.transfers {
        let n = tx.execute(
            "UPDATE student SET transfer_out = ?1 WHERE id = ?2 AND transfer_out = ?3",
            params![t.to, t.student_id, t.from],
        )?;
        if n != 1 {
            return Err(stale());
        }
    }

    // 결과 검사: 같은 반 번호 중복(학생·빈 번호 포함)
    let dup: Option<(i64, i64)> = tx
        .query_row(
            "SELECT c, n FROM (
               SELECT cur_class AS c, cur_number AS n FROM student
               UNION ALL SELECT class, number FROM number_gap
             ) GROUP BY c, n HAVING COUNT(*) > 1 LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((c, n)) = dup {
        return Err(AppError::InvalidInput(format!(
            "{c}반 {n}번이 겹칩니다. 변경을 적용하지 않았습니다."
        )));
    }
    touch(tx, &now())?;
    Ok(())
}

fn class_count(conn: &Connection) -> AppResult<i64> {
    let n: Option<i64> = conn.query_row("SELECT class_count FROM meta WHERE id = 1", [], |r| {
        r.get(0)
    })?;
    n.ok_or_else(|| AppError::InvalidInput("XLSX를 먼저 가져와 주세요.".into()))
}

#[derive(Debug, Clone, Copy)]
pub struct UndoTarget {
    id: i64,
    data_version: i64,
}

/// 새 변경을 적용하고 이력에 남긴다. 되돌린 뒤 남아 있던 "다시 실행" 기록은 지운다.
pub fn apply_change(
    conn: &mut Connection,
    codec: Codec,
    cs: &ChangeSet,
) -> AppResult<Option<UndoTarget>> {
    if !ACTIONS.contains(&cs.action.as_str()) {
        return Err(AppError::InvalidInput(format!(
            "알 수 없는 변경: {}",
            cs.action
        )));
    }
    if cs.is_empty() {
        return Ok(None);
    }
    let tx = write_tx(conn)?;
    let cc = class_count(&tx)?;
    apply_in_tx(&tx, codec, cs, cc, Replay::New)?;
    tx.execute("DELETE FROM change_log WHERE undone = 1", [])?;
    let seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM change_log",
        [],
        |r| r.get(0),
    )?;
    let payload =
        serde_json::to_string(cs).map_err(|e| AppError::Other(format!("이력 저장 오류: {e}")))?;
    let id = next_id(&tx, "change_log")?;
    tx.execute(
        "INSERT INTO change_log (id, seq, action, payload, undone, created_at) VALUES (?1, ?2, ?3, ?4, 0, ?5)",
        params![
            id,
            seq,
            cs.action,
            codec.text("change_log.payload", id, &payload)?,
            now()
        ],
    )?;
    let target = UndoTarget {
        id,
        data_version: data_version(&tx)?,
    };
    tx.commit()?;
    Ok(Some(target))
}

fn load_payload(codec: Codec, id: i64, raw: Value) -> AppResult<ChangeSet> {
    let s = codec.get_text("change_log.payload", id, raw)?;
    serde_json::from_str(&s).map_err(|e| AppError::Other(format!("이력을 읽을 수 없습니다: {e}")))
}

/// 마지막 변경을 되돌린다. 되돌린 변경의 설명을 돌려준다(없으면 None).
pub fn undo(conn: &mut Connection, codec: Codec) -> AppResult<Option<String>> {
    replay_history(conn, codec, HistoryAction::Undo(None))
}

pub fn undo_if_latest(
    conn: &mut Connection,
    codec: Codec,
    target: UndoTarget,
) -> AppResult<Option<String>> {
    replay_history(conn, codec, HistoryAction::Undo(Some(target)))
}

/// 되돌린 변경 중 가장 오래된 것을 다시 적용한다.
pub fn redo(conn: &mut Connection, codec: Codec) -> AppResult<Option<String>> {
    replay_history(conn, codec, HistoryAction::Redo)
}

enum HistoryAction {
    Undo(Option<UndoTarget>),
    Redo,
}

fn replay_history(
    conn: &mut Connection,
    codec: Codec,
    action: HistoryAction,
) -> AppResult<Option<String>> {
    let tx = write_tx(conn)?;
    let (query, target, undone) = match action {
        HistoryAction::Undo(target) => (
            "SELECT id, payload FROM change_log WHERE undone = 0 ORDER BY seq DESC LIMIT 1",
            target,
            true,
        ),
        HistoryAction::Redo => (
            "SELECT id, payload FROM change_log WHERE undone = 1 ORDER BY seq ASC LIMIT 1",
            None,
            false,
        ),
    };
    if let Some(target) = target
        && data_version(&tx)? != target.data_version
    {
        return Ok(None);
    }
    let cc = class_count(&tx)?;
    let row: Option<(i64, Value)> = tx
        .query_row(query, [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((id, payload)) = row else {
        return Ok(None);
    };
    if target.is_some_and(|target| target.id != id) {
        return Ok(None);
    }
    let cs = load_payload(codec, id, payload)?;
    if undone {
        apply_in_tx(&tx, codec, &cs.inverse(), cc, Replay::History)?;
    } else {
        apply_in_tx(&tx, codec, &cs, cc, Replay::History)?;
    }
    tx.execute(
        "UPDATE change_log SET undone = ?1 WHERE id = ?2",
        params![undone, id],
    )?;
    tx.commit()?;
    Ok(Some(cs.label))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub seq: i64,
    pub action: String,
    pub label: String,
    /// 이 변경으로 반·번호가 바뀐 학생 id
    pub student_ids: Vec<i64>,
    pub undone: bool,
    pub created_at: String,
}

/// 이력 한 줄에서 변경 묶음을 풀어야 얻는 부분.
#[derive(Debug, Clone)]
struct Summary {
    label: String,
    student_ids: Vec<i64>,
}

/// 이력 요약 캐시. 보드를 다시 읽을 때마다 이력(최대 수백 건)을 모두 복호화·파싱하지 않도록,
/// 행 id별로 저장된 payload 원문과 그 요약을 기억한다. 원문이 그대로일 때만 재사용하므로
/// (암호화한 값은 쓸 때마다 nonce가 달라 원문이 바뀐다) 행이 지워지고 id가 다시 쓰이거나,
/// 암호화 설정·비밀번호가 바뀌어도 낡은 요약을 내놓지 않는다.
#[derive(Debug, Default)]
pub struct HistoryCache(HashMap<i64, (Value, Summary)>);

fn summarize(codec: Codec, id: i64, payload: Value) -> AppResult<Summary> {
    let cs = load_payload(codec, id, payload)?;
    Ok(Summary {
        student_ids: cs
            .students
            .iter()
            .filter(|m| m.from.c != m.to.c)
            .map(|m| m.student_id)
            .collect(),
        label: cs.label,
    })
}

/// 변경 이력(최근 것 먼저). 되돌린 항목도 포함한다. (캐시 없이 읽는 테스트용)
#[cfg(test)]
pub fn history(conn: &Connection, codec: Codec, limit: i64) -> AppResult<Vec<HistoryEntry>> {
    history_cached(conn, codec, limit, &mut HistoryCache::default())
}

/// [`history`]와 같되, 바뀌지 않은 행은 캐시의 요약을 쓴다. 캐시에는 이번에 읽은 행만 남긴다.
pub fn history_cached(
    conn: &Connection,
    codec: Codec,
    limit: i64,
    cache: &mut HistoryCache,
) -> AppResult<Vec<HistoryEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, seq, action, payload, undone, created_at FROM change_log ORDER BY seq DESC LIMIT ?1",
    )?;
    let rows = stmt
        .query_map(params![limit], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Value>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut old = std::mem::take(&mut cache.0);
    let mut out = Vec::with_capacity(rows.len());
    for (id, seq, action, payload, undone, created_at) in rows {
        let summary = match old.remove(&id) {
            Some((raw, summary)) if raw == payload => summary,
            _ => summarize(codec, id, payload.clone())?,
        };
        out.push(HistoryEntry {
            id,
            seq,
            action,
            label: summary.label.clone(),
            student_ids: summary.student_ids.clone(),
            undone,
            created_at,
        });
        cache.0.insert(id, (payload, summary));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::PLAIN;
    use crate::test_support::sample_db;

    fn seat(conn: &Connection, id: i64) -> (i64, i64) {
        conn.query_row(
            "SELECT cur_class, cur_number FROM student WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    }

    fn mv(id: i64, from: (i64, i64), to: (i64, i64)) -> ChangeSet {
        ChangeSet {
            action: "move".into(),
            label: "이동".into(),
            students: vec![StudentMove {
                student_id: id,
                from: Seat {
                    c: from.0,
                    n: from.1,
                },
                to: Seat { c: to.0, n: to.1 },
            }],
            gaps: vec![],
            numbering: vec![NumberingChange {
                class: to.0,
                from: "original".into(),
                to: "sorted".into(),
            }],
            transfers: vec![],
            readings: vec![],
        }
    }

    #[test]
    fn apply_undo_redo_and_persist_history() {
        let (_d, mut conn) = sample_db();
        let from = seat(&conn, 1);
        let to = (if from.0 == 1 { 2 } else { 1 }, 99);
        apply_change(&mut conn, PLAIN, &mv(1, from, to)).unwrap();
        assert_eq!(seat(&conn, 1), to);
        // 같은 변경을 다시 보내면 상태가 어긋나 거절
        assert!(apply_change(&mut conn, PLAIN, &mv(1, from, to)).is_err());
        assert_eq!(undo(&mut conn, PLAIN).unwrap().as_deref(), Some("이동"));
        assert_eq!(seat(&conn, 1), from);
        let ns: String = conn
            .query_row(
                "SELECT numbering FROM class_state WHERE class = ?1",
                [to.0],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ns, "original");
        assert_eq!(undo(&mut conn, PLAIN).unwrap(), None);
        assert_eq!(redo(&mut conn, PLAIN).unwrap().as_deref(), Some("이동"));
        assert_eq!(seat(&conn, 1), to);
        assert_eq!(redo(&mut conn, PLAIN).unwrap(), None);
        let h = history(&conn, PLAIN, 10).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].student_ids, vec![1]);
        assert!(!h[0].undone);
    }

    #[test]
    fn cached_history_matches_fresh_history_when_ids_are_reused() {
        let (_d, mut conn) = sample_db();
        let mut cache = HistoryCache::default();
        let a = seat(&conn, 1);
        let a_to = (if a.0 == 1 { 2 } else { 1 }, 99);
        apply_change(&mut conn, PLAIN, &mv(1, a, a_to)).unwrap();
        let h = history_cached(&conn, PLAIN, 10, &mut cache).unwrap();
        assert_eq!((h[0].id, h[0].student_ids.clone()), (1, vec![1]));

        // 되돌린 뒤 새 변경을 하면 되돌린 행이 지워지고 같은 id가 다시 쓰인다: 캐시의 낡은 요약이 나오면 안 된다.
        undo(&mut conn, PLAIN).unwrap();
        assert!(history_cached(&conn, PLAIN, 10, &mut cache).unwrap()[0].undone);
        let b = seat(&conn, 2);
        let b_to = (if b.0 == 1 { 2 } else { 1 }, 98);
        let mut cs = mv(2, b, b_to);
        cs.label = "다른 이동".into();
        apply_change(&mut conn, PLAIN, &cs).unwrap();
        let cached = history_cached(&conn, PLAIN, 10, &mut cache).unwrap();
        assert_eq!(cached[0].id, 1, "id가 다시 쓰이는 경우를 시험한다");
        assert_eq!(cached[0].label, "다른 이동");
        assert_eq!(cached[0].student_ids, vec![2]);
        assert!(!cached[0].undone);
        let fresh = history(&conn, PLAIN, 10).unwrap();
        assert_eq!(
            serde_json::to_value(&cached).unwrap(),
            serde_json::to_value(&fresh).unwrap()
        );
        // 캐시에는 이번에 읽은 행만 남는다
        assert_eq!(cache.0.len(), fresh.len());
    }

    #[test]
    fn rejects_duplicate_seat_and_leaves_state() {
        let (_d, mut conn) = sample_db();
        let a = seat(&conn, 1);
        let b = seat(&conn, 2);
        let mut cs = mv(1, a, b);
        cs.numbering.clear();
        let err = apply_change(&mut conn, PLAIN, &cs).unwrap_err();
        assert!(err.to_string().contains("겹칩니다"));
        assert_eq!(seat(&conn, 1), a);
        assert!(history(&conn, PLAIN, 10).unwrap().is_empty());
    }

    #[test]
    fn rejects_manual_gap_above_the_limit() {
        let (_d, mut conn) = sample_db();
        let row = |number| GapRow {
            number,
            anchor_key: "x".into(),
            planned_name: None,
            origin: "manual".into(),
            created_at: None,
        };
        let before = current_gaps(&conn.transaction().unwrap(), PLAIN, 2).unwrap();
        let cs = |n| ChangeSet {
            action: "gap_add".into(),
            label: "빈 번호".into(),
            students: vec![],
            gaps: vec![ClassGaps {
                class: 2,
                before: before.clone(),
                after: [before.clone(), vec![row(n)]].concat(),
            }],
            numbering: vec![],
            transfers: vec![],
            readings: vec![],
        };
        let err = apply_change(&mut conn, PLAIN, &cs(MAX_MANUAL_GAP_NUMBER + 1)).unwrap_err();
        assert!(err.to_string().contains("99번까지"));
        assert!(history(&conn, PLAIN, 10).unwrap().is_empty());
        apply_change(&mut conn, PLAIN, &cs(MAX_MANUAL_GAP_NUMBER)).unwrap();
    }

    #[test]
    fn gaps_saved_above_the_limit_by_an_older_version_still_undo_and_redo() {
        let (_d, mut conn) = sample_db();
        let row = |number, planned: Option<&str>| GapRow {
            number,
            anchor_key: "x".into(),
            planned_name: planned.map(Into::into),
            origin: "manual".into(),
            created_at: Some("2026-01-01T00:00:00+09:00".into()),
        };
        let before = current_gaps(&conn.transaction().unwrap(), PLAIN, 2).unwrap();
        // 이전 버전이 저장한 120번 빈 번호
        let legacy = [before.clone(), vec![row(120, None)]].concat();
        conn.execute(
            "INSERT INTO number_gap (id, class, number, anchor_key, origin, created_at)
             VALUES (9999, 2, 120, 'x', 'manual', '2026-01-01T00:00:00+09:00')",
            [],
        )
        .unwrap();
        // 그 빈 번호를 지우는 변경 → 되돌리기·다시 실행은 99번 제한에 막히지 않는다
        let remove = ChangeSet {
            action: "gap_remove".into(),
            label: "지우기".into(),
            students: vec![],
            gaps: vec![ClassGaps {
                class: 2,
                before: legacy.clone(),
                after: before.clone(),
            }],
            numbering: vec![],
            transfers: vec![],
            readings: vec![],
        };
        apply_change(&mut conn, PLAIN, &remove).unwrap();
        assert!(undo(&mut conn, PLAIN).unwrap().is_some());
        assert!(redo(&mut conn, PLAIN).unwrap().is_some());
        undo(&mut conn, PLAIN).unwrap();
        // 이미 있는 99번 초과 빈 번호의 이름 바꾸기는 새로 늘리는 것이 아니므로 허용한다
        let renamed = [before.clone(), vec![row(120, Some("전입생"))]].concat();
        apply_change(
            &mut conn,
            PLAIN,
            &ChangeSet {
                action: "gap_edit".into(),
                label: "이름".into(),
                students: vec![],
                gaps: vec![ClassGaps {
                    class: 2,
                    before: legacy,
                    after: renamed,
                }],
                numbering: vec![],
                transfers: vec![],
                readings: vec![],
            },
        )
        .unwrap();
    }

    #[test]
    fn rejects_out_of_range_class() {
        let (_d, mut conn) = sample_db();
        let a = seat(&conn, 1);
        assert!(apply_change(&mut conn, PLAIN, &mv(1, a, (9, 1))).is_err());
    }

    #[test]
    fn gap_snapshot_must_match() {
        let (_d, mut conn) = sample_db();
        // 1반에는 가져온 결번 26번이 있다
        let before = vec![GapRow {
            number: 26,
            anchor_key: "x".into(),
            planned_name: None,
            origin: "import".into(),
            created_at: None,
        }];
        let cs = ChangeSet {
            action: "gap_remove".into(),
            label: "x".into(),
            students: vec![],
            gaps: vec![ClassGaps {
                class: 1,
                before,
                after: vec![],
            }],
            numbering: vec![],
            transfers: vec![],
            readings: vec![],
        };
        // 기준 키가 다르므로 어긋남
        assert!(apply_change(&mut conn, PLAIN, &cs).is_err());
    }

    #[test]
    fn transfer_flag_applies_undoes_and_rejects_stale_values() {
        let (_d, mut conn) = sample_db();
        let from = seat(&conn, 1);
        let flag = |conn: &Connection| -> bool {
            conn.query_row("SELECT transfer_out FROM student WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap()
        };
        let mut cs = mv(1, from, (from.0, 50));
        cs.action = "set_transfer".into();
        cs.transfers = vec![TransferChange {
            student_id: 1,
            from: false,
            to: true,
        }];
        apply_change(&mut conn, PLAIN, &cs).unwrap();
        assert_eq!((seat(&conn, 1), flag(&conn)), ((from.0, 50), true));
        undo(&mut conn, PLAIN).unwrap();
        assert_eq!((seat(&conn, 1), flag(&conn)), (from, false));
        redo(&mut conn, PLAIN).unwrap();
        assert!(flag(&conn));
        // 이미 전출 예정인 학생을 다시 표시하는 변경은 화면이 낡은 것이다.
        cs.students.clear();
        cs.numbering.clear();
        assert!(apply_change(&mut conn, PLAIN, &cs).is_err());
    }

    #[test]
    fn new_change_clears_redo_and_validates_reading() {
        let (_d, mut conn) = sample_db();
        let r = |from: Option<&str>, to: Option<&str>| ChangeSet {
            action: "set_reading".into(),
            label: "한글 표기".into(),
            students: vec![],
            gaps: vec![],
            numbering: vec![],
            transfers: vec![],
            readings: vec![ReadingChange {
                student_id: 1,
                from: from.map(Into::into),
                to: to.map(Into::into),
            }],
        };
        apply_change(&mut conn, PLAIN, &r(None, Some("가 나"))).unwrap();
        let v: Option<String> = conn
            .query_row("SELECT sort_name FROM student WHERE id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v.as_deref(), Some("가나"));
        undo(&mut conn, PLAIN).unwrap();
        apply_change(&mut conn, PLAIN, &r(None, Some("다라"))).unwrap();
        assert_eq!(redo(&mut conn, PLAIN).unwrap(), None);
        assert!(apply_change(&mut conn, PLAIN, &r(Some("다라"), Some("ABC"))).is_err());
    }
}
