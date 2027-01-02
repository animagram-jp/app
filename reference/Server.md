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

# User

`server/account.rs`の`User`は、`object::Record`の本文である。`Head`の`identifier`が利用者を表す唯一の値で、セッション、`Principal`、同期データの保存パス、ログインの応答のすべてがこれを使う。`account`の`FileStore`のid(u32)は索引の中だけで使い、外に出さない。

| 項目 | 内容 |
|-|-|
| `identifier` | 有効化したときにサーバーが作る。以後変わらない |
| `created`、`modified` | 有効化、パスワード変更、wrapper追加の時刻。ログインでは変えない |
| `email` | ログインで引く値。正規化済み |
| `wrappers` | [認証とE2EE](#認証とe2ee)のwrapper |
| `last_device` | 最後に発行した端末番号 |

同じ`identifier`のレコードが2件あれば、壊れたレコードとしてopenを拒む。

# API

| Method | Path | Body | Response | 前段 |
|-|-|-|-|-|
| GET | `/v1/health` | - | `[1: u8][uptime: u64]` | ループバックのみ許可 |
| PUT | `/v1/account` | `[protocol: u8][email: str][authentication_key: 32][wrapped_root: bytes]` | 201 `[user: 16]`。400 protocol 1以外、403 未許可、409 有効化済み | lockout、form 制限 |
| PUT | `/v1/session` | `[protocol: u8][identity: bytes][authentication_key: 32]`。`identity`はprotocol 1でemail、2でcredential ID | 200, `Set-Cookie`, `[user: 16][device: u16][peer: u64][wrapped_root: bytes]`。401 は不在と不一致で同一 | lockout、form 制限 |
| GET | `/v1/session` | - | 204 / 401 | `auth_request` 用 |
| DELETE | `/v1/session` | - | 204 と Cookie 消去 / 401 | |
| PUT | `/v1/account/password` | `[current: 32][next: 32][wrapped_root: bytes]` | 204 と Cookie 消去(全端末のセッションを失効) | lockout |
| PUT | `/v1/account/wrapper` | `[protocol: u8][identity: bytes][authentication_key: 32][wrapped_root: bytes]`。protocolは2のみ | 204。409はcredential ID登録済みまたはwrapper数の上限 | lockout |
| POST | `/v1/meet/poll` | - | `[count: u16]([from: u64][kind: u8][payload: bytes])*`。待ち行列の先頭から、本文が`BODY_SIZE_MAX`に収まる分 | |
| POST | `/v1/meet/signal` | `[target: u64][kind: u8][payload: bytes]` | 204。409 は相手の待ち行列が満杯 | |
| GET | `/v1/meet/ice` | - | TURN 提供元の `iceServers` JSON | `auth_request` の後に提供元へ proxy。server は関与しない |
| POST | `/v1/sync/{store}/pull` | `[epoch: u64][since: u64]` | `[epoch: u64][head: u64][more: u8][count: u16]([identifier: 16][version: u64][flags: u8][ciphertext: bytes])*` | |
| POST | `/v1/sync/{store}/push` | `[epoch: u64][count: u16]([identifier: 16][base: u64][flags: u8][ciphertext: bytes])*` | `[epoch: u64][head: u64][count: u16]([status: u8][version: u64][flags: u8][ciphertext: bytes])*`。`status` は 1 受理 / 2 競合(サーバーの現在値を伴う)。`count`は要求の`count`以下で、要求の先頭からの結果。`epoch`が違えば0件 | |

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
| `account::User` | 保存 | `object::Record<User>`の`[kind: u8][Head][email: str][wrappers: [Wrapper; count]][last_device: u16]`。`Head`の`identifier`が`user` |
| `session::Record` | 保存 | `[digest: 32][user: 16][device: u16][peer: u64][created: u64][seen: u64]` |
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
| 500 | `FileStore(*)`, `Account(Record)`, `Account(Store)`, `Session(*)`, `Sync(Record)`, `Sync(Store)`, `Sync(Random)` |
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
- `Collection`はopenのたびに乱数の`epoch`(0以外)を作り、保存しない。サーバーのデータを古い複製に戻すにも、空にするにもプロセスの再起動が要るので、`epoch`が変わっていないあいだ、`head`と`version`が戻ることはない。
- pullの要求の`epoch`が違えば、`since`を0とみなして先頭から返す。pushの要求の`epoch`が違えば、何も適用せず0件の結果を返す。
- 往復は状態を持たない。`pull` は `since` より大きい `version` を昇順に、レコードの合計が`sync::PULL_SIZE_MAX`(応答の本文が`BODY_SIZE_MAX`に収まる大きさ)になるまで返し、続きがあれば `more` を立てる。端末は最後の `version` を次の `since` にする。
- `push` は各レコードの `base`(端末が最後に見た `version`、未知なら 0)を持ち、サーバーの現在値と一致すれば `head + 1` を振る。不一致はサーバーの現在値を競合として返し、マージは暗号文を復号できる端末側で行う。応答の本文が`BODY_SIZE_MAX`を超える手前で処理を止め、要求の先頭からそこまでの結果だけを返す。処理しなかったレコードは変更しない。`ciphertext`は`sync::CIPHERTEXT_SIZE_MAX`まで(平文は`vault::PLAINTEXT_SIZE_MAX`まで)。`CIPHERTEXT_SIZE_MAX`は、最大のレコード1件がpullの応答、pushの要求、pushの応答のどの本文にも収まる大きさである。
- 削除は `flags` の bit 0 を立てた tombstone で、`ciphertext` は空にして保持する。compact 方針は運用で決める。
- `sync.rs` の `two_devices_converge` が、2 端末がランダムに push / pull を繰り返しても最後の pull で全員がサーバーと一致することを、seed 固定の乱数で確かめている。

## 端末側

`src/sync.rs`の`Replica`が、store1つ分の同期を行う。`FileStore`とアプリの型に依存しない部分だけを持ち、calendarとcoc7thで共通に使う。handlerとの間は`Link`が受け持つ([画面への接続](#画面への接続))。

### 保存先

同期の状態は、アプリのレコードと同じ`FileStore`に置く。`save`は全部か無しかで確定するので、レコードと状態が食い違わない。別のファイルに置くと、片方だけが古く戻ったときに、利用者が編集や削除をした場合と区別できない。

| 先頭の`u8` | 本体 | 件数 |
|-|-|-|
| 255(`State`) | `[identifier: 16][base: u64][held: u8][祖先: option][送信済みの内容: option option]` | レコードごとに1件 |
| 254(`Cursor`) | `[user: 16][epoch: u64][since: u64]` | storeに1件 |
| 0〜253 | アプリのレコード(`object::Record`) | - |

- `option`は`[0: u8]`または`[1: u8][値]`で、内容は`bytes`。内容の`None`は削除を表す。
- `sync::is_state`が、同期の状態とアプリのレコードを見分ける。storeの全レコードを扱う処理は、同期の状態を除く。
- 内容は平文で持ち、送るときに暗号化し、受け取ったときに復号する。鍵はログイン中のメモリにしか無いので、暗号文で持つとログイン前の編集を扱えない。
- 手元の変更は、祖先と今のレコードを比べて求める。画面側はレコードを保存するだけで、変更を通知しない。
- 祖先を持つので、保存量はレコードだけの場合の約2倍になる。
- 手元に無く、祖先も送信済みの内容も無いレコードの`State`は消す。

### 往復

暗号は`sync::Codec`(`seal`、`open`)として、マージは関数`merge`として、呼び出し側が渡す。

- `request`は、変更があれば`identifier`順に、本文が`BODY_SIZE_MAX`に収まるだけ(`PUSH_SIZE_MAX`)の`Request::Push`、無ければ`Request::Pull`を返す。pushする内容は、返す前に送信済みの内容として`save`する。`Request::body`がAPI表の本文になる。
- 未保存の編集があるあいだ、`request`は`Dispatch::Unsaved`を返し、`respond`は応答を捨てる。同期の`save`が利用者の未保存の編集を確定することも、`discard`が同期の結果を失うこともない。捨てた応答は、失われた応答と同じ扱いになる。
- pushの結果が分からない間、`request`は後の編集ではなく、送信済みの内容を送る。端末を開き直しても同じである。サーバーに届いた可能性のある内容は、`identifier`ごとに1つに限られる。
- `respond`は、応答の本文を全て復号できたときだけ状態を変え、1回の`save`で確定する。`save`が失敗したら`discard`で戻し、エラーを返す。
- pullしたレコードの`version`が`base`以下なら読み飛ばす。自分のpushが受理された版を、後のpullで受け取り直す場合がこれに当たる。
- pushの応答の件数が要求より少ないときは、結果の無いレコードを送信済みのまま残す。`epoch`が同じで件数が0の応答は、復号の失敗として扱う。
- pushが受理されると、`base`をその版に、祖先を送った内容にする。送った後の編集は変更として残る。
- 競合(pushの`status`2、または変更があるところへpullで新しい版が届く)は、下の規則を2回使って解く。1回目は祖先、送信済みの内容(無ければ手元の内容)、サーバーの内容から求める。2回目は送信済みの内容を祖先とし、手元の内容と1回目の結果から求める。2回目の結果を手元の内容に、サーバーの内容を祖先に、サーバーの版を`base`にする。

| 祖先、手元、サーバーの関係 | 結果 |
|-|-|
| 手元とサーバーが同じ、または手元が祖先と同じ | サーバー |
| サーバーが祖先と同じ | 手元 |
| 上記以外 | `merge(祖先, 手元, サーバー)`の戻り値。`Conflict`があれば同じ`save`で保存する |

- pushが受理されて応答だけが失われた場合、サーバーの内容は送信済みの内容と同じなので、`merge`を呼ばずに解ける。
- 競合の`version`が0(サーバーにレコードが無い)なら`base`と祖先を消し、次のpushで作り直す。
- `Replica`と`Collection`の間を行き来するのは`Request::body`と応答の本文だけで、HTTPのメソッド、パス、ヘッダには依存しない。

`respond`は`Answer`を返す。`changed`は、アプリのレコードが変わったかを表す。`standing`は次のとおり。

| `Standing` | 意味 |
|-|-|
| `Unsettled` | 続けて`request`を呼ぶ。pushの後は必ずこれになり、次のpullで他の端末の変更を受け取る |
| `Settled` | 最後のページまで受け取り、変更も無い |
| `Blocked` | 進められるものは終わったが、`Replica::blocked`の返すレコードが残っている |

### 全件の確認

応答の`epoch`が`Cursor`と違えば、サーバーが持つ全レコードを先頭から受け取って突き合わせる。初回の同期も`epoch`0として同じ経路を通る。サーバーを再起動するたびに、各端末は次の同期で全件を受け取る。

| サーバーのレコード | 処理 |
|-|-|
| 祖先と同じ内容 | `version`が`base`以下なら`base`を合わせる |
| `version`が`base`より大きい | 通常の競合の規則で解く |
| `version`が`base`以下で、内容が祖先と違う | 祖先は無いものとして解く。値の違う項目は`Modified`が大きい側になり、もう一方は`Conflict`に残る |
| `base`があるのに、最後まで現れない | `base`と祖先を消し、手元にあれば次のpushで作り直す |

- `head`が`Cursor`の`since`より小さければ巻き戻りが確実なので、すべてのレコードを祖先が無いものとして解く。
- 途中の進み具合はメモリだけに持ち、最後のページを終えたときに`Cursor`を進める。途中で落ちたら最初からやり直す。
- 確認が終わるまでpushしない。
- サーバーが巻き戻ると、失われた削除は取り消される。端末は削除したレコードの`State`を残さないためである。

### 保留

- 開けない、マージできない、`identifier`が合わない、または先頭が254以上のレコードは、`State`に`held`を立てて保留する。手元の内容は変えず、サーバーへも送らない。`since`は進め、他のレコードの同期は続ける。
- 保留したレコードは、新しい版が届いたとき、全件を確認したとき、`Replica`を作り直した最初の`request`で、もう一度開く。アプリを新しい版にして開き直せば解ける。
- 暗号化できない、または`CIPHERTEXT_SIZE_MAX`を超えるレコードは送らずに飛ばし、`request`のたびに確かめ直す。

### 利用者

- 最初の応答を受け取ったとき、`Cursor`に`User`の`identifier`を記録する。以後、違う利用者の`request`には`Dispatch::Stranger(記録した利用者)`を返し、応答は捨てる。別のアカウントのデータが混ざることはない。
- `Replica::reset`は同期の状態を消し、指定した利用者に結び直す。レコードは残り、次の同期でその利用者のデータと合わせる。利用者が選んだときだけ呼ぶ。サーバーのアカウントを作り直したときも`identifier`が変わるので、この操作が要る。

### 検証

`sync::simulation`の5つのテストは、端末、実物の`Collection`、ワイヤの符号化を通し、seed固定の乱数で編集、往復、要求と応答の欠落、応答の遅着、端末の保存中のクラッシュ、サーバーの開き直しを流す。静止後に、変更が残らないこと、全端末の`since`が`head`に等しいこと、全端末の内容がサーバーと一致することを検査する。`SEED=<n>`で1件だけ再現できる。

| 条件 | 検査 |
|-|-|
| サーバーを古い複製に戻す | 全端末とサーバーが一致する |
| 両側を残すマージ | 保存した内容が1つも失われない |
| 単独の端末 | `merge`が呼ばれず、サーバーが最後の内容を持つ |
| 端末ごとに別の項目だけを編集する | 各項目の最後の編集が残る |
| 同じ項目を編集し、削除もする | どの端末も置き換えていない値が、サーバーか`Conflict`のどちらかに残る |

### レコードのマージ

`object::merge`は、平文のレコード3つ(祖先、手元、サーバー)から1つを求める。項目の分け方は`object::Merge`を実装する型が決める。レコードの種別と型の対応は、アプリの`Kind`が`object::Kinds`で定める。calendarは`Tag`と`Appointment`を、coc7thは`Investigator`を扱う。

| 型 | `Merge::Item` | 1つの単位として選ぶ項目 |
|-|-|-|
| `Tag` | `Parent` | `parent` |
| | `Position` | `position` |
| | `Title` | `title` |
| `Appointment` | `Coverage` | `cells`、`start`、`end` |
| | `Title` | `title` |
| | `Types` | `types` |
| | `Status` | `status` |
| | `Note` | `note` |
| `Investigator` | `Occupation` | `occupation`、`occupation_name`、`occupation_skill_points` |
| | `Strength`などの能力値8つ | 能力値ごとの3つの数値 |
| | `Accounting`などの技能47個 | 技能ごとの`SkillValue`と、その技能の`specializations`の全件 |
| | `PersonalDescription`などの背景10個 | 項目ごとの本文 |
| | `Weapon`、`Armor`、`Equipment` | `weapons`、`armors`、`equipment`それぞれの全件 |
| | `SpendingLevel`、`Cash`、`Assets` | `wealth`の1つ |
| | `KeyConnection` | `key_connection` |
| | `Memos` | `memos`の全件 |
| | 上記以外 | 同名のフィールド1つ |

- `Item`は、利用者が1つの入力として編集する単位にする。別々に選ぶと誰も入力していない値になるものは、まとめて1つにする。
- `Item`の名前は、フィールド名をそのまま使う。複数のフィールドをまとめた項目は、それらが成す値の名前にする。
- `Merge::merge`は、両側が違う値に変えた項目でだけ、その`Item`を引数にして`choose`を呼ぶ。マージでの選択、選ばれなかった項目の記録、一覧、採用は、すべてこの1つの関数で行う。
- 片側だけが祖先から変えた項目は、変えた側の値にする。両側が違う値に変えた項目は、`Modified`が大きい側の値にする。同じ時刻ならサーバーの値にする。祖先が無いときは、値の違う項目をすべて両側が変えたものとして扱う。
- 日と場所と時刻は1つの単位にする。別々に選ぶと、どちらの端末も入力していない日時や場所の予約ができる。
- 職業の名前と、職業技能ポイントを求める能力値は、職業で決まるので1つの単位にする。
- `specializations`は技能ごとに分けて選ぶ。技能の間の並びは意味を持たない。片側と同じ内容になればその側の並びを保ち、どちらとも違えば技能の順に並べる。
- `weapons`、`armors`、`equipment`、`memos`の各件には識別子が無く、増減すると位置がずれて対応が付かないので、それぞれ全件を1つの単位にする。
- `types`は先頭が主となる種別で、並びに意味があるため、要素ごとには合わせない。
- 削除と編集が競合したときは、編集を残す。本文が祖先と同じなら`Modified`だけが違っていても削除する。
- `Head`はサーバーのものを使い、`Modified`は大きい方にする。本文がサーバーと同じになったときは、サーバーのレコードをそのまま返す。
- `Modified`は端末の時計による。時計のずれた端末では、両側が変えた項目の選び方が実際の順と逆になる。
- 復号できないレコード、種類の違うレコードは`ObjectError::Merge`にする。`Replica`はそのレコードを保留する。

### 選ばれなかった値

両側が変えた項目があると、`object::merge`は結果のレコードと一緒に`Conflict<B>`のレコードを返す。どの型のどの項目でも同じ形で、項目ごとの処理は要らない。

| 項目 | 内容 |
|-|-|
| `subject` | 対象のレコードの`identifier` |
| `items` | 両側が違う値に変えた`Item` |
| `alternative` | 選ばれなかった側のレコード全体。有効なのは`items`の項目だけで、`Modified`はその編集の時刻を示す。編集が削除に優先されたときは`None`で、`items`は空 |

- 対象と同じstoreに、独立した`identifier`のレコードとして保存し、同期する。マージしなかった端末でも同じ値を示せる。
- `kind`は`Merge::CONFLICT`で、対象の型ごとに1つ持つ(`TagConflict`、`AppointmentConflict`、`InvestigatorConflict`)。`alternative`は対象と同じ形のレコードで、`None`は0の1バイトで表す。
- 作った後は書き換えない。解決は削除で表す。どの端末で解決しても、tombstoneで全端末から消える。
- マージの結果、`Conflict`、同期の状態は、1回の`save`で保存する。別々に保存すると、途中で止まったときに選ばれなかった値を失う。

画面が行うこと。

| 操作 | 処理 |
|-|-|
| 競合のあるレコードに印を付ける | `Conflict`を`subject`で引く |
| 項目と値を並べる | `Conflict::differences(現在の本文)`が返す`Item`ごとに、項目名、現在の値、`alternative`の値、それぞれの`Modified`を示す。マージの後の編集で両者が同じ値になった項目は返らない |
| 項目を採用する | `Conflict::adopt(現在の本文, 選んだItem)`の戻り値を保存し、`Modified`を更新する。選んでいない項目と、マージの後に編集した他の項目は変わらない |
| 削除を採用する | `alternative`が`None`のとき`adopt`は`None`を返すので、対象と`Conflict`を削除する |
| 今の値のままにする | `Conflict`を削除する |
| `alternative`が`Some`で`differences`が空、または対象のレコードが無い | 示すものが無いので、`Conflict`を削除する |

- 項目名と値の表示は、`Item`の全variantを`_`無しの`match`で書く。項目を足したときに表示が無ければコンパイルが失敗する。
- 応答が失われたpushの後に編集を続け、送信済みの内容が競合で選ばれなかったときは、自分の古い値も`Conflict`に残る。

### 画面への接続

`Replica`と両アプリのhandlerの間に`sync::link::Link`を置く。`Meet`と同じく、`Fetch`と`SetTimeout`の番号、応答の対応付け、次に送る時機を持ち、`Notice`と`Command`を返す。

`Link`、`Keyring`、store、ダイアログ、トースト、保存の表示は`handler::State`が持ち、両アプリの`Handler`は`State`を1つ持つ。この節でhandlerが行うと書いた処理は、`State`と、`handler::Handler`の既定の実装が行う。アプリごとに書くのは次だけである。

| アプリごとの定義 | 内容 |
|-|-|
| `Kind`の`object::Kinds` | レコードの種別と型の対応 |
| 各レコードの`conflict::Describe` | 競合の画面に出す、レコードの名前、項目名、値 |
| `Page`の`handler::Layout` | 競合のボタン、再読み込みのボタンなどのidの対応 |
| `Handler::redraw` | storeの内容からの描き直し |
| `Handler::import` | 読み終えたファイルの取り込み |
| `Handler::editing` | ダイアログの外での編集中か |

- `State::mark_unsaved`はstoreを変えたときに呼び、描き直しの印を立てる。`Handler::resume`が、編集中でなければ`redraw`と競合の件数の描画をまとめて行う。
- storeが無い間に読み終えたファイルは`State`が持ち、storeが付いたときに`import`へ渡す。

```
handler ─ 契機 ─▶ Link ─ request ─▶ Replica ─▶ FileStore
   ▲               │ ▲
   │ Notice        │ └─ Response / Timeout (queue.rs)
   └───────────────┘
                   └─ Command::{Fetch, SetTimeout} ─▶ host
```

| `Link`が持つ値 | 内容 |
|-|-|
| `replica` | `Replica`。storeを開き直したら作り直す |
| `flight` | 応答を待っている`Request`と、送った時刻。同時に1つだけ |
| `current` | 今の番号。送るたび、待つたびに進め、`Fetch`とその`SetTimeout`で同じ番号を使う。違う番号の`Response`と`Timeout`は捨てる |
| `deferred` | 編集中のために見送った同期があるか |
| `standing` | 最後の`Standing`。失敗したら消す |
| `blocked` | 最後に数えた、同期できない件数 |
| `renewing` | 401を受けてから、200を受けるまで |
| `visible` | ページが表示中か |

- `Fetch`のパスは`/api/v1/sync/{store}/pull`と`push`で、`{store}`は`file_store::Identifier`の`name`(`calendar`、`coc7th`)。版は含めない。
- `Codec`の実装は`sync::Cipher`で、`Session`の`Root`とstoreの名前から作る。鍵は`vault::store_key`で求める。マージには、アプリの`Kind`の`Kinds::merge`を渡す。

handlerは、storeを開いていてログイン中なら`Context`(store、利用者、`Codec`、マージの関数、編集中か、現在時刻)を、そうでなければ`None`を渡す。

| 関数 | 呼ぶとき |
|-|-|
| `start` | [契機](#契機)のうち、下の関数に当たらないもの |
| `resume` | イベントを1つ処理し終えるたび。編集が終わり、`deferred`が立っているときだけ始める |
| `process_attached` | `Event::StoreAttached`。待っていた応答を捨てて始める |
| `process_visibility`、`process_timeout`、`process_response` | 同名のイベント。後の2つは、番号が`link::REQUESTS`の外なら`None`を返す |
| `deferred` | イベントを1つ処理し終えたとき、`resume`を呼ぶかを決める |
| `await_login` | ログインが、接続できずに失敗した。60秒後の契機を作る。既に待っていれば`None`を返す |
| `reset` | 別の利用者のstoreを、今のアカウントに移すと選んだ |
| `stop` | ログアウトした。待っていた応答を捨て、`visible`以外を最初の値に戻す |

| `Notice` | handlerの処理 |
|-|-|
| `Changed` | レコードが変わったので描き直す |
| `Settled` | `Persistence::Synced`にする |
| `Blocked { count, grown }` | `Persistence::Stored`にする。`grown`なら件数を示す |
| `Failed` | `Persistence::Stored`にする |
| `Unauthorized` | `Session`を捨て、`Keyring`の`Unlocked`でログインする |
| `Expired` | `Keyring::LOCKED`にして、ログインが必要と示す |
| `Stranger(user)` | 移すか、やめるかを選ばせる |
| `Store(error)` | `save`の失敗と同じく`store::failed`に渡す |

#### 契機

ログイン中に限り、次のときに同期を始める。送ってから30秒経たない応答待ちがあれば始めない。

| 契機 | 理由 |
|-|-|
| ログインが成功した | 初回の受け取り |
| `save`が成功した | 編集を送る |
| 応答が`Unsettled`だった | 続きを送受信する。間を置かない |
| ページが表示に戻った | 離れていた間の変更を受け取る |
| 終わるか失敗してから60秒後、表示中だけ | 他の端末の変更を受け取る。変更が無い往復の本文は、要求16バイト、応答19バイト |
| 再読み込みボタンを押した | `discard`の後に始める |
| 編集が終わり、`deferred`が立っている | 見送った同期をやり直す |
| storeを開き直した | 他のページが書いた内容から始める |

#### 編集中

予約のフォームなどのダイアログを開いている間、ドラッグの間、範囲を選んで予約を作っている間、探索者のシートの欄に入力してから離れるまでは、要求を送らず、届いた応答を捨てて`deferred`を立てる。

- フォームは全項目を書き戻す。開いている間に他の端末の変更を適用すると、送信したときに古い値で上書きし、`Conflict`にも残らない。
- 種別と状態の選択肢は並びの位置で送られるので、開いている間に`Tag`が増減すると別の値を指す。
- 捨てた応答は失われた応答と同じ扱いになり、次の同期で取り戻せる。

#### 応答

| 結果 | 処理 |
|-|-|
| 200 | `Replica::respond`に渡す。`Answer::changed`なら、`Notice`を受けたhandlerが場所の数、表、カード、選択肢を描き直す |
| 401 | `Keyring`の`Unlocked`でログインし直す。ログインの応答が失われたら、次の契機でまたログインする。ログインできた後の同期も401なら`Keyring::LOCKED`にして、ログインが必要と示す |
| それ以外、30秒応答が無い、本文を復号できない | `standing`を消し、次の契機を待つ。続けて再送しない |
| `FileStoreError` | `save`の失敗と同じく`store::failed`に渡す。60秒後の契機は作らない |

ログインの失敗も同じ規則で扱う。401は`Keyring::LOCKED`にして、ログインの表示を外し、メールアドレスかパスワードが違うと示す。それ以外は接続できないと示し、次の契機でログインし直す。

#### 表示

保存のチェックボックスは`Persistence`の3つの値を示す。

| 値 | 条件 | 表示 |
|-|-|-|
| `Unsaved` | 未保存の編集がある | 押せる |
| `Stored` | 端末に保存した。ログインしていない、同期の途中、失敗した、`Blocked`のいずれか | 押せない、印なし |
| `Synced` | 最後の応答が`Settled` | 押せない、印あり |

- `Blocked`になり、`Replica::blocked`の件数が前より増えたら、同期できない件数をtoastで示す。
- `Dispatch::Stranger`なら、`object::Dialog::Stranger`をログインと同じダイアログに出し、この端末のデータが別のアカウントのものであることを示し、選ばせる。

| 選択 | 処理 |
|-|-|
| このアカウントに移す | `Replica::reset`。端末のレコードはすべて今のアカウントに送られる |
| ログアウト、または閉じる | ログアウトする。端末のデータは変えない |

#### 競合の表示

ヘッダに競合の件数を示すボタンを置き、0件なら隠す。カードを持たない`Tag`、表示範囲の外の予約、`Investigator`の競合にも、同じ入口から着ける。対象のレコードを示すカードや選択肢にも、`conflict::mark`で同じ印を付ける。

- ボタンは、ログインやフォームと同じ1つの`dialog`に`Conflict`を1件開く。決定すると、ダイアログを開いたまま次の1件に替わり、残りが無ければ閉じる。
- `dl`の1行が1つの`Item`で、`dt`に項目名、`dd`に現在の値ともう一方の値の2択を出す。初めは現在の値を選んでおく。編集が削除に優先された`Conflict`では、行は`残す`と`削除する`の1つだけになる。
- 2択の`fieldset`はフォームの`dd`の中に置き、行はフォームと共用する。`object::conflict::Choice`は、2択を出す行でその`fieldset`の`hidden`と`disabled`を外し、使わない行を隠す。フォームの入力は、`Content::reveal`と`conceal`が`disabled`で切り替える。
- DOMは作れないので、行はHTMLに`Choice::COUNT`だけ用意しておく。項目がそれより多い`Conflict`は、決定すると残りの項目だけの`Conflict`になり、続けて示す。
- 項目名と値の文字列は、`Item`を網羅する`match`からアプリが返す。項目名は、画面に既にある同じものの名前を使う。項目を足すと、表示を書くまでコンパイルできない。
- 決定すると、選んだ項目を`Conflict::adopt`で採用し、`Conflict`を削除する。すべて現在の値なら今の値のままになる。閉じただけなら何も変えない。
- 開いている間に、示している名前か値が変わっていたら、決定しても何も採用せず、今の内容で開き直す。
- 決定は通常の編集と同じく未保存になり、`save`で確定し、再読み込みで取り消せる。
- 示すものが無い`Conflict`は数えない。`save`のとき、`standing`が`Settled`なら一緒に削除する。それ以外では、対象のレコードがまだ届いていないことがあるので消さない。

#### 検証

`sync::link::simulation`は、`Command::Fetch`を`Collection`に渡し、仮想の時刻で複数の端末を動かす。編集、フォームを開いたままの受信、往復の欠落と30秒を超える遅れ、サーバーの失敗、401、storeの開き直し、画面の非表示を流し、静止後に、どの端末の内容と表示も、項目ごとの最後の編集になることを検査する。

`handler::simulation`は、この端末を両アプリの実物のhandlerに置き換える。検査は1つで、アプリごとの操作と画面の読み取りだけを`Stage`で定義する。handlerが出した`Command`を`index.html`のidと初期の属性に当て、フォームの送信もその状態から作る。編集、削除、競合の解決、ログイン切れを加え、静止後に全端末のレコードが一致し、誰も置き換えていない値がレコードか`Conflict`に残ることと、途中のどの時点でも、カードや選択肢、競合の件数、保存とログインの表示がstoreと一致することを検査する。

決めていないこと。

- 対象のレコードが上限に近い大きさのとき、`Conflict`が`vault::PLAINTEXT_SIZE_MAX`を超えて同期できない場合の扱い。
- 送信済みの内容がサーバーに届き、応答が失われ、別の端末がその項目を祖先の値に戻した場合の扱い。サーバーの値が祖先と同じなので、届かなかった場合と区別できず、送信済みの値に戻る。区別するには、反映済みの変更の識別子をレコードに持たせる。
- サーバーが巻き戻り、端末が同期する前に、別の端末の書き込みで`head`がその端末の`since`を、レコードの`version`が`base`を超えた場合の扱い。巻き戻りを見分けられず、通常の競合として解くので、巻き戻りで失われた編集を手元の祖先とみなし、サーバーの値に置き換える。
- 端末側のtombstoneを消す時期。

# FileStore

`host.rs` の `FsStore`(`std::fs`、unix)を使う。`OpfsStore` との対応は次のとおり。

| app(OPFS) | server(std::fs) |
|-|-|
| `FileSystemSyncAccessHandle.read / write` | `FileExt::read_at / write_at` |
| `flush` | `File::sync_data` |
| `truncate` | `File::set_len` |
| `open(root_path, path)`(非同期、ルートは`host::serve`のローカル変数) | `open(path)`(同期、ルートは`host::set_root`が1度だけ入れる`ROOT`) |
| `DOMException` 名による分類 | `io::ErrorKind` による分類(`QuotaExceeded` は `StorageFull`) |

| Path | Content |
|-|-|
| `{SERVER_DATA_PATH}/account.{version}.{snap,log}` | `User` |
| `{SERVER_DATA_PATH}/session.{version}.{snap,log}` | セッション(ハッシュ、期限) |
| `{SERVER_DATA_PATH}/user/{Userのidentifier}/{store}.{version}.{snap,log}` | 同期レコード |

- `{store}`は32バイトまで(`STORE_NAME_LENGTH_MAX`)で、`user/{Userのidentifier}/{store}`が`file_store::NAME_LENGTH_MAX`(116)バイトに収まることを`handler.rs`がコンパイル時に確かめる。
- `{version}`は16進6桁(major、minor、patchの順)で、`file_store::FilePath`が組む。`handler.rs`の`open`が呼ぶ`FsStore::handles`は、majorとminorが`lib.rs::VERSION`と同じ版のファイルがあればその最大の版を開き、無ければ`VERSION`で作る(`Version::find`)。
- 変更を伴うリクエストの応答前に `save` する。`compact` は起動時と`SERVER_COMPACT_INTERVAL_SECONDS`ごと。
- 単一 writer なので、バックアップは `compact` 直後の snapshot を別ホストへ複製する。
- OPFSの`SyncAccessHandle`が持つ排他ロックに相当するものは置いていない。単一プロセスで、`Handler`が同じstoreを1度しか開かないことで単一writerを守る。
- `file_store.rs` の `cases`(故障注入の sweep、モデル walk、torn tail)を `MemoryStore` / `OpfsStore` / `FsStore` で回す。

## 並行モデル

- `std::net` のブロッキング I/O。`SERVER_CONNECTION_THREAD_COUNT` 本のスレッドが同じ `TcpListener` で `accept` し、接続ごとに読み取り`SERVER_READ_TIMEOUT_SECONDS`、書き込み`SERVER_WRITE_TIMEOUT_SECONDS`のタイムアウトで keep-alive を回す。
- 状態は`Mutex<Queue>`1つ。`Queue::process` は短い同期関数で、ロック保持中に I/O をしない(FileStore の `save` だけが例外で、これは設計上ロック内で行う)。
- `serve`を呼んだスレッドが`SERVER_MAINTAIN_INTERVAL_SECONDS`ごとに`Event::Maintain`を実行し、その都度、終了した接続スレッドの有無を確かめる。接続スレッドの終了(`accept`の失敗、debugビルドでのpanic)と`Mutex`のpoisonを検出すると`serve`が`Err`を返してプロセスが終了し、プロセス管理側が再起動する。releaseビルドは`panic = "abort"`なので、panicの時点でプロセスが終了する。poison後の接続には500を返す。
- maintainの失敗は`host::Command::Error`としてstderrに出す。
- 設定の誤りは終了コード2で終了する。プロセス管理側はこれを再起動しない(`RestartPreventExitStatus=2`)。
- 非同期化が必要になった時は `host.rs` だけを差し替える。