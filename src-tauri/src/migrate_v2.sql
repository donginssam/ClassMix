-- v1 → v2: 전출 예정 표시(1이면 전출 예정). 번호는 반의 나머지 학생과 따로 50번부터 매긴다.
ALTER TABLE student ADD COLUMN transfer_out INTEGER NOT NULL DEFAULT 0 CHECK (transfer_out IN (0, 1));
