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
- データは[u8]として定義し、比較は幅を固定したbit rangeをuN(Nは8の倍数に限らない)のscalarとして解釈して行う。タプル・配列・derive(Ord)の辞書順(先頭が最上位)で比較しない。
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

## Naming

- プロジェクト内で定義する全ての語彙は、英語(または対応する言語)の語義語源に適うかを適切さの基準とし、コンピューターサイエンスなど、より狭い文脈の含意より優先する。プロジェクトを構成する語彙集合は、プロジェクトのどの段階でも常に最適な構成への構造的修正を検討・実行し続ける。[Schema.md](./reference/Schema.md)を参照。
- 変数には、略語を用いない。但し、関数定義内、matchやiterator処理, コンビネーターに渡すクロージャでは、最初の小文字一文字で表してよい。プロトコル・規格が定める略称(IP, MAC, TCP, TTL, DNS, DER, APDU, SW1 など)は固有名として扱い、略語の禁止に含めない。

# Links

- [Debug link with eruda (dev tools)](https://app.animagram.jp/?eruda)

# Commands

- Setup: `rustup toolchain install && rustup toolchain install nightly --profile minimal --component rustfmt`
    - コンパイラ、cargo、clippyはstable(`rust-toolchain.toml`)。
    - `RUSTC_BOOTSTRAP=1`は、stableのcargoとrustcにnightly専用の機能を受け付けさせる。feature `file_store`のwasmビルド、そのclippy、ブラウザテストに付ける。これらが使うnightly専用の機能は、`-Zbuild-std`と、`src/lib.rs`の`feature(stdarch_wasm_atomic_wait)`(`arena.rs`の`memory_atomic_wait32`と`memory_atomic_notify`)。
    - feature `file_store`の無いwasmビルドと、ネイティブのビルド、テストには`RUSTC_BOOTSTRAP=1`を付けない。
- Formatting: `cargo +nightly fmt`
- Check: `cargo clippy --all-targets --all-features`, `cargo clippy --all-features --test host`
- Check (wasm): `RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Ctarget-feature=+atomics,+bulk-memory" cargo clippy --lib --all-features --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort`
- npm package install: `npm ci --prefix reference --ignore-scripts`

## Test

```bash
cargo test --doc # docTest
cargo test --lib # unit test
cargo test --features calendar --lib # calendar feature
cargo test --no-default-features --features coc7th --lib # unit test (no file_store feature)
cargo test --features server --lib # server feature (sync, meet, account, session, http, event, queue, handler, host)
```

## Browser test

- [Mozilla: Firefox](https://support.mozilla.org/en/kb/install-firefox-linux)
- [Mozilla: geckodriver](https://github.com/mozilla/geckodriver/releases)

```bash
cargo install wasm-bindgen-cli --version "$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"$/\1/p')" --locked

geckodriver --port 8000 & RUSTC_BOOTSTRAP=1 RUSTFLAGS="-Ctarget-feature=+atomics,+bulk-memory -Clink-arg=--import-memory -Clink-arg=--shared-memory -Clink-arg=--max-memory=134217728 -Clink-arg=--export=__wasm_init_tls -Clink-arg=--export=__tls_size -Clink-arg=--export=__tls_align -Clink-arg=--export=__tls_base" GECKODRIVER_REMOTE=http://127.0.0.1:8000 WASM_BINDGEN_TEST_TIMEOUT=60 cargo test --target wasm32-unknown-unknown -Zbuild-std=std,panic_abort --lib --tests

GECKODRIVER_REMOTE=http://127.0.0.1:8000 cargo test --test host # host.js on a page (tests/host.rs)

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

Directoryの空欄は、上の行と同じ。

| Directory | File | Content |
|-|-|-|
| src/ | lib.rs | `enumerate!, WireError, wire_error!, Input::{decode, from_bytes}, Output::{encode, to_bytes}, Decimal, scalar!, json_integer!, wire_enum!, parse, stringify, Version, VERSION, Language`. |
| | bit.rs | Building types with fixed memory layouts: `Unit::{Bit, Byte}, Bits, Field, composite!`. |
|-|-|-|
| src/ | time.rs | タイムゾーンとセンチ秒、カレンダー加減算に対応したu64モジュール。 |
| | file_store.rs | [FileStore.md](./reference/FileStore.md). `trait FileStore, trait Mount::{open, names, versions} -> Future, struct OpfsStore, FsStore, MemoryStore`. |
| | object.rs | [Object.md](./reference/Object.md). `Identifier, Created, Modified, Head::{stamp, touch}, trait Body::{Kind, KIND}, Record<B>::{head, body, decode}`と、`[kind: u8][Head][B]`を[Wire format](#wire-format)で並べるその`Output`。レコードのマージ`merge, select, trait Merge::{Item, CONFLICT, merge}, Conflict::{differences, adopt}`([Server.md](./reference/Server.md))。`new_identifier`、レコードのバイト列から`identifier`を読む`identify`。 |
|-|-|-|
| src/ | queue.rs | startとprocessの公開apiを持つ、Queueインスタンス。eventsとcommandsの2つのキューを持ち、handler::Handler.process_*へevents消費を移譲ループする。保存するアプリに共通の`StoreLost`(ストアの失効)は、ここで`host::serve`への「開き直したい」要求(`reopen`)に変える。開き直しがほかのページの占有(`NoModificationAllowed`)で終わった時は、`Command::Vacancy`を出し、`Event::Vacancy`が届いてページが`visible`の時に同じ要求へ戻す。`start`は最初の描画のcommandsを積んだ`Queue`を`host::QUEUE`に置き、書き出しはhostに任せる。時刻はhostが読み、`Queue::{process, run, opened}`に渡す。 |
| | arena.rs | JavaScriptとappが共有するメモリのレイアウトと、event / commandのリングバッファ(`Arena::{notify, wait}`はshared memoryのビルドだけ)。queueには依存しない。 |
| distribution/js/ | arena.js | arena.rsと同じレイアウトとリングバッファのJavaScript側の実装(`Ring, Arena::{write_ring, read_ring}`)と、フレームを読み書きする`Frame`、スカラーの`decode / encode`。DOMに依存しない。`read_ring`は、arena.rsでは`f`を呼んでからreadカウンタを進めるが、こちらでは`destination`へコピーしてreadカウンタを進めたあとに、呼び出し側(`Host::drain`)がコマンドを実行する。この順序は次の3つを理由とする。(1)window agentでは、コマンドの実行(`focus`, `showModal`, `close`)が同期でDOMイベントを発火し、`emit`から`process_event`、`drain`へ再入する。readカウンタを進める前に実行すると、再入した`drain`が同じフレームをもう一度読む。(2)再入した`process_event`が`memory.grow`を起こすと、shared memoryでない場合は`buffer`がdetachされ、リング上を指すviewが無効になる。(3)`TextDecoder.decode`は、shared memory上のviewを受け取らない。再入した`drain`は外側の`command_frame`を上書きするため、`execute`はDOMを操作する前にフレームの`decode`を終える。 |
| distribution/ | host.js | `main`, `Host::{serve, drain, emit, queue}`, `Command::{IDENTIFIER, execute}`, `Event::{IDENTIFIER, encode}`, `Connection::{create, negotiate, description, candidate, data, discard}`([Meet.md](./reference/Meet.md)), `Credential::{create, get}`(WebAuthn), host.rsと対応する語彙の表. DOMの`Event`は`globalThis.Event`と書く. |
| src/ | host.rs | ホストとの境界。Command, Eventのフレーム形式(host.jsの`Command.IDENTIFIER` / `Event.IDENTIFIER`。識別子の名前はvariantのパスから`js::address`で決まる)、DOM語彙(dom::Id、Attribute、StylePropertyなど)、接続の語彙(ConnectionCommand、Description、Candidate、SdpType、ConnectionState)。`RESPONSE_SIZE_MAX`と`FETCH_SIZE_MAX`は、本文が`BODY_SIZE_MAX`の`Response`と`Fetch`のフレームの大きさで、`Ring::EVENT`と`Ring::COMMAND`の`frame_max`になる。`ReadFile`は`offset`(ファイル先頭からのバイト数)から1フレームに収まる分を読み、`File`の`Part`(ファイル全体の`size`と読んだ`bytes`)を返す。読めなければ`Unreadable`を返す。`Command`と`Event`の識別子は、入れ子のenumを含む宣言順に1から振る。宣言順は、featureに依らないもの、ストア、認証、接続の順で、その中では前提になるものを先に置く。wasm側のhostもここに置く: `now_in_ms`、`QUEUE`と`RUNNING`、`serve`、`process_event`、`flush`、`emit`、`report_error`。`process_event`は1フレームを`Queue::process`に渡し、commandsを`flush`する。`serve`(async。shared memoryのビルドだけ)はイベントループで、処理待ちの開き直しがあれば`Store::open`をawaitして、結果を`Queue::opened`に渡す。ロック競合(`NoModificationAllowed`)は`REOPEN_INTERVAL_IN_MS`間隔で`REOPEN_ATTEMPTS`回まで、イベント待ちのタイムアウトとして開き直す。`PageHide`で抜けると、`QUEUE`をそのworkerで破棄する(`Queue`はそのインスタンスのJS handleを持つため)。worker.jsは、2本目以降のworker(`__stack_alloc`が0でない)なら`__wbindgen_thread_destroy`でスタックとTLSを解放してから`done`を送る。`serve`は`Timer`を持ち、`Command::SetTimeout`をcommandsから抜いて取り込み、イベント待ちのタイムアウトとして期限を迎えたものを`Event::Timeout`にする。 |
| tests/ | host.rs, host/ | host.jsをブラウザの実ページで動かすテスト。`Site`がdistributionのJavaScriptと`tests/host/index.html`を配信し、appの代わりの`tests/host/app.js`がeventフレームを同期XHRでテスト側へ渡す。テスト側のクロージャが`Event`を受けて`Command`を返し、`Browser`がWebDriver(`GECKODRIVER_REMOTE`)でページを操作する。 |
|-|-|-|
| src/ | event.rs | appが受け取るeventの型(Element / Gesture / Window / VisualViewport / Response / File / StoreLost / StoreAttached / Timeout / Connection / Vacancy), `Handler` trait, `type Store: FileStore`, `Handler::find`(開くstoreの版を選ぶ既定の実装), `gesture::Pointer`, `FileStore`上のレコード操作`store::{ids, list, import}`(`import`は`identifier`が同じレコードをidと`Created`を保って上書きし、無ければ新規に作る。本文が同じなら書かず、渡したレコードの`Head`を保存済みのものに揃える)、ページ間のstoreの占有`store::{tenancy, occupancy, vacancy}`, `BODY_SIZE_MAX`(`Fetch`と`Response`の本文の上限。bytesの長さがu16であることから決まる), `file::Read`(`ReadFile`を出し、`FileEvent::Part`を`size`に達するまで連結する。`start`のたびに`request`を進め、進行中の`request`でない`File`は読み飛ばす。結果は`file::Progress`). |
| | credential.rs | 認証プロトコル。email の正規化、`salt` / `extract`(PRF出力) / `authentication_key` / `wrap_key` の HKDF 導出、`stretch`(Argon2id、feature `vault`)、`verifier` / `verify`(HMAC + 定数時間比較)、`digest`、`hex`。server と共有する。 |
| | vault.rs | `Root`(`generation`と`root_key`)の生成と `wrap_key` による包み込み、store 名ごとの `store_key`、レコードの AEAD(XChaCha20-Poly1305、先頭に`generation`を置き、`generation`と`identifier` を AAD に束ねる)。 |
|-|-|-|
| src/ | coc7th.rs, coc7th/ | CoC7thアプリ。coc7th.rs(`Kind`と、`merge`([Server.md](./reference/Server.md)))、investigator(`object::Body`と`object::Merge`を実装する`Investigator`。能力値の3つの数値、`SkillValue`(技能ポイントの保存用のbit配置)、`Specialty` / `Specialization`(専門分野と自由記入の技能)、`Memo`を本体に持つ。`Section`, `Profile`, `Characteristic`, `SecondaryAttribute`, `Skill`, `Backstory`などのenumは、言語別の`display`とDOM id の`number` / `dom`を定義する。シート内の見出しは`Label`。シートに値を出すenumは、要求に必要な保存データを数値と参照の組で返す`project`(`SkillValue`は返さない)と、それを呼んで`Command`を返す`draw`を定義し、`Investigator::{draw, draw_label, draw_option}`がそれらを束ねる。DOM idの確定に必要な位置番号は、`object.rs`のオブジェクトと同じくconstジェネリクスで受け取る。`Dice`と`dice`(表示・ロール)を含む)、import(JSONから`Record<Investigator>`を組む。読めない項目は`Imported::skipped`に入れる)、page(`Header`, `Dialog`, `MainSection`の位置番号、シート外の見出しの`Label`、`dom::Id`と対応する`Page::{to_dom, from_dom}`、`Page::draw_label`)。investigatorとpageは互いを参照せず、handlerがpageの位置番号をinvestigatorに渡す。handler(DOMを操作する、ドメイン固有のステートを持つHandler定義。`Record<Investigator>`のフィールドとhostのdom::Idを相互にバルクマッピングして、DOMと内部データを相互変換する)、roll(ロール種別と成功度) |
| | calendar.rs, calendar/ | カレンダーアプリ(feature `calendar`)。calendar.rs(`Kind`、`Entry`、`tags`(`position`の昇順。0はNoneとして末尾。同値は保存順) / `check` / `merge`([Server.md](./reference/Server.md))、`parse_time` / `parse_date`。FileStoreのidは`issue_id`で採番する。このidは他のレコードに書かず、参照は場所・状態・種別を`identifier`で持つ(JSONでは場所を`dcterms:spatial`の`spatial`、状態を`status`、種別を`type`の配列)。削除は参照元を書き換えず、参照先が無いことを「削除済み」として読む側が扱う)、appointment(`object::Body`と`object::Merge`を実装する`Tag` / `Appointment`、`Tag`の`Parent`、`Appointment`が持つ`Cell`(`day`と`Spatial`)、フォームの`Field`、カードの`CardPart`を定義する。`Tag::project`が`identifier`と`title`を、`Appointment::project`が`Parent`ごとの参照を返し、`Appointment::derive`が参照を`Tag`の並びの位置に直す。`draw_card` / `draw_form`などはそれを呼んで`Command`を返し、`shift` / `move_to` / `resize`は変更後の値を返し、`edit`は自身を書き換える。DOM idの確定に必要な位置番号は、`object.rs`のオブジェクトと同じくconstジェネリクスで受け取る)、import(JSONから`Record<Tag>`と`Record<Appointment>`を組む`import`、それを`FileStore`に書く`overwrite`、`FileStore`からJSONを組む`export`。`overwrite`は、配列(`locations`、`statuses`、`types`、`appointments`)と`identifier`が同じレコードを上書きし、無ければ新規に作る。JSONに無いレコードは残す。同じ`identifier`が別の配列の種別で保存されていれば、何も書かずに全体を拒否する)、grid(座標・レーン)、page(位置番号と、`dom::Id`と対応する`Page::{to_dom, from_dom}`)。appointmentとpageは互いを参照せず、handlerがpageの位置番号をappointmentに渡す。handler(`Calendar`のような集約を持たず、`event::store::{ids, list}`と`calendar::tags`で`FileStore`を走査して読み書きする。編集も削除もモーダルではメモリ操作で、save / discardの判断はhandler)。 |
|-|-|-|
| src/ | server/ | [Server.md](./reference/Server.md). feature `meet, sync`, feature `server`: `account, queue, event, handler, host, http, session, Principal, Action, Resource, authorize`. |
| | meet.rs | [Meet.md](./reference/Meet.md). feature `meet`. 端末側の接続管理`Meet::{start, offer, discard, send, is_open, process_timeout, process_response, process_connection}`と`Notice`。signalの符号化と復号(`Signal`, `decode`)、メッセージの分割と連結(`split`, `Assembly`)。 |
| src/server/ | meet.rs | [Meet.md](./reference/Meet.md). feature `meet`. P2P シグナリングのワイヤ(`Kind` / `Signal` と poll の encode)。feature `server` ではサーバー側の `Board`(`target` ごとの待ち行列、寿命、在席)を含む. |
| src/ | sync.rs, sync/ | [Server.md](./reference/Server.md). feature `sync`. `FileStore`上の端末側の同期`Replica::{request, respond, reset, user, blocked}`と、`Request`、`Dispatch`、`Answer`、`Standing`、暗号とマージを渡す`trait Codec`と、その`vault`による実装`Cipher`。link(`Replica`とhostの間で、送る時機と応答の対応付けを持つ`Link::{start, resume, reset, stop, process_attached, process_visibility, process_timeout, process_response}`と、`Context`、`Notice`)。同期の状態のレコードを見分ける`is_state`。 |
| src/server/ | sync.rs | feature `sync`. 同期レコードのワイヤ(`Record, Entry, Flags, Status, Outcome` と pull / push の encode、decode)。feature `server` ではサーバー側の `Collection<S>`(`identifier` と `version` の索引、`epoch`、`pull` の分割、`push` の版照合)を含む. |
| | account.rs | feature `server`。`User`(`object::Body`を実装する。`email, wrappers, last_device`)、`Wrapper`(`protocol, identity, verifier, wrapped_root`)と `Account<S>`(有効化、ログイン、パスワード変更、wrapperの追加)。`parse_allowlist`. |
| | http.rs | feature `server`。HTTP/1.1 の厳格な部分集合。`frame` がバッファから1リクエストの長さと keep-alive を区切る(不完全なら `None`、上限超過と区切れないものは `HttpError`)。`Message` の `Input`(メソッド、パス、ヘッダ、本文)と `Response` の `Output`。 |
| | queue.rs | feature `server`。`Queue<S: Open>`。events と commands の2つのキューを持つ。`process` が1フレームを `Event::Request` に decode し(失敗は `Command::reject`)、`run` が events を消費するまで `dispatch` を繰り返す。`Request::Session` は `Handler::admit`(認証と認可)が `Event::Session`(`session` を持つ)として積み直し、`dispatch` が `Handler::process_*` へ移譲する。`process_*` は client と同じ `(Vec<Event>, Vec<Command>)` を返す。 |
| | event.rs | feature `server`。`Event`(`Request { cookie, request } / Session { session, request } / Maintain`)、`Credential`、`Request`(`Health / Activate / Issue / Revoke / Session`)。`Event::decode` は `Message` のメソッドとパスで variant を決め、本文を wire format で読む。`cookie` は Cookie ヘッダの値で、無ければ 0...0。失敗は `None`。 |
| | handler.rs | feature `server`。`Handler<S: Open>`(pepper、allowlist、各ストア、`Board`)。`admit` と、`event::Request` / `session::Request` の各 variant に対応する `process_*`。`Command::Response`(`status` は `event::STATUS_*`)を返す。 |
| | host.rs | feature `server`. `use std`. `now`、`Command`(`Error / Response { status, cookie, body }`。`cookie` は `None` で変更なし、0...0 で消去、それ以外で発行)、`Command::reject`(`Error` から `status` を決める)、`Command::response`(`http::Response` と `Set-Cookie` への変換)、`serve`(接続スレッド、`SERVER_MAINTAIN_INTERVAL_SECONDS`ごとの`Event::Maintain`と接続スレッドの終了の検出)。接続ごとに `http::frame` で1リクエストを区切り、`process_event` が `Mutex<Queue>` にフレームを渡して commands を受け取る。`flush` が `Connection` ヘッダを付けて `emit` で書き出し、keep-alive でなければ切断する。区切れないものはここで拒否する。 |
| | session.rs | feature `server`. `Record`(`digest, user, device, peer, created, seen`)と `Session<S>`(発行、認証、失効、purge)。`Cookie`(セッションのキー、32 bytes)。`Request`(セッションの要るリクエスト)と、その `access`(`Action` と `Resource`)。Cookie ヘッダの組み立てと解析. |
| src/bin/ | server.rs | 環境変数を読んで `Handler<FsStore>` を開き、`Queue` に渡して `serve` する. |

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

`async Queue::start`の呼ぶ`Handler::ready` は Futureを返し、
`OpfsStore::open(id, create).await` のあと `OpfsStore::new` を呼ぶ。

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
