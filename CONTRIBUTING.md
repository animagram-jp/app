---
lang: ja
translations: none
---

# Rule

- Follow [ORG_CONTRIBUTING.md](./ORG_CONTRIBUTING.md)

If "ORG_CONTRIBUTING.md" does not exist in the repository root of your working environment, download it by executing the following.

```bash
curl -fsSL -H "Accept: application/vnd.github.raw+json" "https://api.github.com/repos/animagram-jp/.github/contents/.github/CONTRIBUTING.md?ref=main" -o "ORG_CONTRIBUTING.md"
```

- 現在、ホスト機器には1 byte = 1 octet = 8 bits、little endianの演算器を想定している。
- メモリ上で値が0...0を指すとき、それはNone(存在しない)ということを指さなければならない。ゼロ(0)がNone(存在しない)に矛盾しないならば、これは両立する。
- メモリ上の方向は、レジスターが読み出す時に動く方向(アドレス・桁の重み・添字が増える方向)を正とする。関数スコープ内で完結するデータを除き、定義は宣言順を正方向に揃える。bit fieldは宣言順にbit 0から上位へ置く。
- データは`[u8]`として定義し、比較は幅を固定したbit rangeをuN(Nは8の倍数に限らない)のscalarとして解釈して行う。タプル・配列・derive(Ord)の辞書順(先頭が最上位)で比較しない。
- 整数演算のオーバーフローは、全profileで`overflow-checks = true`としてpanicで検出する。素の算術演算子は、オーバーフローしないことを不変条件として表す。
- オーバーフローしうる演算は、剰余算が仕様のものは`wrapping_*`、外部入力に依存し失敗を返すものは`checked_*`、境界値で止めるものは`saturating_*`から選択する。
- hrefの値は、相対パスは"./"または"../"、絶対パスは"/"で必ず始める。原則、相対パスに統一する。
- HTMLは各アプリごとにindex.html 1ファイル完結とする。
- FOUC防止のためHTMLのbodyにhidden属性を付与しておくのが望ましい。
- HTML中のテキストは言語に左右されず、一切変化しない要素のみ静的に書く。
- 連番のタグ要素は、必ず有限に定めた同時出現最大要素数で静的に記述し、hiddenやdisabledを付与する。
- divは原則使用せず、セマンティックタグを使用する。
- HTMLの記述順と、レンダリング時のデフォルトの配置・挙動の方向は一致しなければならない。
- 将来的な集合内の列操作向けSoAレイアウトに必要な並びとストライド設計は、bit.rsの外で行う。
- DOMなどWebAPIsの操作は`distribution/{host.js, worker.js}`だけで行う。既存の`Vec<Command>`で実現可能な操作やヘルパー関数を追加しない。
- 遅延や非同期の処理は、`Command.IDENTIFIER.JS_FN`で依頼し、`request`番号付きの`Event.IDENTIFIER.FN`で戻す。Handlerで`setTimeout`やリスナーを持たない。
- プラットフォーム・featureによる差は、同名の関数を `#[cfg]` で並べる。関数内部でinline分岐しない。

## Naming

- プロジェクト内で定義する全ての語彙は、英語(または対応する言語)の語義語源に適うかを適切さの基準とし、コンピューターサイエンスなど、より狭い文脈の含意より優先する。プロジェクトを構成する語彙集合は、プロジェクトのどの段階でも常に最適な構成への構造的修正を検討・実行し続ける。[Schema.md](./reference/Schema.md)を参照。
- 変数には、略語を用いない。但し、関数定義内、matchやiterator処理, コンビネーターに渡すクロージャでは、最初の小文字一文字で表してよい。プロトコル・規格が定める略称(IP, MAC, TCP, TTL, DNS, DER, APDU, SW1 など)は固有名として扱い、略語の禁止に含めない。

# Links

