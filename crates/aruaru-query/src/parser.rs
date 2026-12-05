//! 軽量 SQL サブセットパーサ
//!
//! 完全な SQL パーサではなく、v0.3 で pgwire を動かすために必要な
//! 文を分類・抽出する最小実装。コンパイル安定性を最優先。

use aruaru_core::catalog::ColumnType;

/// 表の中で NULL を表す内部の値。引用符なしの `NULL` だけがこれになり、文字列の `'NULL'` とは別。
/// NUL 文字を含む SQL は受け付けない(PostgreSQL の文字列にも入らない)ので、利用者の値とは重ならない。
pub const NULL_CELL: &str = "\u{0}NULL";

/// 型付き列定義
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnDef {
    pub name: String,
    pub ty: ColumnType,
}

/// `ON CONFLICT ... DO ...` の挙動
#[derive(Debug, Clone, PartialEq)]
pub enum ConflictAction {
    /// DO NOTHING — 既存行があれば何もしない (冪等な「無ければ作る」)
    DoNothing,
    /// DO UPDATE SET col = value [, ...] — 既存行のみ指定列を更新
    DoUpdate(Vec<(String, ConflictValue)>),
}

/// DO UPDATE SET の右辺値。リテラルか、`EXCLUDED.col`(INSERTしようとした新しい値)か。
#[derive(Debug, Clone, PartialEq)]
pub enum ConflictValue {
    Literal(String),
    /// `EXCLUDED.col_name` — INSERT側の新しい値を使う (PostgreSQL互換)
    Excluded(String),
}

/// パース結果の文
#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    CreateTable {
        table: String,
        columns: Vec<ColumnDef>,
    },
    Insert {
        table: String,
        columns: Vec<String>,
        values: Vec<String>,
    },
    /// INSERT ... ON CONFLICT (col) DO UPDATE SET ... / DO NOTHING
    ///
    /// open-runo 互換のUPSERT構文。`aruaru-db` はテーブルの先頭列を常にPKとして
    /// 扱うため、`conflict_column` はドキュメント目的の検証にのみ使い、実際の
    /// 衝突判定は行(row)の先頭列(PK)の重複で行う。
    Upsert {
        table: String,
        columns: Vec<String>,
        values: Vec<String>,
        /// ON CONFLICT (col) の col。省略時 (`ON CONFLICT DO ...`) は None。
        conflict_column: Option<String>,
        action: ConflictAction,
    },
    Select {
        table: String,
        /// None = SELECT *
        columns: Option<Vec<String>>,
        /// WHERE col = 'value'
        filter: Option<Filter>,
    },
    /// `SELECT ... FROM t [WHERE ...] ORDER BY col [ASC|DESC]`(並べる列は1つ)
    SelectOrdered {
        table: String,
        columns: Option<Vec<String>>,
        filter: Option<Filter>,
        order_by: String,
        descending: bool,
    },
    Delete {
        table: String,
        filter: Option<Filter>,
    },
    Update {
        table: String,
        /// SET col = 'value' (単一列)
        set: (String, String),
        filter: Option<Filter>,
    },
    DropTable {
        table: String,
    },
    /// トランザクション開始 (BEGIN / START TRANSACTION)
    Begin,
    /// トランザクションコミット (COMMIT)
    TxnCommit,
    /// トランザクションロールバック (ROLLBACK)
    Rollback,
    /// Git-on-SQL 関数呼び出し: SELECT aruaru_xxx('arg')
    AruaruFn {
        name: String,
        arg: Option<String>,
    },
    /// SELECT * FROM aruaru_log
    AruaruLog {
        limit: Option<usize>,
    },
    /// `SELECT ... FROM table WHERE pk = 'v' AS OF COMMIT 'commit_id'`
    ///
    /// VersionLessAPI + Git 版管理ハイブリッドの読み出し側 (open-web-server/
    /// CLAUDE.md 拡張要件(1) の残ギャップ)。通常の `Select` と同じ
    /// `table`/`filter` に加え、参照する過去コミットのIDを持つ。
    /// 現状は単一行 (PK 一致) の読み出しのみサポート (フルスキャン AS OF は
    /// 将来の拡張、下記 engine.rs のドキュコメント参照)。
    SelectAsOf {
        table: String,
        /// None = SELECT *(内側 SELECT の列リストをそのまま流用)
        columns: Option<Vec<String>>,
        filter: Option<Filter>,
        commit_id: String,
    },
}

