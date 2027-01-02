---
lang: ja
translations: none
---

feature `server`でコンパイルする、サーバー側アプリケーション。
基本機能をパスワードログインとし、端末間暗号化(E2EE)、[Meet.md](./Meet.md)のP2Pシグナリング API、ユーザー単位のデータ同期(feature `sync`)を提供する。

# 前提

| 項目 | 内容 |
|-|-|
| 前段 | リバースプロキシ。server は 内部向けにHTTP/1.1 で待ち受ける。TLS 終端、レート制限、ロックアウト、静的配信、圧縮、セキュリティヘッダは前段に任せる。 |
| ホスト | Linux。プロセス管理(systemd など)の下で非特権ユーザーとして稼働する。 |
| クライアント | app(wasm32)。リクエストは`credentials: "same-origin"`で、bodyは [Wire format](../CONTRIBUTING.md#wire-format) に従う。 |
| レスポンス | `Cache-Control: no-store` を常に付ける。 |
| データ | サーバーは利用者データの平文を一切持たない。鍵は端末にしか存在せず、サーバーは暗号文と、その版管理だけを扱う。 |

# 構成

| feature | 既定 | 内容 |
|-|-|-|
| `sync` | off | 同期レコードのワイヤ(`sync::Record` / `Entry` / `Status` / `Outcome` と encode)。端末側とサーバー側が共有する。`coc7th` と `calendar` が含む。`vault`も含む。 |
| `meet` | off | シグナリングのワイヤ(`meet::Kind` / `Signal` と encode)。同上。 |
| `server` | off | `sync`、`meet`、`credential` を含む。`account` / `session` / `http` / `event` / `queue` / `handler` / `host` と、`sync::Collection`、`meet::Board`。wasm32 では常にコンパイル対象外。bin `server` はこの feature を要求する。 |

```
┌──────────────────────────────────────────────────────┐
│ host.rs (std)                                        │
│  TcpListener ─ accept × N threads                    │
│   http::frame ─ keep-alive, Connection               │
│   frame / Event::Maintain             ▲ Command      │
│        │                              │ Response     │
│        ▼  Mutex<Queue<FsStore>>       │              │
│ ┌──────────────────────────────────────────────────┐ │
│ │ queue.rs (core + alloc)                          │ │
│ │  frame ─ Event::decode (event.rs) ─ Request      │ │
│ │  Request ─ Handler::admit ─ Session              │ │
│ │  Session ─ Handler::process_* ─ Command          │ │
│ │ ┌──────────────────────────────────────────────┐ │ │
│ │ │ handler.rs                                   │ │ │
│ │ │  ├ credential.rs  (HKDF / HMAC)              │ │ │
│ │ │  ├ account.rs  session.rs                    │ │ │
│ │ │  ├ meet.rs  (in-memory, lifetime)            │ │ │
│ │ │  ├ sync.rs  (Collection)                     │ │ │
│ │ │  └ file_store.rs  (FileStore)                │ │ │
│ │ └──────────────────────────────────────────────┘ │ │
│ └──────────────────────────────────────────────────┘ │
│  FsStore (std::fs)   now (SystemTime)                │
└──────────────────────────────────────────────────────┘
```

| server | client |
|-|-|
| `host.rs`(`serve`、`http::frame`、`process_event`、`flush`、`emit`、`report_error`) | `host.rs`(`serve`、`process_event`、`flush`、`emit`、`report_error`)、`arena.rs`(リングの長さprefix) |
| `http.rs`(`Message`、`Response`) | `host.rs`(`Event`、`Command` のフレーム形式) |
| `queue.rs`(`Queue::process`、`run`、`dispatch`) | `queue.rs`(`Queue::process`、`run`、`dispatch`) |
| `event.rs`(`Event::{Request, Session, Maintain}`) | `event.rs`(`Event`) |
| `handler.rs`(`Handler::process_*`) | `Handler::process_*` |

# 不採用

| crate | 理由 |
|-|-|
| tokio, axum, hyper | 前段がリバースプロキシで、API がポーリング型(Meet.md)なので、同期の `std::net` と固定数スレッドで足りる。非同期が必要になった時に executor を選ぶ |
| httparse | 前段が正規化した HTTP/1.1 の狭い部分集合しか受けないので、`http.rs` の厳格なパーサで足りる |
| serde, serde_json | 内部向けバイナリフレームプロトコルで十分 |
| rusqlite | C 言語の SQLite を抱える。`file_store.rs`(snapshot / log、単一 writer)で要件を満たす |
| opaque-ke, srp | PAKE は TLS 終端点に対して `authentication_key` を隠せるが、セッション Cookie は同じ終端点を通るので守れる範囲が小さい。依存木(楕円曲線、VOPRF)に見合わない。`credential::PROTOCOL` を版管理しているので、後から OPAQUE を新しいprotocol番号として追加できる |
| rustls, ureq | サーバーから外へ出る HTTPS は TURN 資格情報の取得だけで、前段の proxy で代替する |
| base64 | バイナリワイヤなので不要。Cookie 値は16進法(`credential::to_hexadecimal`) |

# HTTP の受理範囲

| 項目 | 範囲 |
|-|-|
| メソッド | DELETE, GET, POST, PUT(番号は`http::Method`と一致) |
| 版 | HTTP/1.1(keep-alive 既定)、HTTP/1.0(close 既定) |
| 本文 | `Content-Length` のみ。`Transfer-Encoding` は 411。前段は本文をバッファして `Content-Length` 付きで渡す |
| 上限 | ヘッダ部`SERVER_HTTP_HEADER_SIZE_MAX`、ヘッダ数`SERVER_HTTP_HEADER_COUNT_MAX`、本文`event::BODY_SIZE_MAX`(端末が1つの`Fetch`で送れる本文の上限)。超過は 431 / 413 |
| パス | `/` 始まり、印字可能 ASCII、`.` と `..` セグメント無し。クエリは `?` で分離 |

# 認証とE2EE

Mozilla Sync(onepw)と Proton Mail を参考に、パスワードから「認証に使う鍵」と「データを守る鍵」を分離する。

```
password, email
   │ Argon2id (m = 19 MiB, t = 2, p = 1), salt = HKDF(email)
   ▼
stretch (32 B, 端末のみ)
   ├─ HKDF "auth" ─▶ authentication_key ──TLS──▶ server: verifier = HMAC(pepper, authentication_key)
   └─ HKDF "wrap" ─▶ wrap_key ─▶ root_key を AEAD (XChaCha20-Poly1305) で包む ─▶ server: wrapped_root (不透明)

root_key (32 B 乱数、初回有効化時に端末が生成)
   └─ HKDF "store/{name}" ─▶ store_key ─▶ レコードごとの AEAD (XChaCha20-Poly1305)
```

`root_key`は世代(`generation`、u8、1始まり)と対で扱う。包む平文は`[generation][root_key]`で、レコードは先頭の`generation`で復号に使う`root_key`を選ぶ。`root_key`を入れ替えるときは世代を1つ進め、全wrapperを包み直してレコードを再暗号化する。

| 項目 | Mozilla Sync | 本設計 | 理由 |
|-|-|-|-|
| ストレッチ | PBKDF2 1000 回(quickStretch) | Argon2id、OWASP 推奨値 | 端末側の計算で辞書攻撃に対抗する。wasm の 128 MiB 上限内 |
| salt | email から導出 | `HKDF(email)` | ログイン前のサーバー往復が不要で、ユーザー存在の照会口を作らない |
| サーバー側ハッシュ | scrypt(authPW) | `HMAC(pepper, authentication_key)` | `authentication_key` は 256 bit の導出鍵で、推測する経路は端末側 Argon2 を通るしかない。サーバーでの再ストレッチは CPU を消費するだけで強度に寄与しない。pepper はプロセス管理側の credential として渡し、DB 単体の漏洩を無意味にする |
| データ鍵 | kB を unwrapBKey で包む | `root_key` を `wrap_key` で包む | パスワード変更は包み直しだけで済み、データの再暗号化が不要 |
| 暗号化 | AES-256-CBC + HMAC-SHA256(鍵は別々に導出) | XChaCha20-Poly1305(AEAD) | 暗号化と改ざん検知を 1 つの鍵・1 回の処理で行い、鍵の組み合わせ違いや MAC の検証漏れが起きない。nonce は 24 B の乱数で、複数端末が同じ鍵で生成しても衝突を考慮しなくてよい。`wrapped_root` は `nonce ‖ ciphertext ‖ tag`、レコードは `generation ‖ nonce ‖ ciphertext ‖ tag` の形で保存し、レコードの AAD に `generation` と `identifier` を含めることで別レコードへの差し替えを検出する |

サーバーが保証すること:

- パスワード、`stretch`、`wrap_key`、`root_key`、`store_key`、平文レコードのいずれもサーバーに届かない。
- DB だけが漏れても、`verifier` は pepper 無しに検証できず、`wrapped_root` と暗号文は復号できない。
- DB と pepper が両方漏れた場合の総当たりコストは、1 候補ごとに端末側 Argon2id 1 回である。
- ログイン失敗の応答と所要時間を、ユーザー不在とパスワード不一致で揃える(不在時はダミーの検証子で HMAC を計算する)。

## パスキー

WebAuthnのPRF拡張の出力を、パスワードの`stretch`の代わりに使う。サーバーはWebAuthnの署名を検証せず、パスワードと同じく`verifier`と`wrapped_root`だけを扱う。

```
PRF(credential, salt = credential::PRF_SALT) (32 B, 認証器と端末のみ)
   │ HKDF "extract"
   ▼
stretch ─▶ 以降はパスワードと同じ (authentication_key, wrap_key)
```

| 項目 | 内容 |
|-|-|
| protocol | 1パスワード、2パスキー。wrapperごとに持つ |
| wrapper | アカウント1に対して最大`account::WRAPPER_MAX`個。各wrapperが`protocol, identity, verifier, wrapped_root`を持ち、同じ`root_key`を包む。パスワードのwrapperは1個までで`identity`は空、パスキーはcredential ID(1〜`credential::IDENTITY_MAX` B、システム全体で一意) |
| ログイン | protocol 1は`identity`にemailを入れ、emailから引く。protocol 2はcredential IDから引く。ダイアログの送信は1つで、パスワードが空で「作成」なしならprotocol 2を使う |
| 有効化 | パスワードでのみ行う。パスキーはパスワードのセッションに`PUT /v1/account/wrapper`で足す |
| 登録時のPRF | `create()`がPRF出力を返さない認証器では、続けて同じcredential IDで`get()`を呼ぶ |
| challenge | 署名を検証しないので、端末の乱数で足りる |
| 失効 | パスワード変更はパスワードのwrapperだけを差し替える。全wrapperの鍵を失うとデータを失う |
| 復旧 | パスワードのwrapperを復旧用に残す。パスワードでセッションを得たら、その場でパスキーの追加(`create()`、`PUT /v1/account/wrapper`)を始める。追加の成否は追わない |
| saltの入れ替え | 未実装。新しいsaltは新しいprotocol番号として足す。`get()`の`first`に新salt、`second`に旧saltを渡して1回の認証で両方の出力を得る。旧出力の鍵で`root_key`を開き、新出力の鍵で包んだwrapperを`PUT /v1/account/wrapper`で足す。旧wrapperの削除はwrapperの削除APIを待つ |

# セッション

| 項目 | 内容 |
|-|-|
| Cookie | 32 B の CSPRNG。`{SERVER_SESSION_COOKIE_NAME}=<hex>`、`HttpOnly; Secure; SameSite=Strict; Path={SERVER_SESSION_COOKIE_PATH}`。サーバーは `SHA-256(cookie)` のみ保存する |
| 期限 | 作成から`SERVER_SESSION_LIFETIME_SECONDS`、最終アクセスから`SERVER_SESSION_INACTIVITY_SECONDS`。ログイン成功で再発行、ログアウトでサーバー側を削除 |
| CSRF | 前段で行う。Cookie の `SameSite=Strict` と、前段の `Sec-Fetch-Site` / `Origin` 判定。server は `Origin` を扱わない |
| 端末 | ログインごとに `(user, device)` を記録し、Meet の `peer` id(u64 乱数)を発行する |
| 有効化 | 公開の登録機能は持たない([Calendar.md](./Calendar.md) の方針)。`SERVER_ALLOWLIST_PATH` に書かれた email だけが初回の `PUT /v1/account` で有効化できる。allowlist は起動時に 1 度だけ読む |
| 再認証 | パスワード変更は現在の `authentication_key` と新しい `authentication_key`、新しい `wrapped_root` を一度に受け取る |

# API

| Method | Path | Body | Response | 前段 |
|-|-|-|-|-|
| GET | `/v1/health` | - | `[1: u8][uptime: u64]` | ループバックのみ許可 |
| PUT | `/v1/account` | `[protocol: u8][email: str][authentication_key: 32][wrapped_root: bytes]` | 201 `[user: u32]`。400 protocol 1以外、403 未許可、409 有効化済み | lockout、form 制限 |
| PUT | `/v1/session` | `[protocol: u8][identity: bytes][authentication_key: 32]`。`identity`はprotocol 1でemail、2でcredential ID | 200, `Set-Cookie`, `[user: u32][device: u16][peer: u64][wrapped_root: bytes]`。401 は不在と不一致で同一 | lockout、form 制限 |
| GET | `/v1/session` | - | 204 / 401 | `auth_request` 用 |
| DELETE | `/v1/session` | - | 204 と Cookie 消去 / 401 | |
| PUT | `/v1/account/password` | `[current: 32][next: 32][wrapped_root: bytes]` | 204 と Cookie 消去(全端末のセッションを失効) | lockout |
| PUT | `/v1/account/wrapper` | `[protocol: u8][identity: bytes][authentication_key: 32][wrapped_root: bytes]`。protocolは2のみ | 204。409はcredential ID登録済みまたはwrapper数の上限 | lockout |
| POST | `/v1/meet/poll` | - | `[count: u16]([from: u64][kind: u8][payload: bytes])*`。待ち行列の先頭から、本文が`BODY_SIZE_MAX`に収まる分 | |
| POST | `/v1/meet/signal` | `[target: u64][kind: u8][payload: bytes]` | 204。409 は相手の待ち行列が満杯 | |
| GET | `/v1/meet/ice` | - | TURN 提供元の `iceServers` JSON | `auth_request` の後に提供元へ proxy。server は関与しない |
| POST | `/v1/sync/{store}/pull` | `[since: u64]` | `[head: u64][more: u8][count: u16]([identifier: 16][version: u64][flags: u8][ciphertext: bytes])*` | |
| POST | `/v1/sync/{store}/push` | `[count: u16]([identifier: 16][base: u64][flags: u8][ciphertext: bytes])*` | `[head: u64][count: u16]([status: u8][version: u64][flags: u8][ciphertext: bytes])*`。`status` は 1 受理 / 2 競合(サーバーの現在値を伴う)。`count`は要求の`count`以下で、要求の先頭からの結果 | |

`{store}` は英数字と `_` `-` の 32 文字以内。メソッドとパスの組が上表に無いもの、本文が上表の形式に合わないものは、いずれも `Event::decode` の失敗(`FrameError::Decode`)として 400 を返す。認証の要るリクエストで Cookie が無いものは、`Cookie::ZERO` として扱い 401 を返す。

# Wire format

[CONTRIBUTING.mdのWire format](../CONTRIBUTING.md#wire-format)に無い、feature `server`の形式を示す。`http::Message`、`http::Response`、Cookie、allowlistはテキストで、それ以外は同節の規約で並べる。リクエストと応答の本文は[API](#api)の表にある。

| 型 | 用途 | 表現 |
|-|-|-|
| `http::Message` | 受信 | `{method} {target} HTTP/1.{0,1}\r\n({name}: {value}\r\n)*\r\n[body: u8; Content-Length]`。`target`は`{path}`または`{path}?{query}`。ヘッダ名は小文字に揃え、値は前後の空白を除く。`Content-Length`が無ければ本文は空。範囲は[HTTP の受理範囲](#http-の受理範囲) |
| `http::Response` | 送信 | `HTTP/1.1 {status} {reason}\r\nContent-Length: {bytes}\r\n(Content-Type: application/octet-stream\r\n)?Cache-Control: no-store\r\n({name}: {value}\r\n)*\r\n[body: u8; bytes]`。`Content-Type`は本文が空でないときだけ付く。追加のヘッダは`Set-Cookie`(`host::Command::response`)、`Connection: keep-alive`または`Connection: close`(`host::flush`)の順 |
| `session::cookie_from_header` | 受信 | `Cookie`ヘッダの`;`区切りの`{name}={value}`のうち、`name`が`SERVER_SESSION_COOKIE_NAME`で、`value`が16進64桁(32 B)の最初のもの。無ければ0...0 |
| `session::set_cookie` | 送信 | `{name}={hex}; Max-Age={SERVER_SESSION_LIFETIME_SECONDS}; Path={SERVER_SESSION_COOKIE_PATH}; Secure; HttpOnly; SameSite=Strict`。`hex`は小文字の16進64桁 |
| `session::clear_cookie` | 送信 | `{name}=; Max-Age=0; Path={SERVER_SESSION_COOKIE_PATH}; Secure; HttpOnly; SameSite=Strict` |
| `event::Credential` | 受信 | `[protocol: u8][identity: bytes][authentication_key: 32]` |
| `host::Command::reject` | 送信 | 本文は`[lib.rs::Error]`。statusは下表 |
| `account::Wrapper` | 保存 | `[protocol: u8][identity: bytes][verifier: 32][wrapped_root: bytes][created: u64]` |
| `account::Record` | 保存 | `[email: str][wrappers: [Wrapper; count]][created: u64][modified: u64][last_device: u16]`。FileStoreのidが`user` |
| `session::Record` | 保存 | `[digest: 32][user: u32][device: u16][peer: u64][created: u64][seen: u64]` |
| `sync::Record` | 保存 | `[version: u64][flags: u8][identifier: 16][ciphertext: bytes]` |
| `account::parse_allowlist` | 設定 | 1行に1件のemail。各行を`credential::normalize`に通し、通らない行は読み飛ばす |

`handler.rs`の`the_stored_layout_is_frozen_for_the_store_version`が、保存の3つの`Record`のバイト列を`VERSION`のmajorとminorに対して固定している。

| status | `lib.rs::Error` |
|-|-|
| 400 | 下記以外 |
| 401 | `Account(Unauthorized)` |
| 403 | `Account(NotAllowed)` |
| 409 | `Account(AlreadyRegistered)`, `Account(Full)`, `Meet(Full)` |
| 411 | `Http(TransferEncoding)` |
| 413 | `Http(BodyTooLarge)` |
| 431 | `Http(HeaderTooLarge)` |
| 500 | `FileStore(*)`, `Account(Record)`, `Account(Store)`, `Session(*)`, `Sync(Record)`, `Sync(Store)` |
| 505 | `Http(Version)` |

# Meet

[Meet.md](./Meet.md) のシグナリングを、ログイン済み端末の `peer` id で行う。

- `from` はサーバーがセッションから埋め、クライアントは詐称できない。`target` は任意の `peer` で、受け入れるかは相手側が決める。
- インメモリ。`target` ごとに `VecDeque`(上限`SERVER_MEET_QUEUE_MAX`件)、寿命`SERVER_MEET_LIFETIME_SECONDS`。ディスクには書かない。
- `kind`は1 offer、2 answer、3 candidate。`payload`は`PAYLOAD_MAX`(16KiB)以下のバイト列で、serverは長さだけを検査する。中身の形式は[Meet.md](./Meet.md)のワイヤ節にある。
- `/v1/meet/poll` はオンライン申告を兼ね、`last_seen` を更新する。応答に収まらなかったsignalは待ち行列に残り、次のpollで返る。
- TURN 資格情報は前段が提供元から取得する。server は `GET /v1/session` で `auth_request` に答えるだけで、HTTPS クライアントを持たない。
- ポーリング間隔が負担になった時は、接続ごとに1スレッドを使う長時間ポーリングかWebSocketを`host.rs`に足す。coreの`meet.rs`は変えない。

| | 長時間ポーリング | WebSocket |
|-|-|-|
| HTTPの追加実装 | 無し。`/v1/meet/poll`の応答を、signalが届くか保留時間が切れるまで遅らせる | `Upgrade`の受理、`Sec-WebSocket-Accept`(SHA-1とbase64)、フレームの読み書き(マスク解除、分割、ping / pong、close) |
| 依存 | 増えない | SHA-1の実装が要る。`Cargo.lock`にあるのは`sha2`と`base64ct`(間接依存)で、SHA-1は無い |
| 接続スレッド | 待っている端末1台につき1本を占有する | 接続中の端末1台につき1本を占有する |
| 端末側 | `Meet`がpollの応答を受けた直後に次のpollを出す。`Command` / `Event`は増えない | WebSocketを開く、送る、閉じる`Command`と、受信の`Event`、host.jsの実行部が要る |
| 前段 | 保留時間を前段の読み取りタイムアウトより短くする | `Upgrade`を通す設定が要る |

どちらも、下の並行モデル(`SERVER_CONNECTION_THREAD_COUNT`本のスレッドが`accept`から接続の終了までを受け持つ)のままでは、待っている端末の数がスレッド数で頭打ちになる。待ちを受け持つ仕組みを`host.rs`に足すことが前提になる。

# Sync

- レコードは `identifier: [u8; 16]`(端末が生成する乱数。複数端末で衝突しない)、`version: u64`(サーバーが store ごとに単調に振る)、`flags`(bit 0 が削除)、`ciphertext: bytes`(端末が `store_key` で暗号化)。
- app の FileStore の id(u32)はプロセス内で閉じた値なので同期の識別子には使わず、app 側は `identifier` を持たせる。
- サーバーは `(user, store)` ごとに 1 つの FileStore を持ち、値に `[version][flags][identifier][ciphertext]` を入れる。`identifier → id` と `version → id` の索引は open 時にメモリ上で組み、`version` の重複や 0 は壊れたレコードとして open を拒む(`sync::Collection`)。
- 往復は状態を持たない。`pull` は `since` より大きい `version` を昇順に、レコードの合計が`sync::PULL_SIZE_MAX`(応答の本文が`BODY_SIZE_MAX`に収まる大きさ)になるまで返し、続きがあれば `more` を立てる。端末は最後の `version` を次の `since` にする。
- `push` は各レコードの `base`(端末が最後に見た `version`、未知なら 0)を持ち、サーバーの現在値と一致すれば `head + 1` を振る。不一致はサーバーの現在値を競合として返し、マージは暗号文を復号できる端末側で行う。応答の本文が`BODY_SIZE_MAX`を超える手前で処理を止め、要求の先頭からそこまでの結果だけを返す。処理しなかったレコードは変更しない。`ciphertext`は`sync::CIPHERTEXT_SIZE_MAX`まで(平文は`vault::PLAINTEXT_SIZE_MAX`まで)。`CIPHERTEXT_SIZE_MAX`は、最大のレコード1件がpullの応答、pushの要求、pushの応答のどの本文にも収まる大きさである。
- 削除は `flags` の bit 0 を立てた tombstone で、`ciphertext` は空にして保持する。compact 方針は運用で決める。
- `sync.rs` の `two_devices_converge` が、2 端末がランダムに push / pull を繰り返しても最後の pull で全員がサーバーと一致することを、seed 固定の乱数で確かめている。

## 端末側

`src/sync.rs`の`Replica`が、store1つ分の端末側の状態(`since`と、`identifier`ごとの`base`、内容、未送信の印)を持つ。I/Oと暗号は持たず、内容は不透明なバイト列(`None`は削除)。calendarとcoc7thのhandlerはまだ`Replica`を使っていない。

- `set`は内容を置き換えて未送信にする。`CIPHERTEXT_SIZE_MAX`を超える内容は受け取らない。
- `request`は、未送信があれば`identifier`順に、本文が`BODY_SIZE_MAX`に収まるだけ(`PUSH_SIZE_MAX`)の`Request::Push`、無ければ`Request::Pull { since }`を返す。`Request::body`がAPI表の本文になる。
- `respond`は、応答の本文を全て復号できたときだけ状態を変える。戻り値は、pullの最後のページを受け取り、未送信が無いときに`Standing::Settled`。pushの後は必ず`Unsettled`で、次のpullで他の端末の変更を受け取る。
- pullしたレコードの`version`が`base`以下なら読み飛ばす。自分のpushが受理された版を、後のpullで受け取り直す場合がこれに当たる。
- pushの応答の件数が要求より少ないときは、結果の無いレコードを未送信のまま残す。件数が0の応答は復号の失敗として扱う。
- pushが受理されると`base`をその版にする。送った後に内容が変わっていれば未送信のままにする。
- 競合(pushの`status`2、または未送信の内容があるところへpullで新しい版が届く)では、サーバーの内容と手元の内容が同じなら未送信を解くだけにする。pushの応答が失われて同じ内容を送り直した場合がこれに当たる。違えば、呼び出し側の`merge(identifier, 手元, サーバー)`の結果を手元の内容にし、`base`をサーバーの版にして、結果がサーバーの内容と違うときだけ未送信にする。
- 競合の`version`が0(サーバーにレコードが無い)なら`base`を0に戻し、次のpushで作り直す。
- `Replica`と`Collection`の間を行き来するのは`Request::body`と応答の本文だけで、HTTPのメソッド、パス、ヘッダには依存しない。
- `sync::simulation`の3つのテストは、端末、実物の`Collection`、ワイヤの符号化を通し、seed固定の乱数で編集、往復、要求と応答の欠落、応答の遅着、サーバーの開き直しを流す。静止後に、未送信が残らないこと、全端末の`since`が`head`に等しいこと、全端末の内容と`base`がサーバーと一致することを別々に検査する。両側を残すマージでは`set`した内容が1つも失われないこと、欠落の無い単独の端末では`merge`が呼ばれずサーバーが最後の内容を持つことも検査する。`SEED=<n>`で1件だけ再現できる。

決めていないこと。

- `Replica`の状態(`since`、`base`、未送信)の保存先。FileStoreのレコードは`base`を持たない。
- objectごとの`merge`の中身。
- サーバーの`head`が端末の`since`より小さいとき(サーバーのデータが巻き戻ったとき)の扱い。
- 再送のたびに暗号化し直すと暗号文が変わり、応答が失われたpushの再送が「同じ内容」と判定されず`merge`に回る。`merge`は同じ平文に対して同じ結果を返す必要がある。
- 端末側のtombstoneを消す時期。

# FileStore

`host.rs` の `FsStore`(`std::fs`、unix)を使う。`OpfsStore` との対応は次のとおり。

| app(OPFS) | server(std::fs) |
|-|-|
| `FileSystemSyncAccessHandle.read / write` | `FileExt::read_at / write_at` |
| `flush` | `File::sync_data` |
| `truncate` | `File::set_len` |
| `open(root, path)`(非同期、ルートは`host::serve`のローカル変数) | `open(path)`(同期、ルートは`host::root`が1度だけ入れる`ROOT`) |
| `DOMException` 名による分類 | `io::ErrorKind` による分類(`QuotaExceeded` は `StorageFull`) |

| Path | Content |
|-|-|
| `{SERVER_DATA_PATH}/account.{version}.{snap,log}` | ユーザー、wrapper(検証子、`wrapped_root`)、端末 |
| `{SERVER_DATA_PATH}/session.{version}.{snap,log}` | セッション(ハッシュ、期限) |
| `{SERVER_DATA_PATH}/user/{user}/{store}.{version}.{snap,log}` | 同期レコード |

- `{store}`は32バイトまで(`STORE_NAME_LENGTH_MAX`)で、`user/{user}/{store}`が`file_store::NAME_LENGTH_MAX`(52)バイトに収まることを`handler.rs`がコンパイル時に確かめる。
- `{version}`は16進6桁(major、minor、patchの順)で、`file_store::FilePath`が組む。`handler.rs`の`open`が呼ぶ`FsStore::handles`は、majorとminorが`lib.rs::VERSION`と同じ版のファイルがあればその最大の版を開き、無ければ`VERSION`で作る(`Version::find`)。
- 変更を伴うリクエストの応答前に `save` する。`compact` は起動時と`SERVER_COMPACT_INTERVAL_SECONDS`ごと。
- 単一 writer なので、バックアップは `compact` 直後の snapshot を別ホストへ複製する。
- OPFS の `SyncAccessHandle` が持つ排他ロックに相当するものは置いていない。単一プロセスで、`Handler` が同じ store を 1 度しか開かないことで単一 writer を守る。
- `file_store.rs` の `cases`(故障注入の sweep、モデル walk、torn tail)を `MemoryStore` / `OpfsStore` / `FsStore` で回す。

## 並行モデル

- `std::net` のブロッキング I/O。`SERVER_CONNECTION_THREAD_COUNT` 本のスレッドが同じ `TcpListener` で `accept` し、接続ごとに読み取り`SERVER_READ_TIMEOUT_SECONDS`、書き込み`SERVER_WRITE_TIMEOUT_SECONDS`のタイムアウトで keep-alive を回す。
- 状態は`Mutex<Queue>`1つ。`Queue::process` は短い同期関数で、ロック保持中に I/O をしない(FileStore の `save` だけが例外で、これは設計上ロック内で行う)。
- `serve`を呼んだスレッドが`SERVER_MAINTAIN_INTERVAL_SECONDS`ごとに`Event::Maintain`を実行し、その都度、終了した接続スレッドの有無を確かめる。接続スレッドの終了(`accept`の失敗、debugビルドでのpanic)と`Mutex`のpoisonを検出すると`serve`が`Err`を返してプロセスが終了し、プロセス管理側が再起動する。releaseビルドは`panic = "abort"`なので、panicの時点でプロセスが終了する。poison後の接続には500を返す。
- maintainの失敗は`host::Command::Error`としてstderrに出す。
- 設定の誤りは終了コード2で終了する。プロセス管理側はこれを再起動しない(`RestartPreventExitStatus=2`)。
- 非同期化が必要になった時は `host.rs` だけを差し替える。