- [Debug link with eruda (dev tools)](https://app.animagram.jp/?eruda)

# Commands

## Setup

```bash
rustup toolchain install
rustup toolchain install nightly --profile minimal --component rustfmt
cargo install wasm-bindgen-cli --version "$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p')" --locked
npm ci --prefix reference --ignore-scripts
```

## Format

```bash
cargo +nightly fmt
```

## Check

```bash
cargo +nightly fmt --check
cargo clippy --locked --all-targets --all-features
cargo clippy --locked --all-features --test host
RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Ctarget-feature=+atomics,+bulk-memory" cargo clippy --locked --lib --all-features --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort
```

## Test

```bash
cargo test --doc --locked --all-features # docTest
cargo test --lib --locked # unit test
cargo test --lib --locked --features calendar # calendar feature
cargo test --lib --locked --no-default-features --features coc7th # unit test (no file_store feature)
cargo test --lib --locked --features server # server feature (sync, meet, account, session, http, event, queue, handler, host)
cargo build --locked --features server --bin server
```

## Browser test

- [Mozilla: Firefox](https://support.mozilla.org/en/kb/install-firefox-linux)
- [Mozilla: geckodriver](https://github.com/mozilla/geckodriver/releases)

```bash
geckodriver --port 8000 &
RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Ctarget-feature=+atomics,+bulk-memory -Clink-arg=--import-memory -Clink-arg=--shared-memory -Clink-arg=--max-memory=134217728 -Clink-arg=--export=__wasm_init_tls -Clink-arg=--export=__tls_size -Clink-arg=--export=__tls_align -Clink-arg=--export=__tls_base" GECKODRIVER_REMOTE=http://127.0.0.1:8000 WASM_BINDGEN_TEST_TIMEOUT=60 cargo test --locked --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort --lib --tests
GECKODRIVER_REMOTE=http://127.0.0.1:8000 cargo test --locked --test host # host.js on a page (tests/host.rs)
pkill -f "geckodriver --port 8000"
```

## Run server

```bash
set -a; . ./.env; . ./.secrets; set +a
cargo run --features server --bin server
```

| 環境変数 | 内容 |
|-|-|
| `SERVER_ADDRESS` | bindアドレス。`127.0.0.1:2001`など |
| `SERVER_ALLOWLIST_PATH` | 有効化を許可するemailの一覧(1行1件)のパス |
| `SERVER_COMPACT_INTERVAL_SECONDS` | storeを`compact`する間隔(秒) |
| `SERVER_CONNECTION_THREAD_COUNT` | 接続スレッド数 |
| `SERVER_DATA_PATH` | データディレクトリのパス。[Server.md](./reference/Server.md)のパス表 |
| `SERVER_HTTP_HEADER_COUNT_MAX` | ヘッダ数の上限。超過は431 |
| `SERVER_HTTP_HEADER_SIZE_MAX` | ヘッダ部の上限(bytes)。超過は431 |
| `SERVER_MAINTAIN_INTERVAL_SECONDS` | `Event::Maintain`の間隔(秒) |
| `SERVER_MEET_LIFETIME_SECONDS` | シグナルの寿命(秒) |
| `SERVER_MEET_PRESENCE_SECONDS` | 最後の`/v1/meet/poll`からオンラインとみなす時間(秒) |
| `SERVER_MEET_QUEUE_MAX` | `target`ごとの待ち行列の上限 |
| `SERVER_PEPPER_PATH` | pepperファイルのパス。32 bytes以上、全0不可 |
| `SERVER_READ_SIZE` | 1回の`read`で読む量(bytes) |
| `SERVER_READ_TIMEOUT_SECONDS` | 接続ごとの読み取りタイムアウト(秒) |
| `SERVER_SESSION_COOKIE_NAME` | セッションCookieの名前。RFC 6265のtoken |
| `SERVER_SESSION_COOKIE_PATH` | セッションCookieの`Path`。`/`始まり、制御文字と`;`不可 |
| `SERVER_SESSION_INACTIVITY_SECONDS` | 最終アクセスからのセッション期限(秒) |
| `SERVER_SESSION_LIFETIME_SECONDS` | 作成からのセッション期限(秒)。Cookieの`Max-Age` |
| `SERVER_WRITE_TIMEOUT_SECONDS` | 接続ごとの書き込みタイムアウト(秒) |

- すべて必須。空文字は未設定として扱う。数値は0不可。
- systemdでは、`ExecStart`で`SERVER_PEPPER_PATH=%d/pepper`を渡す。
- 開発環境では`.secrets`に`SERVER_PEPPER_PATH=`を定義。
- `allowlist` は起動時に 1 度だけ読む。追加後は再起動。

## Build WebAssembly

This project compiles to wasm32-unknown-unknown for the browser host.
The app runs in a window agent or a dedicated worker agent.

With feature `file_store`, `createSyncAccessHandle` is provided only to a dedicated worker agent, so the app runs in a dedicated worker agent and shares its memory with the window agent, which requires `+atomics` and shared memory.
An app without `file_store` runs in the window agent.
Its store is `MemoryStore`, which is not persisted.
`calendar` enables `file_store`.
Either `calendar` or `coc7th` (default on) is required. Both enable `vault`, `sync` and `meet`. `vault` enables `credential` and `sync`.
`sync` is the sync wire and `meet` is the signaling wire. `server` enables `sync`, `meet` and `credential`, builds the `server` binary, and is compiled out on wasm32. See [Server.md](./reference/Server.md).

当プロジェクトでは、wasm32-unknown-unknownコンパイルをブラウザホスト環境向けに利用している。
アプリは、window agentまたはdedicated worker agentで動作する。

feature `file_store`有効時、`createSyncAccessHandle`はdedicated worker agentにのみ提供されるため、アプリはdedicated worker agentで動作し、window agentとメモリを共有する。これには`+atomics`とshared memoryを要する。
`file_store`を持たないアプリはwindow agentで動作し、ストアは永続化されない`MemoryStore`となる。
`calendar`は`file_store`を有効にする。
`calendar`または`coc7th`(既定で有効)のいずれかが必須である。どちらも`vault`、`sync`、`meet`を有効にし、`vault`は`credential`と`sync`を有効にする。
`sync`は同期のワイヤ、`meet`はシグナリングのワイヤである。`server`は`sync`、`meet`、`credential`を有効にして`server`バイナリをビルドし、wasm32ではコンパイルされない。[Server.md](./reference/Server.md)を参照。

| feature `file_store` | Memory | Agent |
|-|-|-|
| on  | WebAssembly.Memory(shared=true)  | dedicated worker agent |
| off | WebAssembly.Memory(shared=false) | window agent |

```bash
# file_store on
RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Ctarget-feature=+atomics,+bulk-memory -Clink-arg=--import-memory -Clink-arg=--shared-memory -Clink-arg=--max-memory=134217728 -Clink-arg=--export=__wasm_init_tls -Clink-arg=--export=__tls_size -Clink-arg=--export=__tls_align -Clink-arg=--export=__tls_base" cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort
wasm-bindgen --target web --remove-name-section --out-dir distribution/coc7th/app --out-name app target/wasm32-unknown-unknown/release/app.wasm

# file_store off
cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown --no-default-features --features coc7th
wasm-bindgen --target web --remove-name-section --out-dir distribution/coc7th/app --out-name app target/wasm32-unknown-unknown/release/app.wasm

# app + calendar + deploy output (output dir: target/cloudflare)
npm ci --prefix reference --ignore-scripts
sh reference/build.sh
```

# Wire format

appとserverは`lib.rs::{Input::decode, Output::encode}`を共有し、HTTP本文(`application/octet-stream`)、hostへのフレーム、同期レコードの暗号化前の本体はすべてこの規約を守る。
以下、全てlittle endian。

`Input<'a, E = u8>`の`E`は入力の要素である。JSONの取り込みは、数値の並び(`[serde_json::Value]`)を同じ`Input::decode`に渡す。整数は型の範囲に入らない数値を`None`にするので、取り込み側で範囲を検査しない。

| 型 | 表現 |
|-|-|
| 整数(`u8`~`u128`,`i8`,`i16`,`i32`,`f32`,`f64`) | - |
| 列挙(`wire_enum!`) | `u8, u16` |
| 固定長`[u8; N]` | - |
| `str, [u8]` | `[bytes: u16][u8; bytes]` |
| `[T; count]` | `[count: u16][T; count]` |
| `Option<T>` | `[0: u8]`または`[1: u8][T]` |
| `(A, B, C)` | `[A][B][C]` |
| `lib.rs::Error` | `[depth: u8][identifier: u16; depth][detail: str]` |
| `host::Command::Error` | `[Command.IDENTIFIER.ERROR: u8][lib.rs::Error]` |

## Error

最上位(`lib.rs::Error::*`)の`identifier`はfeatureに依らず、プロジェクト全体で一意固定である。下表に示す。

| Identifier | Module | Feature | Variant |
|-|-|-|-|
| 1 | Frame | - | 1 Decode |
| 2 | Arena | - | 1 CommandOverflow |
| 3 | Panic | - | 1 |
| 4 | FileStore | - | 1 InvalidState, 2 QuotaExceeded, 3 Unsupported, 4 InvalidName, 5 Unknown, 6 NotFound, 7 NoModificationAllowed |
| 5 | Credential | credential | 1 Email, 2 Password, 3 Parameters, 4 Ceremony, 5 Output |
| 6 | Vault | vault | 1 Random, 2 Length, 3 Integrity, 4 Generation |
| 7 | Http | server | 1 RequestLine, 4 Version, 5 Header, 6 HeaderTooLarge, 7 BodyTooLarge, 8 ContentLength, 9 TransferEncoding |
| 8 | Session | server | 1 Random, 2 Frame, 3 Store, 4 Record |
| 9 | Account | server | 1 Email, 2 Protocol, 3 WrappedRoot, 4 NotAllowed, 5 AlreadyRegistered, 6 Unauthorized, 7 Record, 8 Store, 9 Identity, 10 Full |
| 10 | Meet | meet | 2 Payload, 3 SelfAddressed, 4 Full |
| 11 | Sync | sync | 2 Store, 3 Record, 4 Ciphertext, 5 Random |

# Source files

空欄は、同上を意味する。`-`は、該当が無いことを意味する。
Pathは`src/`を起点とする。Dependencyは、`lib.rs`直下の項目と、テストだけが使うものを除く。

| Path | Module | Item | Dependency | Content |
|-|-|-|-|-|
| lib.rs | - | `WireError, wire_error!, FrameError` | - | エラーのwire format。[Error](#error) |
| | | `Error` | `crate::{arena, credential, file_store, server::{account, http, meet, session, sync}, vault}` | 各モジュールのエラーを束ねる最上位の型。 |
| | | `Input::{decode, from_bytes}, Output::{encode, to_bytes}, scalar!, json_integer!, wire_enum!, parse, stringify` | - | [Wire format](#wire-format) |
| | | `Decimal` | - | 小数の10進表記の`Input`と`Output`。出力は小数点以下3桁まで。 |
| | | `enumerate!` | `crate::bit` | `LIST`を持ち、`Bits`と`Zero`を実装するenumを定義する。 |
| | | `Version::find, VERSION, Language, En, ColorScheme` | - | アプリの版、言語、配色。`Version::find`は、渡された版のうちmajorとminorが同じ版の最大のものを返す。 |
| | | `ALLOCATOR, panic` | `crate::{arena, host}` | wasm32だけ。`panic`は`Error::Panic`と`Command::Reload`を書き出す。 |
| bit.rs | `bit` | `Unit::{Bit, Byte, boundary, valid}, bits, fill, read, write, read_bytes, write_bytes` | - | `Field`の実装と、`field!` / `composite!`の展開が使う部品。 |
| | | `Bits, Field, Composite, Zero, field!, composite!, bytes` | - | Building types with fixed memory layouts. |
| time.rs | `time` | `Stamp, Centisecond, Second, Minute, Hour, Day, Month, Year, IsUtc, Zone, pack, unpack, from_unix_timestamp_in_ms` | `crate::bit` | タイムゾーンとセンチ秒に対応したu64の時刻。 |
| | | `Length, Unit, YEARS, add, sub, shift, diff, days_in_month` | - | カレンダー加減算。 |
| | | `Youbi, youbi, Format, display` | - | 曜日と、言語別の表示。 |
| | | `Range, Recurrence` | `crate::bit` | 期間と、その繰り返し。 |
| file_store.rs | `file_store` | `FileStore, FilePath::{new, join, split, versions}, PATH_LENGTH_MAX, NAME_LENGTH_MAX, Identifier::file, File, Index, FileStoreError, Opened` | - | [FileStore.md](./reference/FileStore.md). `FilePath`は検査済みの名前、版、`File`からなる1ファイルのパスで、`Output`は`/`区切りで書き、`Input`はそれを読む。 |
| | | `MemoryStore::handles, MemoryRoot::{open, list}, MemoryFile` | - | 永続化されない実装。`MemoryRoot`は`FilePath::join('.')`をキーにファイルを持つ。 |
| arena.rs | `arena` | `Ring, Arena::{write_ring, read_ring, notify, wait}, ARENA` | `crate::host` | JavaScriptとappが共有するメモリのレイアウトと、event / commandのリングバッファ。`notify`と`wait`は、`target_arch = "wasm32"`かつ`target_feature = "atomics"`の時だけコンパイルされる([Build WebAssembly](#build-webassembly)の`file_store`がonのビルド)。`wait`を呼べるのはdedicated worker agentだけ。 |
| | | `arena_offset, initialize` | - | JavaScriptに公開する関数。 |
| | | `ArenaError, PanicError` | - | - |
| host.rs | `host` | `Command, FETCH_SIZE_MAX, RESPONSE_SIZE_MAX` | `crate::{event, host::dom}` | `RESPONSE_SIZE_MAX`と`FETCH_SIZE_MAX`は、本文が`BODY_SIZE_MAX`の`Response`と`Fetch`のフレームの大きさで、`Ring::EVENT`と`Ring::COMMAND`の`frame_max`になる。`ReadFile`は`offset`(ファイル先頭からのバイト数)から1フレームに収まる分を読み、`File`の`Part`(ファイル全体の`size`と読んだ`bytes`)を返す。読めなければ`Unreadable`を返す。 |
| | | `Event::decode, ElementEvent, Flags` | `crate::{bit, event, host::dom}` | ホストからのフレームの復号。識別子はhost.jsの`Event.IDENTIFIER`と一致する。 |
| | | `Attribute, ClassName, FnName, Keyword, StyleProperty, StyleValue, Unit, EventType, KeyName, PointerButton, FullscreenEvent, VisibilityState, Method, parse_url_search_params` | - | DOMとfetchの語彙。番号はhost.jsの表と一致する。 |
| | | `ConnectionCommand, Description, Candidate, SdpType, ConnectionState` | - | 接続の語彙。[Meet.md](./reference/Meet.md) |
| | | `now_in_ms, QUEUE, RUNNING, process_event, flush, emit, report_error` | `crate::{arena, queue}` | wasm側のhost。`process_event`は1フレームを`Queue::process`に渡し、commandsを`flush`する。 |
| | | `serve, Timer, REOPEN_INTERVAL_IN_MS, REOPEN_ATTEMPTS` | `crate::{arena, event, file_store, queue}` | `target_arch = "wasm32"`かつ`target_feature = "atomics"`の時コンパイルされる。`serve`(async)はルートをローカル変数に持ち、`handles`で開いた結果を`Queue::start`に渡してからイベントループに入る。処理待ちの開き直しがあれば同じルートで`handles`をawaitして、結果を`Queue::opened`に渡す。ロック競合(`NoModificationAllowed`)は`REOPEN_INTERVAL_IN_MS`間隔で`REOPEN_ATTEMPTS`回まで、イベント待ちのタイムアウトとして開き直す。`PageHide`で抜けると、`QUEUE`をそのworkerで破棄する(`Queue`はそのインスタンスのJS handleを持つため)。`Timer`は、`Command::SetTimeout`をcommandsから抜いて取り込み、イベント待ちのタイムアウトとして期限を迎えたものを`Event::Timeout`にする。 |
| | | `OpfsStore` | `crate::file_store` | feature `file_store`かつ`target_arch = "wasm32"`. 非公開の`opfs_store`モジュールにあり、`host`が再公開する。`FileStore`のOPFSの実装。ルートを受け取る関数(`root_path`、`open`、`list`、`OpfsStore::handles`)は非公開で、`open`と`list`は`FilePath::join('.')`をOPFSのルート直下のファイル名にする。 |
| | | `start, Store` | `crate::{event, file_store, queue}` | `Store`は保存に使う実装で、feature `file_store`が有効な`wasm32`でテストでないとき`OpfsStore`、それ以外は`MemoryStore`。`start`はwindow agentの入口(async)で、`Queue::IDENTIFIER`のstoreを開いて`Queue::start`に渡す。非公開の`handles`(`OpfsStore`では`opfs_store::handles`)は、渡されたルートが空なら取って入れ(`OpfsStore`では`root_path`、`MemoryStore`では新しい`MemoryRoot`)、`OpfsStore::handles`か`MemoryStore::handles`を呼ぶ。取れたルートは入れ替えない。 |
| | `host::dom` | `Id, Segment, Tag` | - | DOM idの構造。 |
| | `host::js` | `SOURCE, array, member, object, function, identifiers, namespace, references, methods, literals, address, command, event` | - | テストとdoctestだけが使う。host.jsとarena.jsのソースから語彙と識別子を読み、Rust側の定義と照合する。doctestは`cfg(test)`の無いライブラリをリンクするため、wasm32以外では常にコンパイルされる。 |
| event.rs | `event` | `Event, Response, FileEvent, ConnectionEvent, WindowEvent, VisualViewportEvent, BODY_SIZE_MAX, STATUS_*` | `crate::{event::gesture, file_store, host}` | appが受け取るeventの型。`BODY_SIZE_MAX`は`Fetch`と`Response`の本文の上限で、bytesの長さがu16であることから決まる。 |
| | | `Keyring, Session, Unlocked, Login, *_REQUEST` | `crate::{credential, host, vault}` | feature `vault`. 端末側のログイン状態、ログインの結果、認証のリクエスト番号。 |
| | `event::file` | `Read, Progress` | `crate::{event, host::{self, dom}}` | `Read`は`ReadFile`を出し、`FileEvent::Part`を`size`に達するまで連結する。`start`のたびに`request`を進め、進行中の`request`でない`File`は読み飛ばす。結果は`Progress`。 |
| | `event::store` | `Persistence, open, opened, lost, failed, retryable, startup` | `crate::{event, file_store, host}` | ストアの開閉と失効。 |
| | | `tenancy, occupancy, vacancy` | `crate::{file_store, host}` | ページ間のstoreの占有。 |
| | | `ids, list` | `crate::{file_store, object}` | `FileStore`上のレコードの走査。 |
| | `event::gesture` | `Pointer, Gesture, Thresholds, Device, detect_device` | `crate::host` | [Gesture.md](./reference/Gesture.md) |
| object.rs | `object` | `Identifier, Created, Modified, Head::{stamp, touch}, Body::{Kind, KIND}, Record<B>::{head, body, decode}, ObjectError, new_identifier, identify` | `crate::{bit, time}` | [Object.md](./reference/Object.md). `Record`の`Output`は、`[kind: u8][Head][B]`を[Wire format](#wire-format)で並べる。`identify`は、レコードのバイト列から`identifier`を読む。 |
| | | `merge, select, Merge::{Item, CONFLICT, merge}, Merged, Side, Conflict::{differences, adopt}, Merger, Kinds::{rule, find_rule, check, merge, list_conflicts, list_settled, find_name, list_choices, resolve}, Rule` | `crate::{file_store, object::conflict, sync}` | レコードのマージと、アプリの種別ごとの検査、マージ、競合の表示と解決。[Server.md](./reference/Server.md) |
| | | `List, Toast, ToastPart` | `crate::{bit, host::{self, dom}}` | 連番の要素の表示と、トースト。 |
| | | `Preservation, Appearance, Language` | `crate::{event::store, host::{self, dom}}` | ヘッダーの保存状態、配色、言語。 |
| | | `Dialog, Content, Authentication, Submit, Cancel, Form` | `crate::{host::{self, dom}, object::conflict}` | 1つの`dialog`に出す、認証フォーム、アプリのフォーム(`Content`)、競合、別のアカウントの確認。`dialog`の中の位置番号は両アプリで同じなので、引数に取らない。 |
| object/conflict.rs | `object::conflict` | `Describe, Choice::{reveal, conceal, decode}, display, mark, explain` | `crate::{file_store, host, object}` | [Server.md](./reference/Server.md). `Conflict`を画面に示し、選んだ値を採用する処理と、値を選ぶ2択の行。 |
| credential.rs | `credential` | `normalize, salt, stretch, extract, authentication_key, wrap_key` | - | feature `credential`. 認証プロトコル。serverと共有する。emailの正規化、`salt` / `extract`(PRF出力) / `authentication_key` / `wrap_key`のHKDF導出、`stretch`(Argon2id、feature `vault`)。 |
| | | `verifier, verify, digest, to_hexadecimal, from_hexadecimal, CredentialError` | - | `verifier` / `verify`はHMACと定数時間比較。 |
| vault.rs | `vault` | `Root, generate_root, wrap_root, unwrap_root, store_key, VaultError` | `crate::credential` | feature `vault`. `Root`(`generation`と`root_key`)の生成と`wrap_key`による包み込み、store名ごとの`store_key`。 |
| | | `encrypt_record, decrypt_record, read_generation, PLAINTEXT_SIZE_MAX` | `crate::{credential, server::sync}` | レコードのAEAD(XChaCha20-Poly1305、先頭に`generation`を置き、`generation`と`identifier`をAADに束ねる)。 |
| sync.rs | `sync` | `Replica::{request, respond, reset, user, blocked}, Request, Dispatch, Answer, Standing, is_state` | `crate::{bit, file_store, object, server::sync}` | [Server.md](./reference/Server.md). feature `sync`. `FileStore`上の端末側の同期。`is_state`は、同期の状態のレコードを見分ける。 |
| | | `Codec, Cipher` | `crate::{credential, vault}` | `Replica`に暗号を渡すtraitと、feature `vault`のその実装。 |
| sync/link.rs | `sync::link` | `Link::{start, resume, deferred, await_login, reset, stop, process_attached, process_visibility, process_timeout, process_response}, Context, Notice` | `crate::{event, file_store, host, object, sync}` | `Replica`とhostの間で、送る時機と応答の対応付けを持つ。 |
| handler.rs | `handler` | `State, Layout, Notice` | `crate::{event::{self, file, store}, file_store, host, object, sync}` | [Server.md](./reference/Server.md). feature `vault`. `State`は、store、`Link`、`Keyring`、ダイアログ、トースト、保存の表示を持つ、両アプリのhandlerに共通の状態。storeが無い間は、保存のチェックボックス、import入力、再読み込みボタンを不活性にする。`Layout`は、アプリの`Page`が、両アプリに共通のヘッダーの要素のidを答えるtrait。 |
| | | `Handler` | `crate::{event::{self, gesture}, file_store, host, object}` | アプリのtrait。`Store`、`Kind`、`Page`、`Entry`の型と、`State`を返す`state`を持つ。`const IDENTIFIER`は、hostが開くstoreの`Identifier`。`Handler::set`は、レコードを`FileStore`に`set`する既定の実装で、`identifier`が同じレコードをidと`Created`を保って上書きし、無ければ新規に作る。本文が同じなら書かず、渡したレコードの`Head`を保存済みのものに揃える。`process_*`の既定の実装は`State`へ渡し、`resume`が`redraw`をまとめて呼ぶ。 |
| handler/simulation.rs | `handler::simulation` | `Stage, Device, World` | `crate::{event, file_store, handler, host, object, server::sync}` | テストだけでコンパイルされる。両アプリのhandlerを`index.html`の属性の上で動かす、共通の検査。 |
| meet.rs | `meet` | `Meet::{start, offer, discard, send, is_open, process_timeout, process_response, process_connection}, Notice, SendError` | `crate::{event, host, server::meet}` | [Meet.md](./reference/Meet.md). feature `meet`. 端末側の接続管理。 |
| | | `Signal, Payload, decode` | `crate::{host, server::meet}` | signalの符号化と復号。 |
| | | `split, Assembly, AssemblyError` | - | メッセージの分割と連結。 |
| queue.rs | `queue` | `Queue::{IDENTIFIER, start, process, run, opened, take_commands}` | `crate::{calendar::handler, coc7th::handler, event::{self, gesture, store}, file_store, host}` | eventsとcommandsの2つのキューを持ち、`Handler::process_*`へevents消費を移譲ループする。保存するアプリに共通の`StoreLost`(ストアの失効)は、ここで`host::serve`への「開き直したい」要求(`reopen`)に変える。開き直しがほかのページの占有(`NoModificationAllowed`)で終わった時は、`Command::Vacancy`を出し、`Event::Vacancy`が届いてページが`visible`の時に同じ要求へ戻す。`start`はhostが開いた結果を`Handler::ready`に渡し、最初の描画のcommandsを積んだ`Queue`を`host::QUEUE`に置き、書き出しはhostに任せる。時刻はhostが読み、`Queue::{process, run, opened}`に渡す。 |
| coc7th.rs | `coc7th` | `Kind, Dice` | `crate::{coc7th::investigator, object}` | feature `coc7th`. CoC7thアプリ。 |
| | `coc7th::dice` | `display, roll, percent_roll` | `crate::coc7th` | ダイスの表示とロール。 |
| coc7th/investigator.rs | `coc7th::investigator` | `Investigator::{draw, draw_label, draw_option, write}, SkillValue, Specialty, Specialization, Row, Memo` | `crate::{bit, coc7th, host::{self, dom}, object}` | `Investigator`は`object::Body`と`object::Merge`を実装し、能力値の3つの数値、`SkillValue`(技能ポイントの保存用のbit配置)、`Specialty` / `Specialization`(専門分野と自由記入の技能)、`Row`(武器、装甲、所持品の表の1行)、`Memo`を本体に持つ。`write`は、シートの入力欄のDOM idと値を受け取って対応するフィールドに書き、能力値と年齢から導く値を求め直す。欄が無いか値を読めなければ`None`を返す。pageとは互いを参照せず、handlerがpageの位置番号を渡す。DOM idの確定に必要な位置番号は、`object.rs`のオブジェクトと同じくconstジェネリクスで受け取る。 |
| | | `Section, Profile, Occupation, Characteristic, SecondaryAttribute, Skill, Backstory, ArtAndCraft, Fighting, Firearms, Pilot, Survival, Science, Possession, WealthField, Label` | `crate::{coc7th::dice, host::{self, dom}, object, time}` | 言語別の`display`とDOM idの`number` / `dom`を定義するenum。シート内の見出しは`Label`。シートに値を出すenumは、要求に必要な保存データを数値と参照の組で返す`project`(`SkillValue`は返さない)と、それを呼んで`Command`を返す`draw`を定義し、`Investigator::{draw, draw_label, draw_option}`がそれらを束ねる。 |
| | | `HitPoints, MagicPoints, Luck, Sanity, Build, DamageBonus, MoveRate, OccupationSkillPoints, InterestSkillPoints` | `crate::coc7th::{self, dice}` | 能力値から導く値と、`Luck`のロール。 |
| | | `Weapon, Armor, Wealth, StandardOfLiving` | `crate::coc7th` | 装備と財産の語彙。 |
| coc7th/import.rs | `coc7th::import` | `import, Imported, ImportError` | `crate::{bit, coc7th::investigator, object}` | JSONから`Record<Investigator>`を組む。読めない項目は`Imported::skipped`に入れる。 |
| coc7th/page.rs | `coc7th::page` | `Page::{to_dom, from_dom, draw_label}, Header, Dialog, MainSection, Label, INVESTIGATOR_OPTIONS` | `crate::{coc7th, host::{self, dom}, object}` | `Header`, `Dialog`, `MainSection`の位置番号、シート外の見出しの`Label`、`dom::Id`と対応する`Page`。 |
| coc7th/roll.rs | `coc7th::roll` | `Roll, SuccessLevel, Difficulty, roll_skill, roll_combined` | `crate::coc7th::dice` | ロール種別と成功度。 |
| | | `BoutOfMadness, MadnessRealTime, MadnessSummary, PhobiaAndMania, Phobia, Mania, FailedCasting, FailedCastingMinor, FailedCastingMajor, FailureOrSuccess, SaneOrInsane, DevelopedOrUndeveloped` | - | ロールの結果の語彙と表。 |
| coc7th/handler.rs | `coc7th::handler` | `Handler, STORE_IDENTIFIER` | `crate::{bit, coc7th::{self, import, investigator, page}, event, file_store, handler, host, object}` | DOMを操作する、ドメイン固有のステートを持つ`Handler`定義。`Record<Investigator>`のフィールドとhostの`dom::Id`を相互にバルクマッピングして、DOMと内部データを相互変換する。importしたシートと、入力欄で確定した値は、`Handler::set`で`FileStore`に`set`する。値を確定したときは、前後の描画を比べて違う`Command`だけを出す。表示中のシートは、storeが変わるたびに読み直す。 |
| calendar.rs | `calendar` | `Kind, Entry` | `crate::{calendar::appointment, object}` | feature `calendar`. カレンダーアプリ。FileStoreの要素のidは`issue_id`で採番する。このidは他のレコードに書かず、参照は場所・状態・種別を`identifier`で持つ(JSONでは場所を`dcterms:spatial`の`spatial`、状態を`status`、種別を`type`の配列)。削除は参照元を書き換えず、参照先が無いことを「削除済み」として読む側が扱う。 |
| | | `tags` | `crate::{calendar::appointment, event::store, file_store, object}` | `position`の昇順。0はNoneとして末尾。同値は保存順。 |
| | | `parse_time, parse_date, YEAR_DAY, MONTH_DAY, HOUR_MINUTE` | `crate::{bit, time}` | 時刻と日付の読み取りと、表示範囲。 |
| calendar/grid.rs | `calendar::grid` | `Grid, Axis, Day, Month, Cell, Clock, CLOCK, AXES` | `crate::time` | 座標。 |
| | | `span, lanes, lane_box, draw_box` | `crate::{host::{self, dom}, time}` | レーンと、箱の描画。 |
| calendar/appointment.rs | `calendar::appointment` | `Tag, Parent, Spatial, Cell, Appointment` | `crate::{bit, calendar::{self, grid}, host::{self, dom}, object, time}` | `Tag`と`Appointment`は`object::Body`と`object::Merge`を実装する。`Parent`は`Tag`の種別、`Cell`は`Appointment`が持つ`day`と`Spatial`の組。`Tag::project`が`identifier`と`title`を、`Appointment::project`が`Parent`ごとの参照を返し、`Appointment::derive`が参照を`Tag`の並びの位置に直す。`draw_card` / `draw_form`などはそれを呼んで`Command`を返し、`shift` / `move_to` / `resize`は変更後の値を返し、`edit`は自身を書き換える。pageとは互いを参照せず、handlerがpageの位置番号を渡す。DOM idの確定に必要な位置番号は、`object.rs`のオブジェクトと同じくconstジェネリクスで受け取る。 |
| | | `Field, CardPart` | `crate::host::{self, dom}` | フォームとカードの構成要素。 |
| calendar/import.rs | `calendar::import` | `import, export, Imported, ImportError` | `crate::{calendar::{self, appointment}, event::store, file_store, object, time}` | `import`はJSONから`Record<Tag>`と`Record<Appointment>`を組み、`export`は`FileStore`からJSONを組む。 |
| calendar/page.rs | `calendar::page` | `Page::{to_dom, from_dom}, Header, Dialog, StepButton, SurfaceList` | `crate::{calendar::grid, host::dom, object}` | 位置番号と、`dom::Id`と対応する`Page`。 |
| calendar/handler.rs | `calendar::handler` | `Handler, Band, BandKind, STORE_IDENTIFIER` | `crate::{bit, calendar::{self, appointment, grid, import, page}, event::{self, gesture, store}, file_store, handler, host, object, time}` | `Calendar`のような集約を持たず、`event::store::{ids, list}`と`calendar::tags`で`FileStore`を走査して読み書きする。編集も削除もモーダルではメモリ操作で、save / discardの判断は`Handler`が行う。`Handler::set_imported`は、importしたレコードを`Handler::set`で`FileStore`に`set`する。配列(`locations`、`statuses`、`types`、`appointments`)と`identifier`が同じレコードを上書きし、無ければ新規に作る。JSONに無いレコードは残す。同じ`identifier`が別の配列の種別で保存されていれば、何も`set`せずに全体を拒否する。 |
| server.rs | `server` | `Principal, Action, Resource, authorize` | - | [Server.md](./reference/Server.md). feature `server`. 認可。 |
| | | `Handles` | `crate::file_store` | feature `server`. 名前と版からstoreの`Handle`の組を得る関数の型。`Handler`が持つ。 |
| server/meet.rs | `server::meet` | `Kind, Signal, encode, POLL_SIZE_MAX, MeetError` | `crate::event` | [Meet.md](./reference/Meet.md). feature `meet`. P2Pシグナリングのワイヤ(`Kind` / `Signal`とpollのencode)。 |
| | | `Board::{post, poll, is_online, sweep}` | - | feature `server`. `target`ごとの待ち行列、寿命、在席。 |
| server/sync.rs | `server::sync` | `Record, Entry, Flags, Status, Outcome, encode_pull, encode_push, decode_pull, decode_push, *_SIZE_MAX, SyncError` | `crate::{bit, event, file_store, object}` | feature `sync`. 同期レコードのワイヤ。 |
| | | `Collection<S>::{pull, push}` | `crate::{file_store, object}` | feature `server`. `identifier`と`version`の索引、`epoch`、`pull`の分割、`push`の版照合。 |
| server/http.rs | `server::http` | `frame, Frame, Message, Method, Response, HttpError` | - | feature `server`. HTTP/1.1の厳格な部分集合。`frame`がバッファから1リクエストの長さとkeep-aliveを区切る(不完全なら`None`、上限超過と区切れないものは`HttpError`)。`Message`の`Input`(メソッド、パス、ヘッダ、本文)と`Response`の`Output`。 |
| server/event.rs | `server::event` | `Event, Credential, Request, BODY_SIZE_MAX` | `crate::{bit, credential, event, server::{http, meet, session}}` | feature `server`. `Event`(`Request { cookie, request } / Session { session, request } / Maintain`)、`Request`(`Health / Activate / Issue / Revoke / Session`)。`Event::decode`は`Message`のメソッドとパスでvariantを決め、本文をwire formatで読む。`cookie`はCookieヘッダの値で、無ければ0...0。失敗は`None`。 |
| server/session.rs | `server::session` | `Session<S>, Record, SessionError` | `crate::{credential, file_store, server}` | feature `server`. `Record`(`digest, user, device, peer, created, seen`)と、発行、認証、失効、purge。 |
| | | `Cookie, CookieName, CookiePath, set_cookie, clear_cookie, cookie_from_header` | `crate::{credential, server::http}` | `Cookie`はセッションのキー(32 bytes)。Cookieヘッダの組み立てと解析。 |
| | | `Request::access` | `crate::{credential, server::{self, event, meet, sync}}` | セッションの要るリクエストと、その`Action`と`Resource`。 |
| server/account.rs | `server::account` | `Account<S>, User, Wrapper, AccountError` | `crate::{credential, file_store, object, server::{self, event}}` | feature `server`. `User`(`object::Body`を実装する。`email, wrappers, last_device`)、`Wrapper`(`protocol, identity, verifier, wrapped_root, created`)と、有効化、ログイン、パスワード変更、wrapperの追加。 |
| | | `parse_allowlist` | `crate::credential` | 有効化を許可するemailの一覧の読み取り。 |
| server/handler.rs | `server::handler` | `Handler<S: FileStore>::{admit, process_*}, Config` | `crate::{bit, credential, event, file_store, server::{self, account, event, host, meet, session, sync}}` | feature `server`. pepper、allowlist、各ストア、`Board`を持つ。`admit`と、`event::Request` / `session::Request`の各variantに対応する`process_*`。`Command::Response`(`status`は`event::STATUS_*`)を返す。 |
| server/queue.rs | `server::queue` | `Queue<S: FileStore>::{process, run, take_commands}` | `crate::server::{self, event, handler, host, session}` | feature `server`. eventsとcommandsの2つのキューを持つ。`process`が1フレームを`Event::Request`にdecodeし(失敗は`Command::reject`)、`run`がeventsを消費するまで`dispatch`を繰り返す。`Request::Session`は`Handler::admit`(認証と認可)が`Event::Session`(`session`を持つ)として積み直し、`dispatch`が`Handler::process_*`へ移譲する。`process_*`はclientと同じ`(Vec<Event>, Vec<Command>)`を返す。 |
| server/host.rs | `server::host` | `Command::{reject, response}` | `crate::{bit, event, server::{account, http, meet, session, sync}}` | feature `server`. `Error / Response { status, cookie, body }`。`cookie`は`None`で変更なし、0...0で消去、それ以外で発行。`reject`は`Error`から`status`を決め、`response`は`http::Response`と`Set-Cookie`へ変換する。 |
| | | `now, serve, process_event, flush, emit, Config, HostError` | `crate::{event, server::{self, event, http, queue, session}}` | `use std`. `serve`は接続スレッドと、`SERVER_MAINTAIN_INTERVAL_SECONDS`ごとの`Event::Maintain`と接続スレッドの終了の検出。接続ごとに`http::frame`で1リクエストを区切り、`process_event`が`Mutex<Queue>`にフレームを渡してcommandsを受け取る。`flush`が`Connection`ヘッダを付けて`emit`で書き出し、keep-aliveでなければ切断する。区切れないものはここで拒否する。 |
| | | `set_root, FsStore::handles` | `crate::file_store` | unixだけ。非公開の`fs_store`モジュールにあり、`server::host`が再公開する。`FileStore`のファイルシステムの実装。`set_root`はデータディレクトリを非公開の`ROOT`(`OnceLock`)に1度だけ入れる。非公開の`open`と`list`は、`ROOT`の下の`FilePath`だけを扱う。 |
| bin/server.rs | - | `main` | `app::server::{account, handler, host, queue, session}` | 環境変数を読み、`host::set_root`でデータディレクトリを定めて`Handler<FsStore>`を開き、`Queue`に渡して`serve`する。 |

以下のPathは、リポジトリのルートを起点とする。JavaScriptのDependencyは、そのファイルからの相対パスで示す。

| Path | Module | Item | Dependency | Content |
|-|-|-|-|-|
| distribution/js/arena.js | - | `Ring, Arena::{write_ring, read_ring}` | - | arena.rsと同じレイアウトとリングバッファのJavaScript側の実装。DOMに依存しない。`read_ring`は、arena.rsでは`f`を呼んでからreadカウンタを進めるが、こちらでは`destination`へコピーしてreadカウンタを進めたあとに、呼び出し側(`Host::drain`)がコマンドを実行する。この順序は次の3つを理由とする。(1)window agentでは、コマンドの実行(`focus`, `showModal`, `close`)が同期でDOMイベントを発火し、`emit`から`process_event`、`drain`へ再入する。readカウンタを進める前に実行すると、再入した`drain`が同じフレームをもう一度読む。(2)再入した`process_event`が`memory.grow`を起こすと、shared memoryでない場合は`buffer`がdetachされ、リング上を指すviewが無効になる。(3)`TextDecoder.decode`は、shared memory上のviewを受け取らない。再入した`drain`は外側の`command_frame`を上書きするため、`execute`はDOMを操作する前にフレームの`decode`を終える。 |
| | | `Frame, u8, u16, u32, i32, f32, f64, bytes, str` | - | フレームの読み書きと、スカラーの`decode / encode`。 |
| distribution/js/style.js | - | `solve, apply, bind` | - | 色相から強調色を求める。 |
| distribution/host.js | - | `main, Host::{serve, drain, emit, queue}` | `{./js/arena.js, ./js/style.js, ./worker.js, ./sw.js}` | appの起動と、イベントとコマンドの受け渡し。 |
| | | `Command::{IDENTIFIER, execute}, Event::{IDENTIFIER, encode}` | `./js/arena.js` | host.rsと対応する語彙の表を持つ。DOMの`Event`は`globalThis.Event`と書く。 |
| | | `Connection::{create, negotiate, description, candidate, data, discard}` | - | [Meet.md](./reference/Meet.md) |
| | | `Credential::{create, get}` | `./js/arena.js` | WebAuthn. |
| distribution/worker.js | - | - | - | dedicated worker agentで、`payload.app_url`のappを動かす。2本目以降のworker(`__stack_alloc`が0でない)なら`__wbindgen_thread_destroy`でスタックとTLSを解放してから`done`を送る。 |
| distribution/sw.js | - | `PRECACHE` | - | service worker. 配信物のキャッシュと、`Cross-Origin-Opener-Policy` / `Cross-Origin-Embedder-Policy`の付与。 |
| tests/host.rs | - | `Site, Browser` | `app::{event, host::{self, dom}}` | host.jsをブラウザの実ページで動かすテスト。`Site`がdistributionのJavaScriptと`tests/host/index.html`を配信する。テスト側のクロージャが`Event`を受けて`Command`を返し、`Browser`がWebDriver(`GECKODRIVER_REMOTE`)でページを操作する。 |
| tests/host/app.js | - | `Queue, process_event` | `../js/arena.js` | appの代わり。eventフレームを同期XHRでテスト側へ渡す。 |

# Host API dependencies

| Name | Client (wasm32) | Server (unix) |
|-|-|-|
| now: u64 | `js_sys::Date::now` | `std::time::SystemTime` |
| `getrandom::fill` | feature wasm_js | feature default |
| `http::Response` | `host.js::fetch` | `std::net::{TcpListener, TcpStream}` |
| File | `web_sys::FileSystemSyncAccessHandle` | `std::{fs::File, os::unix::fs::FileExt}` |
| Occupancy, Vacancy | `host.js::{occupancy, vacancy}`(`navigator.locks`) | - |
| Spawn | - | `thread::Builder::spawn`, `thread::JoinHandle::{is_finished, join}` |
| Wait | `core::arch::wasm32::memory_atomic_wait32` | `thread::sleep` |
| Notify | `core::arch::wasm32::memory_atomic_notify` | - |
| Lock | - | `sync::Mutex` |
| Log | - | `eprintln!` |

## ホストAPI依存機能の設計

`async host::{start, serve}`は`OpfsStore::handles(root_path, name, version).await`の結果を`Handler::ready`に渡し、
`Handler::ready`が`OpfsStore::new`を呼ぶ。

この形が使えるのは OPFS が同期ハンドルを返すからであり、一般解ではない。
接続後も継続的にコールバックが来る WebSocket / WebRTC / WebGPU は外部化し、
コールバックからイベントリングへ `Event.IDENTIFIER` のフレームを push する。
Wasm からの要求は `Command.IDENTIFIER` のフレームとしてコマンドリングへ出す。
各機能は、予測が妥当なホスト側の失敗時の復帰操作も設計する必要がある。

| API | 必要なもの |
|-|-|
| WebSocket | `onmessage` |
| WebRTC | `ondatachannel` / ICE |
| WebGPU | `mapAsync` などの Promise |