/// SQL 文字列をパースする
pub fn parse(sql: &str) -> Result<Statement, String> {
    if sql.contains('\u{0}') {
        return Err("SQL contains a NUL character".to_string());
    }
    let trimmed = sql.trim().trim_end_matches(';').trim();
    let upper = trimmed.to_uppercase();

    // ── Git-on-SQL 関数 ──────────────────────────────────────
    if upper.contains("ARUARU_LOG") {
        let limit = extract_limit(&upper);
        return Ok(Statement::AruaruLog { limit });
    }
    for fname in ["aruaru_branch_from", "aruaru_branch", "aruaru_checkout", "aruaru_commit", "aruaru_merge"] {
        if let Some(arg) = extract_fn_arg(trimmed, fname) {
            return Ok(Statement::AruaruFn {
                name: fname.to_string(),
                arg,
            });
        }
    }

    // ── CREATE TABLE ─────────────────────────────────────────
    if upper.starts_with("CREATE TABLE") {
        return parse_create_table(trimmed);
    }

    // ── INSERT ───────────────────────────────────────────────
    if upper.starts_with("INSERT INTO") {
        return parse_insert(trimmed);
    }

    // ── SELECT ───────────────────────────────────────────────
    if upper.starts_with("SELECT") {
        return parse_select(trimmed);
    }

    // ── DELETE ───────────────────────────────────────────────
    if upper.starts_with("DELETE FROM") {
        return parse_delete(trimmed);
    }

    // ── UPDATE ───────────────────────────────────────────────
    if upper.starts_with("UPDATE") {
        return parse_update(trimmed);
    }

    // ── トランザクション制御 ──────────────────────────────────
    if upper == "BEGIN" || upper.starts_with("BEGIN ") || upper.starts_with("START TRANSACTION") {
        return Ok(Statement::Begin);
    }
    if upper == "COMMIT" || upper.starts_with("COMMIT ") || upper == "END" {
        return Ok(Statement::TxnCommit);
    }
    if upper == "ROLLBACK" || upper.starts_with("ROLLBACK ") || upper == "ABORT" {
        return Ok(Statement::Rollback);
    }

    // ── DROP TABLE ───────────────────────────────────────────
    if upper.starts_with("DROP TABLE") {
        return parse_drop(trimmed);
    }

    Err(format!("unsupported statement: {}", trimmed))
}

/// `fname('arg')` の引数を抽出。マッチしなければ None。
fn extract_fn_arg(sql: &str, fname: &str) -> Option<Option<String>> {
    let lower = sql.to_lowercase();
    let pos = lower.find(fname)?;
    let after = &sql[pos + fname.len()..];
    let open = after.find('(')?;
    let close = after.find(')')?;
    let inside = after[open + 1..close].trim();
    if inside.is_empty() {
        Some(None)
    } else {
        // 'arg' のクォートを除去
        let arg = inside.trim_matches(|c| c == '\'' || c == '"').to_string();
        Some(Some(arg))
    }
}

