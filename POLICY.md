{"message":"Not Found","documentation_url":"https://docs.github.com/rest/repos/contents#get-repository-content","status":"404"}
## Versionless API の方針 / Versionless API policy (2026-11-25)
**日本語**: このリポジトリのAPIは **Versionless**(URL・パッケージ名に `v1` 等を付けず、互換性を壊さず足すだけで進化させる)。欄は足すだけ・足す欄は省略可能・知らない欄は無視・名前変更は新名を足して旧を非推奨に(期限は既定で6か月以上、使用0を確認してから削除)・enumは未知の値を許容・安全上の緊急修正は例外。既存の `.v1` は呼び出し側を壊さないよう当面残し、版なしの別名を追加して段階的に畳む。詳細・出典は [`runo/API-POLICY.md`](https://github.com/aon-co-jp/runo/blob/main/API-POLICY.md) 末尾。適用はこれから順に行う。
**English**: This repository's APIs are **Versionless**: no `v1` in URLs or package names; evolve by adding only, without breaking compatibility. Only add fields, new fields are optional, ignore unknown fields, rename by adding the new name and deprecating the old (default deadline 6 months or more, remove only after confirming zero use), tolerate unknown enum values, emergency security fixes are the exception. Existing `.v1` names stay for now so callers do not break; a versionless alias is added and `.v1` is retired in stages. Details and sources: the end of [`runo/API-POLICY.md`](https://github.com/aon-co-jp/runo/blob/main/API-POLICY.md). Rollout is step by step.

## API 方針: REST 全廃・gRPC / Connect へ
**日本語**: このリポジトリでは **REST API を新規に作らない**。ブラウザ・`curl` から呼ぶ API は **Connect の単純呼び出し**(`POST /<パッケージ>.<Service>/<Method>`、`content-type: application/json`)、サービス間は **gRPC / gRPC-web**。GraphQL は読み取り専用。既存の REST は触るときに移し、移したら旧経路は消す。JSON は RS-JSON(`from_str_secure` / `parse_secure`)で読む。例外は相手の規格が形を決めるもの(ACME、OAuth/OIDC のコールバック、第三者の Webhook、ヘルスチェック、静的ファイル、OTLP)のみ。迷ったら Connect。正本は [`runo/API-POLICY.md`](https://github.com/aon-co-jp/runo/blob/main/API-POLICY.md)。
**English**: This repository **does not add new REST APIs**. APIs called from browsers or `curl` use **Connect unary calls** (`POST /<package>.<Service>/<Method>`, `content-type: application/json`); service-to-service calls use **gRPC / gRPC-web**. GraphQL is read-only. Existing REST is migrated when touched and the old route is removed. Read JSON with RS-JSON (`from_str_secure` / `parse_secure`). Exceptions are only shapes dictated by someone else's standard (ACME, OAuth/OIDC callbacks, third-party webhooks, health checks, static files, OTLP). When in doubt, use Connect. Source of truth: the link above.

## 完成まで作り切る方針 / Finish everything policy (2026-11-27)
**日本語**: 全リポジトリで、**未確認は自動で確認し、未実施は実施し、未了は完成させる**(確認を求めず進める)。使用頻度が低いと判断される機能や、**1から作り直す大規模開発になる内容でも、やめずに最後まで開発・TEST・DEBUGする**(別の方式で済ませない、後回しにしない)。進め方: 調査(英語・日本語の検索とGitHub) → 設計 → 実装 → 実機/実データで確認 → 失敗は原因を直して再試験 → README・CLAUDE・PORTING・POLICY を日英で更新 → push。「できた」と書くのは実測した範囲だけ、確認できなかった所は「未確認」と正直に書く。例外(確認を取る): 元に戻せない削除、秘密の公開、所有者の認証・決済・実機操作が要るもの、利用者のシステム設定の変更。
**English**: In every repository, **verify what is unverified, do what is not yet done, and finish what is unfinished** automatically, without asking. Even features that look rarely used, or work that means **a large rewrite from scratch, are developed, tested and debugged to the end** (no substituting another approach, no postponing). Method: research (English and Japanese search plus GitHub) -> design -> implement -> verify on real devices or data -> fix causes and retest on failure -> update README, CLAUDE, PORTING and POLICY in Japanese and English -> push. Write "done" only for what was measured, and say "unverified" honestly for the rest. Exceptions that still need confirmation: irreversible deletions, publishing secrets, anything needing the owner's authentication, payment or real-device actions, and changes to the user's system settings.

## 2026-12-05 INSERT の列省略と DECIMAL(10,2) の修正 / INSERT without a column list, and DECIMAL(10,2)

**日本語**
- `INSERT INTO t VALUES (..)`(列の並びを省いた形)に対応しました。値の数が列の数と違う場合はエラーです。
- `CREATE TABLE` で `DECIMAL(10,2)` のような型の中の `,` を列の区切りと数える不具合を直しました。
- 確認: `cargo test -p aruaru-query` 64件成功。手元の WSL で起動し、pl2pl の COBOL SQL 見本9本を実行して、一致は修正前2本から4本になりました。
- 残っている違い(未修正): `sql1` は SQLite より行が1つ多く、`sqltime` の `<` の条件は別の行を返します(条件が正しく効いていない疑い。誤った結果がエラーなしで返ります)。`NULL` は文字列 "NULL" になります(`sql3`・`sql4`)。`SUM( 列 )` は未対応です(`sqltypes`)。
- 本番の aruaru-db は入れ替えていません。

**English**
- `INSERT INTO t VALUES (..)` without a column list is now supported; a value count that differs from the column count is an error.
- Fixed `CREATE TABLE` treating the `,` inside types such as `DECIMAL(10,2)` as a column separator.
- Verified: 64 tests of `cargo test -p aruaru-query` pass. Running locally on WSL, matches among the nine COBOL SQL samples from pl2pl rose from 2 to 4.
- Remaining differences (not fixed): `sql1` returns one more row than SQLite and the `<` condition in `sqltime` returns a different row (the condition seems not to be applied correctly; wrong results come back without an error). `NULL` becomes the string "NULL" (`sql3`, `sql4`). `SUM( column )` is unsupported (`sqltypes`).
- The production aruaru-db was not swapped.

## 2026-12-05 WHERE の条件を無視する不具合の修正 / Fixed WHERE conditions being ignored

**日本語**
- 不具合: `=` を含まない条件(`>`、`<`、`<>` など)は「条件なし」と扱われ、`SELECT` は全部の行を返し、**`DELETE` と `UPDATE` は全部の行を対象にしていました**。
- 修正: `=`・`<>`・`!=`・`<`・`<=`・`>`・`>=` の `列 演算子 値` を1つ扱います。大小は両方が数値なら数値、それ以外は文字列で比べます。それ以外の条件(`AND`・`OR`・`IN`・`IS NULL`・`ORDER BY` が続くものなど)は**エラー**にします。以前はエラーにならなかった呼び出しがエラーになります。
- 確認(WSL): `aruaru-query` 65件・`aruaru-wire` 10件・`aruaru-graphql` 24件・`aruaru-dist` 108件(直列実行。並列では Raft の1件がトークンの取り合いで失敗することがありました)成功。pl2pl の COBOL SQL 見本の一致は9本中5本。
- 残り: `ORDER BY` 未対応(`sql1`)、`NULL` が文字列になる(`sql3`・`sql4`)、`SUM` 未対応(`sqltypes`)。
- **本番の aruaru-db は入れ替えていません。本番で `=` 以外の条件の `DELETE`・`UPDATE` を使わないでください。**

**English**
- Bug: a condition without `=` (`>`, `<`, `<>` and so on) was treated as no condition, so `SELECT` returned every row and **`DELETE` and `UPDATE` applied to every row**.
- Fix: one `column op value` condition with `=`, `<>`, `!=`, `<`, `<=`, `>`, `>=` is supported; ordering compares numerically when both sides are numbers, otherwise as strings. Anything else (`AND`, `OR`, `IN`, `IS NULL`, a trailing `ORDER BY`) is now an **error**, so some calls that used to succeed will fail.
- Verified (WSL): `aruaru-query` 65, `aruaru-wire` 10, `aruaru-graphql` 24 and `aruaru-dist` 108 tests pass (the latter serially; in parallel one Raft test could fail on a shared token). Five of nine pl2pl COBOL SQL samples match.
- Open: no `ORDER BY` (`sql1`), `NULL` becomes a string (`sql3`, `sql4`), no `SUM` (`sqltypes`).
- **The production aruaru-db was not swapped. Do not use `DELETE` or `UPDATE` with non-`=` conditions there.**

## 2026-12-05 ORDER BY に対応 / ORDER BY support

**日本語**
- `SELECT ... [WHERE 条件] ORDER BY 列 [ASC|DESC]`(並べる列は1つ)に対応しました。全部の値が数値なら数値の順、そうでなければ文字列の順です。複数の列は未対応でエラーになります。
- 確認(WSL): `aruaru-query` 66件・`aruaru-wire` 10件・`aruaru-graphql` 24件成功。pl2pl の COBOL SQL 見本の一致は9本中6本。
- 残り: `NULL` が文字列になる(`sql3`・`sql4`)、`SUM` 未対応(`sqltypes`)。本番は未入れ替えです。

**English**
- `SELECT ... [WHERE condition] ORDER BY column [ASC|DESC]` (one column) is supported: numeric order when every value is a number, otherwise string order. Several columns are an error.
- Verified (WSL): `aruaru-query` 66, `aruaru-wire` 10 and `aruaru-graphql` 24 tests pass. Six of nine pl2pl COBOL SQL samples match.
- Open: `NULL` becomes a string (`sql3`, `sql4`); no `SUM` (`sqltypes`). Production not swapped.

## 2026-12-05 aruaru-db: 誤差の出ない SUM / Exact SUM in aruaru-db

**日本語**
- COBOL の見本で `SELECT SUM(AMT)` が失敗していた。分析用の経路(DataFusion)は大文字の列名を見つけられず、組み込みエンジンは `SUM` を知らなかった。組み込みエンジンに、小数を誤差なく足す `SUM(列)`(`WHERE` 可)を追加した。対象が無ければ NULL、数値でない値と桁あふれはエラー。
- 確認: `aruaru-query` 67件、`aruaru-graphql` 24件、`aruaru-wire` 10件が成功。rust-axum の生成アプリで SQL 見本9本中7本が基準の出力と一致。
- 未解決: sql3・sql4(NULL が文字列 "NULL" として保存される)。分析用の経路の大文字の列名は直していないため、`COUNT`・`AVG`・`GROUP BY` は大文字の列名で失敗しうる(未確認)。`SUM` と他の列を並べる形は未対応。
- 本番の aruaru-db は入れ替えていない(利用者の回答は「今はしない」)。

**English**
- `SELECT SUM(AMT)` in a COBOL sample failed: the analytical path (DataFusion) could not find upper-case column names and the built-in engine had no `SUM`. Added an exact decimal `SUM(column)` (with `WHERE`) to the built-in engine. No rows gives NULL; non-numeric values and overflow are errors.
- Verified: 67 `aruaru-query`, 24 `aruaru-graphql` and 10 `aruaru-wire` tests pass; 7 of 9 SQL samples match the reference output in the generated rust-axum app.
- Open: sql3 and sql4 (NULL is stored as the string "NULL"). Upper-case names in the analytical path are not fixed, so `COUNT`, `AVG` and `GROUP BY` may fail with them (unverified). `SUM` mixed with other columns is not supported.
- The production aruaru-db was not swapped (the user answered "not now").

**引っ越し可能な再開メッセージ / Portable resume message**
- 日本語: 前の続きです。`github.com/aon-co-jp/pl2pl`・`RKintone`・`COBOL_to`・`runo`・`aruaru-db` を clone し、`runo/PORTING.md` の末尾を読んでください。期限は 2026-12-06 13:00。次は aruaru-db の `NULL`、VBA の `On Error`、RKintone の利用者の権限です。本番の aruaru-db は入れ替えないでください。実測してから完了とし、秘密は書かず、新しい REST は作りません。日英で README・CLAUDE・PORTING・POLICY を更新し、commit・push・VPS 反映をしてください。返答は日本語のみです。
- English: Continuing. Clone `aon-co-jp/pl2pl`, `RKintone`, `COBOL_to`, `runo` and `aruaru-db`, and read the end of `runo/PORTING.md`. Deadline 2026-12-06 13:00. Next: `NULL` in aruaru-db, `On Error` in VBA, per-user permissions in RKintone. Do not swap the production aruaru-db. Verify before claiming done, no secrets, no new REST, update README, CLAUDE, PORTING and POLICY in Japanese and English, commit, push and update the VPS. Reply in Japanese.

## 2026-12-11 SFTP バックアップ先を russh から rstd-ssh へ / SFTP backup destination moved from russh to rstd-ssh

**日本語**: `aruaru-backup` の SFTP バックアップ先を `russh`+`russh-sftp` から、依存なしの同期実装 [`rstd-ssh`](https://github.com/aon-co-jp/RStd) へ置き換えた。公開メソッドは従来どおり `async` で、中は `spawn_blocking`。`cargo tree -p aruaru-backup -e normal` に russh は出ない。
- 鍵交換は mlkem768x25519-sha256(ポスト量子ハイブリッド、OpenSSH 10.0 以降の既定)を最優先、だめなら curve25519-sha256(strict KEX、Terrapin 対策)。
- ホスト鍵: 旧版は全ての鍵を受け入れていた(既知の欠陥として記録済みだった)。今回 TOFU にした: 初回の鍵を `SFTP_KNOWN_HOSTS`(既定 `.aruaru/sftp_known_hosts`、OpenSSH 形式)に記録し、以後は違う鍵を拒否する。
- 認証: `SFTP_PASSWORD`、または暗号化されていない秘密鍵(ssh-ed25519、RSA 2048 ビット以上)。**暗号化された鍵(`SFTP_KEY_PASSPHRASE`)は未対応になった**(rstd-ssh が未対応。`ssh-keygen -p` で外すとエラーで案内)。
- 実測: 実 VPS(OpenSSH 9.9p1、RSA PEM 鍵)で put(100KB 含む)・get・list の往復試験(`--ignored`、`ARUARU_TEST_SFTP_*`)が成功。`cargo test -p aruaru-backup` 45件成功。
- 注意: 新しい clone では、ワークスペースの `rust-json = { path = "../RS-JSON" }` が、名前が `rjson` に変わった現在の RS-JSON と合わずビルドできない(今回は RS-JSON を 291195f に戻して試験した)。この食い違いは今回直していない。
- 調査と採否は RStd の PORTING.md に記録。

**English**: The `aruaru-backup` SFTP destination moved from `russh` + `russh-sftp` to the dependency-free synchronous [`rstd-ssh`](https://github.com/aon-co-jp/RStd). Public methods stay `async` and use `spawn_blocking`. russh no longer appears in `cargo tree -p aruaru-backup -e normal`.
- Key exchange prefers mlkem768x25519-sha256 (post-quantum hybrid, OpenSSH 10.0+ default), falling back to curve25519-sha256 (strict KEX against Terrapin).
- Host keys: the old code accepted every key (a recorded known gap). Now TOFU: the first key is saved to `SFTP_KNOWN_HOSTS` (default `.aruaru/sftp_known_hosts`, OpenSSH format) and a different key later is refused.
- Auth: `SFTP_PASSWORD`, or an unencrypted private key (ssh-ed25519, RSA 2048+). **Encrypted keys (`SFTP_KEY_PASSPHRASE`) are no longer supported** (rstd-ssh lacks them; the error says to remove the passphrase with `ssh-keygen -p`).
- Measured: put (including 100 KB), get and list round trip against the real VPS (OpenSSH 9.9p1, RSA PEM key; `--ignored`, `ARUARU_TEST_SFTP_*`). `cargo test -p aruaru-backup`: 45 pass.
- Note: in a fresh clone the workspace's `rust-json = { path = "../RS-JSON" }` does not match today's RS-JSON (renamed to `rjson`), so it does not build; it was tested with RS-JSON checked out at 291195f. That mismatch is not fixed here.
- Research and adopt/reject notes are in RStd's PORTING.md.

## 2026-12-11 RS-JSON 改名への追従 / Following the RS-JSON rename
**日本語**: RS-JSON のパッケージ名が `rjson` になり、`../RS-JSON` の path 依存では新しい clone がビルドできなかった。`rust-json = { package = "rjson", git = "https://github.com/aon-co-jp/RS-JSON" }` に変え、コードの crate 名 `rust_json` はそのまま。誤り型は `RustJsonError` から `RJsonError` へ。rjson が serde_json 1.0.157 以上を求めるので Cargo.lock を更新。実測: `cargo test --workspace` で 298 件成功・失敗 0。
**English**: RS-JSON's package is now `rjson`, so the `../RS-JSON` path dependency broke fresh clones. It is now `rust-json = { package = "rjson", git = "https://github.com/aon-co-jp/RS-JSON" }`, keeping the `rust_json` crate name in code; the error type moved from `RustJsonError` to `RJsonError`. Cargo.lock bumps serde_json to 1.0.157 as rjson requires. Measured: `cargo test --workspace` passes 298, fails 0.

## 2026-12-11 パスフレーズ付き秘密鍵 / Passphrase-protected private keys
**日本語**: SFTP の秘密鍵がパスフレーズ付き(ssh-keygen の既定 aes256-ctr、または aes128-ctr)でも使えるようになった。パスフレーズは `SFTP_KEY_PASSPHRASE_FILE`(ファイルの中身、末尾の改行は除く。こちらを優先)か `SFTP_KEY_PASSPHRASE`(値)から読む。値はログや誤りの文言に出さない。誤ったパスフレーズは「wrong passphrase」で失敗する。実測: 暗号化した鍵で実 VPS への put・get・list が成功し、誤ったパスフレーズは拒否された。aes256-gcm で暗号化した鍵と暗号化 PEM は未対応(`ssh-keygen -p` で作り直せば aes256-ctr になる)。
**English**: SFTP private keys protected with a passphrase (ssh-keygen's default aes256-ctr, or aes128-ctr) now work. The passphrase is read from `SFTP_KEY_PASSPHRASE_FILE` (file contents without the trailing newline; takes precedence) or `SFTP_KEY_PASSPHRASE` (the value). It never appears in logs or error messages; a wrong passphrase fails with "wrong passphrase". Measured: put, get and list against the real VPS succeeded with an encrypted key, and a wrong passphrase was refused. aes256-gcm-encrypted keys and encrypted PEM are not supported (`ssh-keygen -p` re-encrypts to aes256-ctr).