fn extract_limit(upper: &str) -> Option<usize> {
    let pos = upper.find("LIMIT")?;
    upper[pos + 5..]
        .trim()
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn parse_create_table(sql: &str) -> Result<Statement, String> {
    // CREATE TABLE [IF NOT EXISTS] name (col1 TYPE, col2 TYPE, ...)
    let after = sql[12..].trim(); // "CREATE TABLE".len() == 12
    let after = after
        .strip_prefix("IF NOT EXISTS")
        .or_else(|| after.strip_prefix("if not exists"))
        .map(|s| s.trim())
        .unwrap_or(after);

    let paren = after
        .find('(')
        .ok_or_else(|| "CREATE TABLE: missing '('".to_string())?;
    let table = after[..paren].trim().to_string();
    let close = after
        .rfind(')')
        .ok_or_else(|| "CREATE TABLE: missing ')'".to_string())?;
    let cols_str = &after[paren + 1..close];

    // 型の中の `,`(`DECIMAL(10,2)` など)では列を区切らない。
    let columns = split_columns(cols_str)
        .into_iter()
        .filter_map(|c| {
            // "name TYPE ..." → 列名 + 型
            let mut it = c.trim().split_whitespace();
            let name = it.next().unwrap_or("").to_string();
            if name.is_empty() {
                return None;
            }
            // 型トークン (無ければ TEXT 扱い)
            let ty = it
                .next()
                .map(ColumnType::from_sql)
                .unwrap_or(ColumnType::Text);
            Some(ColumnDef { name, ty })
        })
        .collect();

    Ok(Statement::CreateTable { table, columns })
}

/// 列の定義を、丸かっことの引用符の外にある `,` で区切る。
fn split_columns(s: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth, mut in_quote) = (Vec::new(), 0, 0usize, false);
    for (i, c) in s.char_indices() {
        match c {
            '\'' => in_quote = !in_quote,
            '(' if !in_quote => depth += 1,
            ')' if !in_quote => depth = depth.saturating_sub(1),
            ',' if !in_quote && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// `s[from..]` で、単引用符のリテラル(`''` は引用符1個)の外にある最初の `)` の位置(`s` 全体での位置)。
fn find_unquoted_close_paren(s: &str, from: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = from;
    let mut in_quote = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_quote && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 1; // `''` エスケープ
                } else {
                    in_quote = !in_quote;
                }
            }
            b')' if !in_quote => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// 単引用符のリテラルの外にある `,` だけで分割する(前後の空白は各要素で除去)。
fn split_values_quote_aware(s: &str) -> Vec<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut in_quote = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_quote && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 1;
                } else {
                    in_quote = !in_quote;
                }
            }
            b',' if !in_quote => {
                out.push(s[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(s[start..].trim().to_string());
    out
}

/// 値のリテラルを素の文字列へ。`'...'` なら外側の引用符1組だけを外し `''`→`'` に戻す。
/// 引用符で囲まれていない値(数値など)は従来どおり前後の引用符を落とすだけ。
fn unquote_sql_literal(v: &str) -> String {
    let v = v.trim();
    if v.eq_ignore_ascii_case("NULL") {
        return NULL_CELL.to_string();
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return v[1..v.len() - 1].replace("''", "'");
    }
    v.trim_matches(|c| c == '\'' || c == '"').to_string()
}

fn parse_insert(sql: &str) -> Result<Statement, String> {
    // INSERT INTO name (c1, c2) VALUES (v1, v2) [ON CONFLICT (c) DO UPDATE SET .../DO NOTHING]
    let after = sql[11..].trim(); // "INSERT INTO".len() == 11
    // 列の並びは省ける(`INSERT INTO t VALUES (..)`)。省いた場合は columns を空にし、表の定義順とみなす。
    let name_end = after
        .find(|c: char| c.is_whitespace() || c == '(')
        .ok_or_else(|| "INSERT: missing VALUES".to_string())?;
    let omitted = after[name_end..].trim_start().get(..6).is_some_and(|w| w.eq_ignore_ascii_case("VALUES"));
    let (table, columns): (String, Vec<String>) = if omitted {
        (after[..name_end].to_string(), Vec::new())
    } else {
        let paren = after
            .find('(')
            .ok_or_else(|| "INSERT: missing column list".to_string())?;
        let cols_close = after
            .find(')')
            .ok_or_else(|| "INSERT: missing ')'".to_string())?;
        let columns = after[paren + 1..cols_close]
            .split(',')
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .collect();
        (after[..paren].trim().to_string(), columns)
    };

    let values_kw = after.to_uppercase().find("VALUES").ok_or_else(|| {
        "INSERT: missing VALUES".to_string()
    })?;
    let values_part = &after[values_kw + 6..];
    let vopen = values_part
        .find('(')
        .ok_or_else(|| "INSERT: missing values '('".to_string())?;
    // 値のリテラルにはJSONなど `,` や `)` を含む文字列が来る(例: `'{"a":1,"b":[2]}'`)。
    // 単純に `)` を探して `,` で割ると列数が合わなくなるため、引用符の中は読み飛ばす。
    let vclose = find_unquoted_close_paren(values_part, vopen + 1)
        .ok_or_else(|| "INSERT: missing values ')'".to_string())?;
    let values: Vec<String> = split_values_quote_aware(&values_part[vopen + 1..vclose])
        .into_iter()
        .map(|v| unquote_sql_literal(&v))
        .collect();

    if !omitted && columns.len() != values.len() {
        return Err(format!(
            "INSERT: {} columns but {} values",
            columns.len(),
            values.len()
        ));
    }

    // ── ON CONFLICT (省略可) ─────────────────────────────────
    let remainder = values_part[vclose + 1..].trim();
    if remainder.to_uppercase().starts_with("ON CONFLICT") {
        let (conflict_column, action) = parse_on_conflict(remainder)?;
        return Ok(Statement::Upsert {
            table,
            columns,
            values,
            conflict_column,
            action,
        });
    }

    Ok(Statement::Insert {
        table,
        columns,
        values,
    })
}

/// `ON CONFLICT [(col)] DO NOTHING` / `ON CONFLICT [(col)] DO UPDATE SET c1 = v1 [, c2 = v2 ...]`
fn parse_on_conflict(sql: &str) -> Result<(Option<String>, ConflictAction), String> {
    // "ON CONFLICT".len() == 11
    let after = sql[11..].trim();

    let (conflict_column, after_target) = if let Some(rest) = after.strip_prefix('(') {
        let close = rest
            .find(')')
            .ok_or_else(|| "ON CONFLICT: missing ')' in conflict target".to_string())?;
        let col = rest[..close].trim().to_string();
        (Some(col), rest[close + 1..].trim())
    } else {
        (None, after)
    };

    let upper = after_target.to_uppercase();
    if upper.starts_with("DO NOTHING") {
        return Ok((conflict_column, ConflictAction::DoNothing));
    }

    if !upper.starts_with("DO UPDATE SET") {
        return Err(format!(
            "ON CONFLICT: expected DO NOTHING or DO UPDATE SET, got: {}",
            after_target
        ));
    }
    // "DO UPDATE SET".len() == 13
    let set_list = after_target[13..].trim();
    let assignments: Vec<(String, ConflictValue)> = set_list
        .split(',')
        .map(|clause| {
            let eq = clause
                .find('=')
                .ok_or_else(|| format!("ON CONFLICT DO UPDATE: invalid assignment: {}", clause))?;
            let col = clause[..eq].trim().to_string();
            let raw_val = clause[eq + 1..].trim();
            let val = if let Some(excl_col) = raw_val
                .to_uppercase()
                .strip_prefix("EXCLUDED.")
                .map(|_| raw_val[9..].trim().to_string())
            {
                ConflictValue::Excluded(excl_col)
            } else {
                ConflictValue::Literal(unquote_sql_literal(raw_val))
            };
            Ok::<_, String>((col, val))
        })
        .collect::<Result<Vec<_>, String>>()?;

    if assignments.is_empty() {
        return Err("ON CONFLICT DO UPDATE SET: empty assignment list".to_string());
    }

    Ok((conflict_column, ConflictAction::DoUpdate(assignments)))
}

/// 引用符の外にある最後の ` ORDER BY ` で分ける。
fn split_order_by(sql: &str) -> Option<(&str, &str)> {
    const KEY: &str = " ORDER BY ";
    let upper = sql.to_ascii_uppercase();
    let at = upper.rfind(KEY)?;
    (sql[..at].matches('\'').count() % 2 == 0).then(|| (&sql[..at], &sql[at + KEY.len()..]))
}

fn parse_select(sql: &str) -> Result<Statement, String> {
    if let Some((head, order)) = split_order_by(sql) {
        let words: Vec<&str> = order.trim().trim_end_matches(';').split_whitespace().collect();
        let (order_by, descending) = match words.as_slice() {
            [col] => (*col, false),
            [col, dir] if dir.eq_ignore_ascii_case("ASC") => (*col, false),
            [col, dir] if dir.eq_ignore_ascii_case("DESC") => (*col, true),
            _ => return Err(format!("unsupported ORDER BY (one column, ASC or DESC): {order}")),
        };
        if order_by.contains(',') {
            return Err(format!("unsupported ORDER BY (one column, ASC or DESC): {order}"));
        }
        return match parse_select(head)? {
            Statement::Select { table, columns, filter } if !table.contains(char::is_whitespace) => {
                Ok(Statement::SelectOrdered { table, columns, filter, order_by: order_by.to_string(), descending })
            }
            _ => Err(format!("unsupported statement with ORDER BY: {sql}")),
        };
    }
    // SELECT cols FROM table [WHERE col = 'val'] [AS OF COMMIT 'commit_id']
    let upper_full = sql.to_uppercase();
    if let Some(as_of_pos) = upper_full.find(" AS OF COMMIT ") {
        let head = sql[..as_of_pos].trim();
        let commit_part = sql[as_of_pos + " AS OF COMMIT ".len()..].trim();
        let commit_id = commit_part
            .trim_matches(|c| c == '\'' || c == '"')
            .to_string();
        if commit_id.is_empty() {
            return Err("AS OF COMMIT requires a commit id".to_string());
        }
        // 残りは普通の SELECT として再パースし、columns/table/filterを流用する。
        let (table, columns, filter) = match parse_select(head)? {
            Statement::Select { table, columns, filter } => (table, columns, filter),
            other => return Err(format!("AS OF COMMIT: unsupported inner statement {other:?}")),
        };
        return Ok(Statement::SelectAsOf { table, columns, filter, commit_id });
    }

    let upper = upper_full;
    let from_pos = upper
        .find(" FROM ")
        .ok_or_else(|| "SELECT: missing FROM".to_string())?;
    let cols_str = sql[6..from_pos].trim();
    let columns = if cols_str == "*" {
        None
    } else {
        Some(cols_str.split(',').map(|c| c.trim().to_string()).collect())
    };

    let after_from = &sql[from_pos + 6..];
    let (table, filter) = if let Some(where_pos) = after_from.to_uppercase().find(" WHERE ") {
        let table = after_from[..where_pos].trim().to_string();
        let cond = after_from[where_pos + 7..].trim();
        let filter = Some(parse_where(cond)?);
        (table, filter)
    } else {
        (after_from.trim().to_string(), None)
    };

    Ok(Statement::Select {
        table,
        columns,
        filter,
    })
}

/// WHERE の条件。扱えるのは `列 演算子 値` の1つだけ。
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub column: String,
    pub op: CompareOp,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompareOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Filter {
    pub fn eq(column: impl Into<String>, value: impl Into<String>) -> Self {
        Filter { column: column.into(), op: CompareOp::Eq, value: value.into() }
    }

    /// 行の値が条件に合うか。`=` と `<>` は文字列の一致、大小は両方が数値なら数値、それ以外は文字列で比べる。
    pub fn matches(&self, cell: &str) -> bool {
        use std::cmp::Ordering;
        // NULL はどの比較にも合わない(`= NULL` も同じ)
        if cell == NULL_CELL || self.value == NULL_CELL {
            return false;
        }
        let order = || match (cell.trim().parse::<f64>(), self.value.trim().parse::<f64>()) {
            (Ok(a), Ok(b)) => a.partial_cmp(&b),
            _ => Some(cell.cmp(self.value.as_str())),
        };
        match self.op {
            CompareOp::Eq => cell == self.value,
            CompareOp::Ne => cell != self.value,
            CompareOp::Lt => order() == Some(Ordering::Less),
            CompareOp::Le => matches!(order(), Some(Ordering::Less | Ordering::Equal)),
            CompareOp::Gt => order() == Some(Ordering::Greater),
            CompareOp::Ge => matches!(order(), Some(Ordering::Greater | Ordering::Equal)),
        }
    }
}

/// `列 演算子 値` をパースする。扱えない条件はエラーにする
/// (条件を無視すると、SELECT・UPDATE・DELETE が全部の行を対象にしてしまう)。
fn parse_where(cond: &str) -> Result<Filter, String> {
    let cond = cond.trim().trim_end_matches(';').trim_end();
    let unsupported = || format!("unsupported WHERE condition (only `column <op> value`): {cond}");
    let at = cond.find(['=', '<', '>', '!']).ok_or_else(unsupported)?;
    let column = cond[..at].trim();
    let rest = &cond[at..];
    let operators = [
        ("<=", CompareOp::Le),
        (">=", CompareOp::Ge),
        ("<>", CompareOp::Ne),
        ("!=", CompareOp::Ne),
        ("=", CompareOp::Eq),
        ("<", CompareOp::Lt),
        (">", CompareOp::Gt),
    ];
    let (text, op) = operators.into_iter().find(|(t, _)| rest.starts_with(t)).ok_or_else(unsupported)?;
    let value = rest[text.len()..].trim();
    let single = if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        !value[1..value.len() - 1].replace("''", "").contains('\'')
    } else if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        !value[1..value.len() - 1].contains('"')
    } else {
        !value.is_empty() && !value.contains(|c: char| c.is_whitespace() || c == '\'')
    };
    if column.is_empty() || column.contains(char::is_whitespace) || !single {
        return Err(unsupported());
    }
    Ok(Filter { column: column.to_string(), op, value: unquote_sql_literal(value) })
}

/// UPDATE の `col = 'value'` をパースする。
fn parse_assignment(text: &str) -> Option<(String, String)> {
    let eq = text.find('=')?;
    let col = text[..eq].trim().to_string();
    let val = unquote_sql_literal(&text[eq + 1..]);
    Some((col, val))
}

fn parse_delete(sql: &str) -> Result<Statement, String> {
    // DELETE FROM t [WHERE col = 'v']
    let after = sql[11..].trim(); // "DELETE FROM".len() == 11
    let (table, filter) = if let Some(wp) = after.to_uppercase().find(" WHERE ") {
        (after[..wp].trim().to_string(), Some(parse_where(&after[wp + 7..])?))
    } else {
        (after.trim().to_string(), None)
    };
    if table.is_empty() {
        return Err("DELETE: missing table".to_string());
    }
    Ok(Statement::Delete { table, filter })
}

fn parse_update(sql: &str) -> Result<Statement, String> {
    // UPDATE t SET col = 'v' [WHERE col2 = 'v2']
    let after = sql[6..].trim(); // "UPDATE".len() == 6
    let set_pos = after
        .to_uppercase()
        .find(" SET ")
        .ok_or_else(|| "UPDATE: missing SET".to_string())?;
    let table = after[..set_pos].trim().to_string();
    let rest = &after[set_pos + 5..];

    let (set_part, filter) = if let Some(wp) = rest.to_uppercase().find(" WHERE ") {
        (&rest[..wp], Some(parse_where(&rest[wp + 7..])?))
    } else {
        (rest, None)
    };
    let set = parse_assignment(set_part.trim())
        .ok_or_else(|| "UPDATE: invalid SET clause".to_string())?;

    if table.is_empty() {
        return Err("UPDATE: missing table".to_string());
    }
    Ok(Statement::Update { table, set, filter })
}

fn parse_drop(sql: &str) -> Result<Statement, String> {
    // DROP TABLE [IF EXISTS] t
    let after = sql[10..].trim(); // "DROP TABLE".len() == 10
    let after = after
        .strip_prefix("IF EXISTS")
        .or_else(|| after.strip_prefix("if exists"))
        .map(|s| s.trim())
        .unwrap_or(after);
    let table = after.trim().to_string();
    if table.is_empty() {
        return Err("DROP TABLE: missing table".to_string());
    }
    Ok(Statement::DropTable { table })
}

// ─────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_table_with_precision() {
        match parse("CREATE TABLE t (id INTEGER, amt DECIMAL(10,2), name VARCHAR(10) DEFAULT 'a,b')").unwrap() {
            Statement::CreateTable { columns, .. } => {
                let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
                assert_eq!(names, ["id", "amt", "name"]);
            }
            _ => panic!("not a create table"),
        }
    }

    #[test]
    fn insert_without_column_list() {
        match parse("INSERT INTO t VALUES (1, 'a (b)')").unwrap() {
            Statement::Insert { table, columns, values } => {
                assert_eq!((table.as_str(), columns.len()), ("t", 0));
                assert_eq!(values, vec!["1".to_string(), "a (b)".to_string()]);
            }
            _ => panic!("not an insert"),
        }
    }

    #[test]
    fn test_create_table() {
        let s = parse("CREATE TABLE users (id INT, name TEXT)").unwrap();
        assert_eq!(
            s,
            Statement::CreateTable {
                table: "users".into(),
                columns: vec![
                    ColumnDef { name: "id".into(), ty: ColumnType::Int },
                    ColumnDef { name: "name".into(), ty: ColumnType::Text },
                ],
            }
        );
    }

    #[test]
    fn test_create_table_if_not_exists() {
        let s = parse("CREATE TABLE IF NOT EXISTS t (a BIGINT, b TEXT)").unwrap();
        if let Statement::CreateTable { table, columns } = s {
            assert_eq!(table, "t");
            let names: Vec<&str> = columns.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(names, vec!["a", "b"]);
            assert_eq!(columns[0].ty, ColumnType::BigInt);
        } else {
            panic!("expected CreateTable");
        }
    }

    #[test]
    fn test_insert() {
        let s = parse("INSERT INTO users (id, name) VALUES (1, 'Alice')").unwrap();
        assert_eq!(
            s,
            Statement::Insert {
                table: "users".into(),
                columns: vec!["id".into(), "name".into()],
                values: vec!["1".into(), "Alice".into()],
            }
        );
    }

    #[test]
    fn test_select_all() {
        let s = parse("SELECT * FROM users").unwrap();
        assert_eq!(
            s,
            Statement::Select {
                table: "users".into(),
                columns: None,
                filter: None,
            }
        );
    }

    #[test]
    fn test_select_where() {
        let s = parse("SELECT name FROM users WHERE id = '1'").unwrap();
        assert_eq!(
            s,
            Statement::Select {
                table: "users".into(),
                columns: Some(vec!["name".into()]),
                filter: Some(Filter::eq("id", "1")),
            }
        );
    }

    #[test]
    fn test_aruaru_commit() {
        let s = parse("SELECT aruaru_commit('my message')").unwrap();
        assert_eq!(
            s,
            Statement::AruaruFn {
                name: "aruaru_commit".into(),
                arg: Some("my message".into()),
            }
        );
    }

    #[test]
    fn test_aruaru_log() {
        let s = parse("SELECT * FROM aruaru_log LIMIT 10").unwrap();
        assert_eq!(s, Statement::AruaruLog { limit: Some(10) });
    }

    #[test]
    fn test_delete() {
        let s = parse("DELETE FROM users WHERE id = '1'").unwrap();
        assert_eq!(
            s,
            Statement::Delete {
                table: "users".into(),
                filter: Some(Filter::eq("id", "1")),
            }
        );
    }

    #[test]
    fn where_operators_and_unsupported_conditions() {
        match parse("DELETE FROM t WHERE n >= 10").unwrap() {
            Statement::Delete { filter: Some(f), .. } => {
                assert_eq!((f.column.as_str(), f.op, f.value.as_str()), ("n", CompareOp::Ge, "10"));
                assert!(f.matches("10.5") && f.matches("100") && !f.matches("9"));
            }
            other => panic!("{other:?}"),
        }
        // 扱えない条件を「条件なし」にしない
        for sql in ["DELETE FROM t WHERE n IS NULL", "DELETE FROM t WHERE a = 1 AND b = 2", "SELECT a FROM t ORDER BY a, b", "UPDATE t SET a = 1 WHERE a IN (1, 2)"] {
            assert!(parse(sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn test_delete_all() {
        let s = parse("DELETE FROM users").unwrap();
        assert_eq!(s, Statement::Delete { table: "users".into(), filter: None });
    }

    #[test]
    fn test_update() {
        let s = parse("UPDATE users SET name = 'Carol' WHERE id = '2'").unwrap();
        assert_eq!(
            s,
            Statement::Update {
                table: "users".into(),
                set: ("name".into(), "Carol".into()),
                filter: Some(Filter::eq("id", "2")),
            }
        );
    }

    #[test]
    fn test_drop_table() {
        assert_eq!(parse("DROP TABLE t").unwrap(), Statement::DropTable { table: "t".into() });
        assert_eq!(
            parse("DROP TABLE IF EXISTS t").unwrap(),
            Statement::DropTable { table: "t".into() }
        );
    }

    #[test]
    fn test_insert_on_conflict_do_nothing() {
        let s = parse(
            "INSERT INTO users (id, name) VALUES (1, 'Alice') ON CONFLICT (id) DO NOTHING",
        )
        .unwrap();
        assert_eq!(
            s,
            Statement::Upsert {
                table: "users".into(),
                columns: vec!["id".into(), "name".into()],
                values: vec!["1".into(), "Alice".into()],
                conflict_column: Some("id".into()),
                action: ConflictAction::DoNothing,
            }
        );
    }

    #[test]
    fn test_insert_on_conflict_do_update() {
        let s = parse(
            "INSERT INTO wallets (id, balance) VALUES (1, '100') ON CONFLICT (id) DO UPDATE SET balance = EXCLUDED.balance",
        )
        .unwrap();
        assert_eq!(
            s,
            Statement::Upsert {
                table: "wallets".into(),
                columns: vec!["id".into(), "balance".into()],
                values: vec!["1".into(), "100".into()],
                conflict_column: Some("id".into()),
                action: ConflictAction::DoUpdate(vec![(
                    "balance".into(),
                    ConflictValue::Excluded("balance".into())
                )]),
            }
        );
    }

    #[test]
    fn test_insert_on_conflict_do_update_literal_and_multi() {
        let s = parse(
            "INSERT INTO items (id, qty) VALUES (1, '5') ON CONFLICT (id) DO UPDATE SET qty = '5', status = 'granted'",
        )
        .unwrap();
        assert_eq!(
            s,
            Statement::Upsert {
                table: "items".into(),
                columns: vec!["id".into(), "qty".into()],
                values: vec!["1".into(), "5".into()],
                conflict_column: Some("id".into()),
                action: ConflictAction::DoUpdate(vec![
                    ("qty".into(), ConflictValue::Literal("5".into())),
                    ("status".into(), ConflictValue::Literal("granted".into())),
                ]),
            }
        );
    }

    #[test]
    fn test_insert_on_conflict_no_target_column() {
        // ON CONFLICT DO NOTHING (衝突対象列を明示しない open-runo 生成SQLにも対応)
        let s = parse("INSERT INTO users (id, name) VALUES (1, 'Bob') ON CONFLICT DO NOTHING")
            .unwrap();
        assert_eq!(
            s,
            Statement::Upsert {
                table: "users".into(),
                columns: vec!["id".into(), "name".into()],
                values: vec!["1".into(), "Bob".into()],
                conflict_column: None,
                action: ConflictAction::DoNothing,
            }
        );
    }

    #[test]
    fn test_insert_plain_still_works_without_on_conflict() {
        // 既存の非UPSERT INSERTが壊れていないことの回帰確認
        let s = parse("INSERT INTO users (id, name) VALUES (1, 'Alice')").unwrap();
        assert_eq!(
            s,
            Statement::Insert {
                table: "users".into(),
                columns: vec!["id".into(), "name".into()],
                values: vec!["1".into(), "Alice".into()],
            }
        );
    }

    #[test]
    fn insert_values_with_commas_parens_and_quotes_inside_literals() {
        // JSON を値に持つ upsert(open-runo-db の kv_store.put が実際に送る形)。
        let sql = "INSERT INTO kv_store (pk,table_name,key,value) VALUES ('t\u{1}k','t','k','{\"a\":1,\"b\":[2,3],\"c\":\"x) y\",\"d\":\"it''s\"}') ON CONFLICT (pk) DO UPDATE SET value=EXCLUDED.value";
        match parse(sql).unwrap() {
            Statement::Upsert { table, columns, values, conflict_column, .. } => {
                assert_eq!(table, "kv_store");
                assert_eq!(columns.len(), 4);
                assert_eq!(values.len(), 4);
                assert_eq!(values[3], "{\"a\":1,\"b\":[2,3],\"c\":\"x) y\",\"d\":\"it's\"}");
                assert_eq!(conflict_column.as_deref(), Some("pk"));
            }
            other => panic!("expected Upsert, got {other:?}"),
        }
    }
}
