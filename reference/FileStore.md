---
lang: ja
translations: none
---

ファイルシステムの基礎的なAPIを使って、保存時のエラーハンドリングを適切に行うための操作関数を公開するモジュールを、ストアの1つとしてファイルストアと呼ぶ。本システムにおいて、ストアはディスク上のデータ構造ではなく、あくまでメモリ上の実行体である。ファイルストアは永続化の責務を、公開される操作関数の追加として表現する。

- ストアの基本的な操作関数

| 関数 | 引数 | 戻り値 | 意味 |
|-|-|-|-|
| handles | name: &str, version: Version(実装ごとの固有関数。OPFSとメモリはルートを先頭に受け取る) | 選んだ版と`Result<(Self::Handle, Self::Handle), FileStoreError>`の組(OPFSは非同期) | 開く版を選び、永続化先からsnapshotとlogの`Handle`を取得する(OPFSの取得はPromise)。無ければ作る。snapshotだけ開けてlogが失敗したときは、snapshotを閉じてから返す。ファイルは`FilePath`で指し、`<name>.<version>.snap` / `<name>.<version>.log`になる(`FilePath::new`)。traitには無く、実装ごとに書く |
| new | handle: Self::Handle | `Result<Self, FileStoreError>` | ハンドルからsnapshot / logを読み、RAM index(`Index`)を復元する(同期)。デフォルト実装 |
| issue_id | &mut self | `u32` | 新規idを発行する。デフォルト実装 |
| pending | &self | `Vec<(u32, Option<Vec<u8>>)>` | 未保存の差分(`Some`はset、`None`はdelete)を取り出す。ハンドルの失効で開き直すとき、旧ストアから差分を持ち出すために使う。デフォルト実装 |
| replay | &mut self, diff: Vec<(u32, Option<Vec<u8>>)> | | 差分を`set` / `delete`として積み直し、`next_id`を差分のid以上にする。デフォルト実装 |
| get | &self, id: u32 | `Option<&[u8]>` | idに対応する現在値を返す(memory参照のみ)。デフォルト実装 |
| decode | &self, id: u32 | `Option<T>`(`T: Input`) | idに対応する現在値を`T`として読む。値が無い、または読み切れなければ`None`。デフォルト実装 |
| range | &self, from: u32, to: u32 | `impl Iterator<Item = (u32, &[u8])>` | `from <= id < to`の現在値をid順に返す。デフォルト実装 |
| set | &mut self, id: u32, bytes: Vec<u8> | | memoryを更新し`unsaved`に積む。ディスクには一切触れない。デフォルト実装 |
| encode | &mut self, id: u32, value: &T(`T: Output`) | | `value`をバイト列にして`set`する。デフォルト実装 |
| delete | &mut self, id: u32 | | memoryから取り除き`deleted`に積む。ディスクには一切触れない(`set`と対称な予約操作)。デフォルト実装 |

- FileStoreに追加で必要な関数

| 関数 | 引数 | 戻り値 | 意味 |
|-|-|-|-|
| save | &mut self | `Result<(), FileStoreError>` | 検証済み末尾(`log_end`)を超えるtorn残留を切除した上で、`unsaved`(Set)と`deleted`(Delete)をまとめて検証済み末尾に一括appendし、成功時に両方clearして`log_end`を進める。デフォルト実装 |
| discard | &mut self | `Result<(), FileStoreError>` | `unsaved` / `deleted`を破棄し、`memory`をflush確認済みの確定状態(`snapshot`+`log[..log_end]`を読み直したもの)に巻き戻す。ディスクへの書き込みは一切行わない。デフォルト実装 |
| compact | &mut self | `Result<(), FileStoreError>` | snapshot / log(`log[..log_end]`)を読み直した一時的な状態(memoryは参照しない)の全件を、まずlogの末尾に追記し、そのあとsnapshotを再構築し、logを空にする。デフォルト実装 |
| close | &self | | snapshot / logを閉じる。実装ごとに書く |

バックエンドに依存する部分は、ハンドルの取得(`handles`) / `from_handles`(実装の構築) / `index` / `index_mut`(`Index`へのaccessor)と、ファイル操作のプリミティブ6つ(`size` / `read_at` / `write_at` / `flush` / `truncate` / `close`。どちらのファイルかは`File::Snapshot` / `File::Log`で指定する)だけである。ロジック(`new` / `save` / `discard` / `compact`ほか)はtraitのデフォルト実装として1箇所にだけ書き、`OpfsStore`、`FsStore`、`MemoryStore`が共有する。short read / short writeのループ(`read_all` / `append`)もプリミティブの上に1つだけある。

```rust
/// `lib.rs`の版。`[patch, minor, major]`の3 bytesで、比較はlittle endianのu24として行う。
/// `Input::decode` / `Output::encode`は、major、minor、patchの順に並べた小文字16進6桁を読み書きする(0.0.12は`00000c`)。
pub struct Version(pub [u8; 3]);

/// `lib.rs`の定数。`Cargo.toml`の`version`(`CARGO_PKG_VERSION_MAJOR` / `MINOR` / `PATCH`)。各部が255を超えるとコンパイルが失敗する。
pub const VERSION: Version;

/// ストアの識別。ファイル名にバージョンを含める(`{name}.{version}.{snap|log}`)。
/// レイアウトを変えるときはversionを上げ、旧versionのストアを読んで移す。
pub struct Identifier { pub name: &'static str, pub version: Version }

pub enum File { Snapshot, Log }

pub struct Index {
    memory:  BTreeMap<u32, Vec<u8>>,
    next_id: u32,
    log_end: u32,
    unsaved: IdSet,
    deleted: IdSet,
}

/// 昇順に保ったidの列。挿入と削除の位置は二分探索で決める
struct IdSet(Vec<u32>);

pub trait FileStore: Sized {
    type Handle;

    fn from_handles(handles: (Self::Handle, Self::Handle)) -> Self;
    fn index(&self) -> &Index;
    fn index_mut(&mut self) -> &mut Index;
    fn size(&self, file: File) -> Result<u32, FileStoreError>;
    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError>;
    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError>;
    fn flush(&self, file: File) -> Result<(), FileStoreError>;
    fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError>;
    fn close(&self);

    fn new(handle: Self::Handle) -> Result<Self, FileStoreError> { /* デフォルト実装 */ }
    fn issue_id(&mut self) -> u32 { /* 同上 */ }
    fn pending(&self) -> Vec<(u32, Option<Vec<u8>>)> { /* 同上 */ }
    fn replay(&mut self, diff: Vec<(u32, Option<Vec<u8>>)>) { /* 同上 */ }
    fn get(&self, id: u32) -> Option<&[u8]> { /* 同上 */ }
    fn decode<'a, T: Input<'a>>(&'a self, id: u32) -> Option<T> { /* 同上 */ }
    fn range(&self, from: u32, to: u32) -> impl Iterator<Item = (u32, &[u8])> { /* 同上 */ }
    fn set(&mut self, id: u32, bytes: Vec<u8>) { /* 同上 */ }
    fn encode<T: Output>(&mut self, id: u32, value: &T) { /* 同上 */ }
    fn delete(&mut self, id: u32) { /* 同上 */ }
    fn save(&mut self) -> Result<(), FileStoreError> { /* 同上 */ }
    fn discard(&mut self) -> Result<(), FileStoreError> { /* 同上 */ }
    fn compact(&mut self) -> Result<(), FileStoreError> { /* 同上 */ }
}

pub const PATH_LENGTH_MAX: usize = 64;
/// `PATH_LENGTH_MAX`から、`.`2つ、版の16進(`size_of::<Version>() * 2`)、最長の拡張子を引いた長さ
pub const NAME_LENGTH_MAX: usize = /* 52 */;

/// 1ファイルのパス。`name`は`/`区切りで、各区間は検査済み。余りは0で埋める
pub struct FilePath {
    name:    [u8; NAME_LENGTH_MAX],
    version: Version,
    file:    File,
}

/// OPFS実装
pub struct OpfsStore {
    snapshot: FileSystemSyncAccessHandle,
    log:      FileSystemSyncAccessHandle,
    index:    Index,
}

/// std::fs実装(unix)
pub struct FsStore {
    snapshot: std::fs::File,
    log:      std::fs::File,
    index:    Index,
}

/// メモリ実装。`MemoryFile`を複製すると同じバイト列を共有する
pub struct MemoryStore {
    snapshot: MemoryFile,
    log:      MemoryFile,
    index:    Index,
}

/// `MemoryStore`の保存先。複製すると同じ保存先を共有する
pub struct MemoryRoot(Rc<RefCell<BTreeMap<String, MemoryFile>>>);
```

ハンドルの取得はtraitに無く、実装ごとの関数である。`new`は同期。保存先のルートは各hostの中だけにあり、`Handler`には渡らない。hostがstoreを開き、結果を`Handler`に渡す。`Handle`は開いたファイル1つを表す関連型で、`OpfsStore`では`FileSystemSyncAccessHandle`、`FsStore`では`std::fs::File`、`MemoryStore`では`MemoryFile`になる。`handles`はsnapshotとlogの`Handle`を`(snapshot, log)`の組で返し、`new`がそれを受け取る。トレイトは静的ディスパッチ(`dyn`は使わない)で使う。

| 実装 | 条件 | ルート | ファイル単位の関数 | store単位の関数 | 使う場所 |
|-|-|-|-|-|-|
| `OpfsStore` | feature `file_store`かつ`target_arch = "wasm32"`(`host::opfs_store`) | `FileSystemDirectoryHandle`。`host::serve`がローカル変数(`Option`)として持つ。`opfs_store::handles`が、空なら`directory`(`getDirectory`)で取って入れ、取れたあとは入れ替えない。取れなかった時は、次に開く時にもう1度取りに行く | `open(root, path)`、`list(root, path)`(非同期、非公開) | `OpfsStore::handles`(非同期、非公開) | ブラウザのdedicated worker agent。`app::Store`は、feature `file_store`が有効な`wasm32`でテストでないとき`OpfsStore` |
| `FsStore` | feature `server`かつ`cfg(unix)`(`server::host::fs_store`) | `server::host`の非公開の`ROOT`(`OnceLock<Box<Path>>`)。`host::root(path)`が1度だけ入れる | `open(path)`、`list(path)`(同期、非公開) | `FsStore::handles`(同期) | サーバー。`Handler`は`server::Handles`(関数の型)として`FsStore::handles`を持つ |
| `MemoryStore` | 常に | `MemoryRoot`。呼ぶ側が作って渡す | `MemoryRoot::{open, list}` | `MemoryStore::handles` | `app::Store`の残りの場合(feature `file_store`無し、またはテスト)と、サーバーのテスト |

`FilePath`は、名前(`/`区切りの区間の列)、版、`File`(`Snapshot` / `Log`)からなる。`FilePath::new`が名前を検査し、長さは`NAME_LENGTH_MAX`(52)バイトまでで、各区間に使えるのはASCII英数字、`_`、`-`だけで、空の名前、先頭や末尾の`/`、空の区間、`.`、`..`、それ以外の文字は`InvalidName`になる。`FilePath::join(separator)`は区間を`separator`でつなぎ、`.<version>.<snap|log>`を付ける。`FilePath::split(separator, path)`はその逆で、読めなければ`None`。`Output`は`join('/')`を書き、`Input`は`split('/')`で読む。

| 実装 | `user/42/calendar`、版`000001`、`File::Log`の解決 |
|-|-|
| `FsStore` | `<ROOT>/user/42/calendar.000001.log`(`stringify(path)`を`ROOT`につなぐ) |
| `OpfsStore` | OPFSのルート直下のファイル`user.42.calendar.000001.log`(`join('.')`) |
| `MemoryStore` | `MemoryRoot`のキー`user.42.calendar.000001.log`(`join('.')`) |

`list`は、保存先にあるエントリを`FilePath`として読み、`FilePath::versions`で名前と`File`が同じものの版を、重複を除いて昇順で返す。`OpfsStore`はOPFSのルートの`keys()`を`split('.')`で、`FsStore`はそのファイルのあるディレクトリの`read_dir`を`ROOT`からの相対パスにして`parse`で、`MemoryStore`は`MemoryRoot`のキーを`split('.')`で読む。前の版のファイルが残っているかは、これで分かる。どの版を開くかは`Version::find(self, versions)`が決める。渡された版のうちmajorとminorが`self`と同じ版の最大のものを返し、無ければ`self`をそのまま返す。各実装の`handles`は、snapshotの`FilePath`で`list`を呼び、`Version::find`で版を選び、その版のsnapshotとlogを`create: true`で開いて、選んだ版と開いた結果を返す。clientは`host::serve`(window agentでは`host::start`)が`event::Handler::IDENTIFIER`の`handles`を呼び、選ばれた`Identifier`と結果を`Handler::ready`に渡す。各handlerはその`Identifier`を保持して`store::startup`、`store::failed`に渡すので、patchだけが違う版のファイルはそのまま開き、tenancyの名前も開いたファイルの版になる。serverは`handler.rs`の`open`が`server::Handles`を`VERSION`で呼ぶ。

`MemoryRoot::open`は、`MemoryRoot`が`FilePath`ごとに持つ`MemoryFile`を返す。同じ`MemoryRoot`(その複製を含む)から開いたstoreは、同じバイト列を共有する。無いファイルは作る。

# Specification

- Storeには対象を丸ごと立てさせる。丸ごとメモリに載る粒度でインスタンスを切る前提。
- トランザクション境界は呼び出し者(caller)が握る。複数ルートモデル跨ぎの整合はcaller任せで、Storeは2相コミットのような仕組みを持たない。
- `log_end` = flush確認済みの検証済み末尾。レコード列`[0, log_end)`だけが確定履歴で、それ以降のバイト(save失敗やクラッシュが残したtorn断片・flush未確認のbatch)は一切信用しない。`new()`はreplayが消費した有効prefix長で初期化する(クラッシュ後に得られる最良の真実)。
- `save`と`compact`は書く前に修復する。物理サイズが`log_end`を超えていれば超過分をtruncateしてから書く。「ゴミの後ろに正常なデータが並び、次回openのreplayが手前で打ち切られて確定済みデータが消える」事故を避けるため。修復は冪等な1ステップでループを持たず、リトライはcaller所有。
- 物理サイズが`log_end`を下回るのは単一writer前提の破れ。`save` / `discard` / `compact`はいずれも`Unknown`で失敗し、何も書かない。伸長truncate(ゼロ埋めが生じる)での「修復」はしない。
- `discard` / `compact`も`log[..log_end]`しか読まない。flushが失敗したsaveのbatchは整形済みバイト列としてハンドル越しに読めてしまうが、未確認である以上確定状態として拾わない。
- `compact`は、確定状態の全件コピーをlogに置いてからsnapshotを書き直す。snapshotの書き直しは旧snapshotを壊す(truncate→write)。logが持つのは前回compact以降の差分だけなので、先にコピーを置かないと、snapshotにだけあるidが、書き直しの失敗やクラッシュで失われる。

    | 手順 | ここで失敗・クラッシュしたとき |
    |-|-|
    | 0. `log_end`の後ろの未確認バイトを切除 | 何も書いていない |
    | 1.全件コピーをlogの末尾にappend→flush→`log_end`を進める | snapshotは無傷。書きかけは`log_end`の後ろに残り、次の`save` / `compact`が切る |
    | 2. `snapshot.truncate(0)`→全件をsnapshotにappend→flush | snapshotは空か部分的だが、snapshot + log(コピー入り)で確定状態を復元できる。末尾の部分書きレコードはchecksumで無視される |
    | 3. `log_end = 0`→`log.truncate(0)`→flush | 新snapshotは完全で、古いlogが残る。set / deleteは冪等なので再適用しても結果は同じ。truncateの失敗後に残った分は`log_end`の後ろの尾として次の`save` / `compact`が切る |

    順序の条件が2つある。(1)相手のファイルに未flushの書き込みがある間はtruncateしない(snapshotのflush前にlogを空にしない)。(2)手順3で`log_end = 0`をtruncateの前に置く。truncateは「効いたのにエラーを返す」ことがあり(`InvalidStateError`は「変更に失敗」も含む)、そのとき`log_end`が空のファイルの先を指したままだと、以後の呼び出しが「logが縮んだ」で恒久的に失敗する。この時点でsnapshotだけが確定状態の全体を持つので、`log_end`を先に0にしても失うものはない。

    コストは、書き込みが全件コピー分だけ増えること。手順2以降で失敗して再試行を繰り返すと、成功するまでコピーがlogに1回ずつ追記される。
- logレコードのopは1 = set / 2 = deleteで、0は意図的な欠番。`fletcher32`はゼロ列に対し0を返すため、op 0を割り当てるとゼロ埋め領域が正当なレコード(`set(0, [])`)として解釈されてしまう。0を欠番にすることでゼロ埋めは必ずreplayを停止させる。
- saveの原子性はレコード粒度(仕様)。クラッシュ時、未確認batchのうち完全に永続化されたレコードまでが次回openで可視になりうる(部分バッチ可視)。`save()`がOkを返していない以上caller視点で未コミットであり、バッチ単位の原子性が必要ならトランザクション境界を握るcaller側で扱う。
- `issue_id()`はプロセスの実行中の単調増加のみを保証する(削除済みidの再発行を許容): `new()`は`memory.keys().max()`から`next_id`を復元するため、削除済みのidは反映されず、再起動を挟むと過去に削除済みのidを再び払い出しうる。これは次の前提により仕様とする: 要素のidを独立した外部参照として保持することは無い(idはstore内部で閉じ、他ストアや外部に耐久的な参照として保存されない)。この前提の下では:
    - 再発行されるidは必ず削除済みで、`memory`にそのidの値が無いので、衝突する相手が存在しない。log上に残る旧set / deleteは`build_memory`が順に適用するため、復元結果も正しい。
    - 削除済み最大idのwatermark永続化は不要で、再利用禁止に伴うu32発行回数の生涯上限(2^32-1)も生じない。
    - `save()`がset済みidで`next_id`を押し上げるのは、callerが`issue_id()`を経由せず任意のidで`set()`した場合にもプロセス内単調性を守るための防御で、この仕様と両立する。
    - `replay()`が差分のidで`next_id`を押し上げるのは、開き直す前のstoreが払い出した未保存のidを、開き直したstoreの`issue_id()`が再び払い出さないため。

# 容量とcompactの負荷

前提は、1ファイル(snapshot / log)で全件がメモリに載ること。上限は次で決まる。

- wasmの線形メモリ: 128 MiB([CONTRIBUTING.md](../CONTRIBUTING.md)のビルド手順の`--max-memory=134217728`)。
- ファイルサイズ:先頭からのoffsetが`u32`なので4 GiB未満(実際にはメモリのほうが先に尽きる)。

実測の条件: headless Chromium 141の実OPFS、`opt-level = "z"`、1レコード200バイトのペイロード(calendarの予定1件は、種別1バイト、ヘッダ32バイト、セル24バイト×セル数、開始と終了4バイト、status 16バイトに、題名、種別の列、メモの可変部が加わる)、snapshotが全件、logが全件の1%の上書き。数値は目安で、端末(特にモバイル)のI/OとCPUで変わる。

| レコード数 | snapshotのサイズ | 線形メモリの高水位 | `compact` | `discard` | `open` + replay | `save`(1レコード) |
|-|-|-|-|-|-|-|
| 1,000 | 0.2 MB | - | 5 ms | 1 ms | 4 ms | < 1 ms |
| 10,000 | 2 MB | 18 MiB | 35〜40 ms | 7 ms | 10〜12 ms | < 1 ms |
| 25,000 | 5 MB | 35 MiB | 85 ms | - | - | - |
| 50,000 | 11 MB | 66 MiB | 165〜195 ms | - | - | - |
| 100,000 | 21 MB | 129 MiB | 330〜350 ms | 75 ms | 75 ms | < 1 ms |

- メモリが上限を決める。高水位はレコード数にほぼ比例し、1レコードあたり約1.3 KB(ペイロードの約6倍)。`compact`の中ではindex、snapshotとlogの読み込み、`committed`、全件コピーの4つが同時に存在する。128 MiBを使い切れても約10万件(約20 MB)が限界で、アプリの他の使用分を考えると、設計上の上限は10^4〜10^5件・数MB〜20 MBのオーダー。
- `compact`はCPUが支配的。I/OなしのMemoryStore(ホスト、`opt-level = 3`)でも10万件で約200 msかかる。書き込み量は全件の2回分(10万件で約42 MB)だが、OPFSの書き込みが十分速いので、時間にはほとんど出ない。
- `compact`は`discard`や`open` + replayの4〜5倍(全件を読み直す1回に、書き込みが2回加わる)。logが増えるほど`open` + replayも遅くなるので、`compact`は次回の起動を速くする。

Webの応答性の目安([RAIL](https://web.dev/rail):入力への応答は100 ms以内、入力の処理は50 ms以内、50 msを超える処理には進捗を示す)と照らすと:

| 件数 | `compact`の時間 | 目安との関係 |
|-|-|-|
| 〜1万 | 〜40 ms | 入力処理の50 msに収まる |
| 〜3万 | 〜100 ms | 応答の100 ms前後 |
| 〜10万 | 〜0.35 s | 100 msを超える。実行中の進捗表示が要る |

`compact`はdedicated worker agentの同期処理で、実行中はappのイベント処理も止まる(window agentは止まらない)。いつ呼ぶかはcallerが決める。ブラウザ側の`calendar`と`coc7th`のhandlerは`compact`を呼ばない。サーバーは、storeを開いた直後と、`SERVER_COMPACT_INTERVAL_SECONDS`ごとの`Handler::maintain`で呼ぶ。

# Opfs implement

```rust
// https://wasm-bindgen.github.io/wasm-bindgen/api/web_sys/struct.FileSystemSyncAccessHandle.html
use web_sys::FileSystemSyncAccessHandle;
```

| メソッド | シグネチャ | 使用箇所 | 返り値の扱い | vfs側の対応候補 |
|-|-|-|-|-|
| `close` | `fn(&self)` | `OpfsStore::close`(`Handler::close`と`event::store::lost`が経由する) | 返り値なし(`Result`ではなく`()`)。spec上も例外を投げない操作 | `std::fs::File`のDrop(暗黙close) |
| `get_size` | `fn(&self) -> Result<f64, JsValue>` | `OpfsStore::size`(`read_all`と`FileStore::save`の修復判定が経由する) | `classify()`で`FileStoreError`に分類し伝播 | `File::metadata()?.len()` |
| `read_with_u8_array_and_options` | `fn(&self, buffer: &mut [u8], options: &FileSystemReadWriteOptions) -> Result<f64, JsValue>` | `OpfsStore::read_at`(`read_all`が経由する) | `Result`部分は`classify()`で伝播。戻り値の`f64`(実際に読めたバイト数)を見て、要求サイズに満たなければオフセットをずらして再度読む(short read対策のループ) | `Read::read_exact` / `FileExt::read_at`(Unix) |
| `write_with_u8_array_and_options` | `fn(&self, buffer: &[u8], options: &FileSystemReadWriteOptions) -> Result<f64, JsValue>` | `OpfsStore::write_at`(`append`が経由する) | `Result`部分は`classify()`で伝播。戻り値の`f64`(実際に書けたバイト数)を見て、要求サイズに満たなければオフセットをずらして残りを書く(short write対策のループ) | `Write::write_all` / `FileExt::write_at`(Unix、こちらも部分書き込みに注意) |
| `flush` | `fn(&self) -> Result<(), JsValue>` | `OpfsStore::flush`(`append`と`FileStore::compact`が経由する) | `classify()`で`FileStoreError`に分類し伝播 | `File::sync_all()` / `File::sync_data()` |
| `truncate_with_u32` | `fn(&self, new_size: u32) -> Result<(), JsValue>` | `OpfsStore::truncate`(`FileStore::compact`と`FileStore::save`のtorn切除が経由する) | `classify()`で`FileStoreError`に分類し伝播 | `File::set_len()` |

未使用の別形(`truncate_with_f64`、`read_with_buffer_source` / `write_with_buffer_source`など)は、u32を超えるファイルが必要になったときの選択肢。

short read / short write: `read_all` / `append`が、返り値(実際に読み書きしたバイト数)を見て、足りなければオフセットを進めて続きを読み書きする(VFSの`(p)read` / `(p)write`と同じ性質)。進捗が0のまま続く場合は、無限ループを避けるため`Unknown`で打ち切る。テスト: `short_reads_and_writes_are_looped_to_completion`(1回を3バイトまでに制限)、`stalled_io_fails_as_unknown_instead_of_looping`(進捗0)。

実OPFS(Chromium 141)で確かめた挙動:

- `read`は、`size`ちょうどの位置でも、`size`を超えた位置でも`0`を返し、例外を投げない(EOF)。`read_all`は`size`ぶんしか確保しないので、`size`に届く前に`0`が返るのは、読んでいる間にファイルが外部から縮んだ想定外の状況(単一writerの下では起きない)で、`Unknown`として扱う。
- `write`は書けたバイト数を返す。バイト数が不明な失敗は`Err`になり、`Ok(0)`は通常想定されない(`append`が`count == 0`を保険で打ち切る)。
- `truncate`でサイズを増やすと、増えた部分は0で埋まる。`size`を超えた位置への`write`も、間をゼロ埋めする。このため、`log_end`が物理サイズより大きいときに「修復」で伸ばしてはいけない(Specification参照)。

## Error

whatwg/fs specによれば、`FileSystemSyncAccessHandle`系メソッドが投げるのは`DOMException`(`.name()`で種別が取れる)または`TypeError`のいずれか。`classify()`はこれを決め打ちで`FileStoreError`に分類し、分類できないものは`Unknown`にフォールバックする。「実測」は実OPFS(Chromium 141)で確かめたもの。

| メソッド | 起こりうる例外 | 条件 | 実測 |
|-|-|-|-|
| `get_size` | `InvalidStateError` | close済み | ○ |
| `read` | `InvalidStateError` / `TypeError` | close済み/指定offsetのreadが未対応 | `InvalidStateError`のみ○ |
| `write` | `InvalidStateError` / `QuotaExceededError` / `TypeError` | close済み・または内容変更が原因不明で失敗/quota超過/指定offsetのwriteが未対応 | `InvalidStateError`(close済み)のみ○ |
| `truncate` | `InvalidStateError` / `QuotaExceededError` / `TypeError` | close済み・または変更が原因不明で失敗/サイズ増でquota超過/set_len相当が未対応 | `InvalidStateError`(close済み)のみ○ |
| `flush` | `InvalidStateError` | close済み | ○ |
| `close` | なし | - | 2回呼んでも投げない○ |

`write` / `truncate`の`InvalidStateError`は、close済みだけでなく「内容の変更そのものが原因不明で失敗した」場合にも投げられる(spec: "if the modification of the file's binary data fails for any reason, then... throw an InvalidStateError")ので、名前に反して「開き直せば直る」類とは限らない。`DOMException.name()`では両者を区別できず、close済みかを追跡するフィールドを`OpfsStore`に足すのは過剰なので、呼び出し規約で切り分ける。

- `close()`は、そのハンドルを手放すときに1度だけ呼ぶ。呼ぶのは`Handler::close`(`pagehide`)と`event::store::lost`(下記の開き直し)の2箇所で、どちらもそのstoreを以後使わない。したがって稼働中の`InvalidState`は「変更処理が原因不明で失敗した」ケース。
- `save` / `discard` / `compact`は失敗しても`unsaved` / `deleted`を維持するので、同じ呼び出しの再試行は冪等。
- ブラウザ側のcallerは再試行せず、storeを開き直す。`event::store::retryable`が`InvalidState`と`NoModificationAllowed`を対象とし、`event::store::failed`が`Event::StoreLost`を出す。`process_lost`が`pending()`で未保存の差分を取り出して`close()`し、workerのループ(`arena::serve_event`)が`handles`を呼び直し、`process_opened`が`new`のあと`replay`で差分を積み直す。
- handlerがstoreを持った時は、`event::store::startup`(起動時)と`event::store::opened`(開き直しの成功時)が`Event::StoreAttached`を出す。storeの中身に依る描画は`process_attached`が行う。
- handlerは、storeが無い間、保存のチェックボックスなどstoreを要する入力を不活性にする。HTMLには不活性で記述し、`process_attached`で活性にし、`process_lost`で不活性にする。
- 開き直しの`handles`が`NoModificationAllowed`を返す間は、`REOPEN_INTERVAL_IN_MS`(250)間隔で`REOPEN_ATTEMPTS`(40)回まで呼び直す。それ以外の失敗と、回数を使い切ったあとの失敗は`Command::Error`になり、`NoModificationAllowed`以外では`Command::Reload`も出す。
- 回数を使い切ったあとの失敗が`NoModificationAllowed`の時は、`Queue::opened`が`Command::Vacancy`を出して、ほかのページがそのstoreを手放すのを待つ。storeを開いたページは`Command::Occupancy`を出している(起動時は`event::store::startup`、開き直しの成功時は`Queue::opened`)。名前は`event::store::tenancy`(`{name}.{version}.tenancy`)で、両方に同じものを使う。
- `Occupancy`を出したページがすべて無くなる(閉じる、再読み込み、ほかへ移る)と、待っているページに`Event::Vacancy`が届く。`Queue`は、ページが`visible`ならすぐ開き直しに入り、`hidden`なら`visible`になるまで保留する。再読み込みしたページが、隠れているページより先にstoreを開き直せるようにするため。両方が`visible`の時は、待っていたページが先に開く。
- host.jsは`navigator.locks`を使う。`Occupancy`は共有モードで取得してページが終わるまで持ち、`Vacancy`は排他モードで取得できた時に`Event::Vacancy`を書いて手放す。`Vacancy`を出したページは、同じ名前の`Occupancy`をやめる。`navigator.locks`が無い時(secure contextでない時)は何もせず、`Event::Vacancy`は届かない。
- `InvalidState`が`close()`後の経路で発生する場合は、close済みhandleへの誤操作というプログラムバグを疑う(テスト: `a_reopened_store_inherits_the_pending_diff_of_a_closed_one`)。

| `FileStoreError`バリアント | OPFS実装(`classify` / `classify_get_file_handle`) | Fs実装(`classify_io` / `locate`) | 共通ロジック |
|-|-|-|-|
| `InvalidState` | `InvalidStateError`(close済み、または変更処理そのものの原因不明な失敗の両方を含む) | 出さない(`FsStore::close`は何もしない) | |
| `QuotaExceeded` | `QuotaExceededError` | `ErrorKind::StorageFull` / `ErrorKind::QuotaExceeded` | |
| `Unsupported` | `DomException`にキャストできないもの(`read` / `write` / `truncate`の文脈の`TypeError`)。`JsValue`のDebug文字列を保持 | `ErrorKind::Unsupported` | |
| `InvalidName` | `getFileHandle`の文脈で`DomException`にキャストできないもの(`TypeError`) | `ErrorKind::InvalidInput`と、`locate`の名前検査 | |
| `NotFound` | 分類しない。`getFileHandle`と`createSyncAccessHandle`の`NotFoundError`は`Unknown` | `ErrorKind::NotFound` | |
| `NoModificationAllowed` | `NoModificationAllowedError`(`createSyncAccessHandle`が他のhandleの排他ロックに阻まれた) | `ErrorKind::PermissionDenied` / `ErrorKind::ResourceBusy` | |
| `Unknown` | 上記以外の`DOMException`名(`{context}: {message} ({name})`を保持)と、`WorkerGlobalScope`以外での`open` | 上記以外の`ErrorKind`(`Interrupted`を含む)と、`size`が`u32`を超えた場合 | logが`log_end`より縮んだ、`read_at`が`size`に届く前に0を返した、`write_at`が0を返した |

`open`系での`TypeError`の意味: `getFileHandle()`と`createSyncAccessHandle()`は例外の性質が異なる。

- `getFileHandle()`は`TypeError`を投げうる("If name is not a valid file name"。`read` / `write` / `truncate`の「オフセット非対応」とは別の意味)。実測では`"a/b"`・`""`・`".."`・`"."`がすべて`TypeError`だった。`DomException`側は`NotAllowedError` / `NotFoundError` / `TypeMismatchError`(子がdirectory entryの場合)。このため`open()`内で専用の`classify_get_file_handle()`を用意し、`DomException`にキャストできないものは`Unsupported`ではなく`InvalidName`に分類する。存在しない名前を`create: false`で開くと`NotFoundError`(実測○)で、`NotFound`に分類する。
- `createSyncAccessHandle()`は`TypeError`を投げない(`DomException`: `NotAllowedError` / `InvalidStateError`(bucket file system外) / `NotFoundError` / `NoModificationAllowedError`(排他ロック失敗))。同じファイルを開いたまま2つ目を取ると`NoModificationAllowedError`(実測○)で、`classify()`が`NoModificationAllowed`に分類する。他タブが開いている場合も同じ例外になるため、callerは`NoModificationAllowed`を見て再試行や「別タブで使用中」の通知に振り分けられる。

| 関数 | 失敗しうる操作 | 失敗時の状態 | 対処方針 |
|-|-|-|-|
| `LogRecord::from_bytes` | checksum不一致/op不明/buffer不足 | `None`を返すのみ(副作用なし) | 呼び出し元(`apply_log`)が該当レコード以降を無視する。エラー原因の区別は不要(壊れている＝無視、の一択) |
| `apply_log` / `build_memory` | (呼び出し先の`from_bytes`が`None`を返した時点で走査終了) | `memory`はそこまでの適用結果を保持(部分適用は許容される設計) | 対処不要。仕様通りの動作 |
| `directory` / `OpfsStore::handles` | `WorkerGlobalScope`取得失敗/`getDirectory`失敗/`list`失敗/`open`(snapshot・log)失敗 | `Err(FileStoreError)`を呼び出し元に返す。`Handle`の組は未生成 | `Handler::ready`は渡されたエラーを`startup`に積んでstore無しで起動する。`InvalidState` / `NoModificationAllowed`なら`event::store::startup`が`Event::StoreLost`を出し、上記の開き直しに入る |
| `FileStore::new` | `read_all`(snapshot・log)失敗 | `Err(FileStoreError)`を呼び出し元に返す。ハンドルは受け取り済みで、indexは未構築 | `open`と同じ(`event::store::open`が両方をまとめて呼ぶ) |
| `FileStore::save` | `size`失敗/修復`truncate`失敗/`append`(write失敗/flush失敗)/物理サイズ<`log_end`(単一writer前提の破れ) | `unsaved` / `deleted`はclearされず、`log_end`も進まない。logの`log_end`以降にtornバイトが残りうるが、そこは確定領域外で、次回saveの修復で切除される(open時のreplayも無視する) | `Err`を受けたcallerは、再度`save()`を呼び直せる(冪等)。ブラウザ側は`event::store::failed`で`Command::Error`を出し、`InvalidState` / `NoModificationAllowed`なら開き直す。torn残留の後ろに追記して確定データが読めなくなる事故は、`log_end`への修復により構造的に起きない |
| `FileStore::discard` | `read_all`(snapshot・log)失敗/物理サイズ<`log_end` | `memory` / `unsaved` / `deleted`は失敗前のまま(途中で`memory`への代入をしない)。ディスクには書かないので、ディスクの状態にも影響しない | 原因を見て、再度`discard()`を呼び直せる |
| `FileStore::compact` | `read_all`(snapshot・log)失敗/物理サイズ<`log_end`/未確認の尾の切除・全件コピーのappend・`snapshot.truncate`・snapshotへのappend・`log.truncate`・`log.flush`のいずれかの失敗 | RAMと未保存の差分は変わらない。ディスクは、どの手順で止まっても確定状態を保つ(手順ごとの状態はSpecificationの表) | `compact()`を呼び直せる(再試行は冪等)。全件コピーが先にlogにあるので、`discard`やreopenも確定状態を返す |
| `read_all`(helper) | `size`失敗/`read_at`失敗/`size`に届く前にEOF(`count == 0`)に到達 | `Err(FileStoreError)`を返す。呼び出し側(`new` / `compact` / `discard`)に`?`で伝播 | spec上`count == 0`はEOFを意味する正常な戻り値だが、`size`分読み切る前に発生するのは「呼び出し中にファイルが外部で縮んだ」想定外事態なので、`Unknown`として打ち切る(無限ループ回避) |
| `append`(helper) | `write_at`失敗/`flush`失敗/writeが進捗ゼロ(`count == 0`) | `Err(FileStoreError)`を返す。呼び出し側(`save` / `compact`)が結果を見て`unsaved` / `deleted` / `log_end`の更新可否を判断 | `classify()`により`InvalidState` / `QuotaExceeded` / `Unsupported` / `Unknown`に分類される。`count == 0`は通常想定されないが、保険として`Unknown`で打ち切る(無限ループ回避) |
| `open`(helper) | `getFileHandleWithOptions`失敗(不正なファイル名で`TypeError`、または`NotAllowedError` / `NotFoundError` / `TypeMismatchError`) / `createSyncAccessHandle`失敗(`NotAllowedError` / `InvalidStateError` / `NotFoundError` / `NoModificationAllowedError`、既に他ハンドルが排他ロック中など) | `Err(FileStoreError)`として`classify()` / `classify_get_file_handle()`済みの詳細メッセージ付きで返る | `OpfsStore::handles`がそのまま伝播。`getFileHandle`は`classify_get_file_handle()`経由で`TypeError`を`InvalidName`に分類、`createSyncAccessHandle`は`TypeError`を投げないため`classify()`の一般分類で問題ない |

# Vfs implement

| 操作 | 呼び出し | 正常系で保証されること | 注意点 |
|-|-|-|-|
| 削除する | unlink | ファイルの親dirからのリンク削除 | - |
| 宛先を得る | open | 永続化の宛先獲得 | - |
| 占有する | flock | flockを行う処理体との同時排他性 | - |
| 読む | (p)read | - | 0 < r < wantで続きをループ。r==0は正常終了、r<0がエラー |
| 書く | (p)write | バイト列が受理された | 戻り値が(-1且つerrno == EINTR)またはshort writeの際は続きをループ実行する |
| データ固定 | fsync / fdatasync | 中身がストレージへ | エラー時に引数に取ったデータが消去されるため、write時に引数に取るデータをfsync時まで保持する必要がある |
| 存在固定 | 親dirのfsync | 名前がストレージへ | 名前空間変更時必須 |
| 閉じる | close | fd解放 | closeはfsyncしない |

- 置換の定石(write→fsync→rename→dir fsync):旧か新かの二択(壊れた中間が無い)。rename前にtmpをfsync

## FsStore

`FsStore`(`cfg(unix)`)は`std::fs::File`2つで`FileStore`を実装する。ロジック(`new` / `save` / `discard` / `compact`ほか)はtraitのデフォルト実装、short read / short writeのループは`read_all` / `append`をそのまま使う。固有なのは次のプリミティブと、ルートとファイル単位の関数だけである。

| メソッド | OPFS実装 | Fs実装 | 差分 |
|-|-|-|-|
| `size(file) -> Result<u32, E>` | `get_size`(`f64`を`u32`にキャスト) | `metadata()?.len()`を`u32::try_from`。超過は`Unknown` | |
| `read_at(file, &mut [u8], at: u32) -> Result<usize, E>` | `read_with_u8_array_and_options` + `options_at` | `FileExt::read_at` | `0`=EOFは両者同義 |
| `write_at(file, &[u8], at: u32) -> Result<usize, E>` | `write_with_u8_array_and_options` + `options_at` | `FileExt::write_at` | |
| `flush(file) -> Result<(), E>` | `flush` | `sync_data`(fdatasync) | fdatasyncはappendによるサイズ変化も永続化対象に含む(POSIX定義)のでlog追記に十分 |
| `truncate(file, size: u32) -> Result<(), E>` | `truncate_with_u32` | `set_len` | |
| `close()` | `close`(spec上例外なし) | 何もしない。ファイルは`FsStore`のdropで閉じる | 「closeはfsyncしない」原則の下、flush済みならcloseのエラーは無視できる |
| `open`(trait外のファイル取得) | `open(root, path)`: `getFileHandle`(`create: true`) + `createSyncAccessHandle`(非同期、排他ロック内蔵) | `open(path)`: `locate`で`ROOT`の下のパスを作り、親ディレクトリを`create_dir_all`で作り、`OpenOptions`(read、write、create)で開く(同期) | 共通化していない |

パスは`<ROOT>/<name>.<version>.{snap|log}`。`name`は`/`区切りの入れ子を許す(`user/42/calendar`は`<ROOT>/user/42/calendar.<version>.log`)。名前の検査は`FilePath::new`が行う。`ROOT`は`host::root(path)`が`create_dir_all`と`canonicalize`のあと1度だけ入れ、2度目は`InvalidState`を返す。`ROOT`が入る前の`open`と`list`も`InvalidState`を返す。

fsyncがErrを返した時点で、page cache上の該当データは破棄されうる(上の表の「データ固定」の行)。`save()`は失敗時に`unsaved` / `deleted`を保持し、writeからやり直す契約なので、原本がメモリに残る。

### 未達成

| 対象 | 現状 | 影響 |
|-|-|-|
| 排他(`flock`) | 取得しない | 同じrootを2つのプロセスが開いても検出しない。単一writer前提は、rootを開くプロセスが1つであることに依存する。OPFSは`createSyncAccessHandle`が排他を内蔵する |
| 親ディレクトリのfsync(存在固定) | しない | ファイルを作った直後のクラッシュで、名前が失われうる |
| `EINTR`の再試行 | しない | `ErrorKind::Interrupted`が`Unknown`として`save`などの失敗になる。`unsaved` / `deleted`は残るので呼び直せる |
| snapshotの原子置換(write→fsync→rename→dir fsync) | 採用しない | `compact`はOPFSと同じ「全件コピーをlogに置いてからsnapshotを書き直す」順序で、`FaultInjector`による全探索をMemory、OPFS、Fsの3つで行う |
| `u32`を超えるファイル | `size`が`Unknown`を返す | offsetが`u32`なので、扱えるのは4 GiB未満 |

# Internal ports

| Item | Port | Parameter | Return | Description |
|-|-|-|-|-|
| - | `fletcher32` | `&[u8]` | `u32` | チェックサム関数 |
| `Identifier` | `file` | `&self, extension: &str` | `String` | `{name}.{version}.{extension}`を作る。`{version}`は`stringify(&version)` |
| `FilePath` | `versions` | `&self, paths: impl Iterator<Item = Self>` | `Vec<Version>` | 名前と`File`が同じパスの版を、重複を除いて昇順で返す |
| `IdSet` | `insert` / `remove` | `id` | `bool` | 昇順を保って挿入、削除する。変化があれば`true` |
| `Index` | `confirmed` | `&self, log_bytes: &[u8]` | `Result<&[u8], FileStoreError>` | 読み直したlogのうち`log_end`までを返す。長さが`log_end`未満なら`Unknown` |
| `LogRecord` | `set` | `id: u32, data: Vec<u8>` | `Self` | Setレコードを構築する |
| | `delete` | `id: u32` | `Self` | Deleteレコードを構築する |
| | `to_bytes` | `&self` | `Vec<u8>` | レコードをバイト列にシリアライズする |
| | `from_bytes` | `buffer: &[u8]` | `Option<(Self, usize)>` | バッファ先頭から1レコードを読み、(record, consumed_bytes)を返す |
| - | `apply_log` | `memory: &mut BTreeMap<u32, Vec<u8>>, log: &[u8]` | `usize` | logを走査しmemoryにset / deleteを適用し、消費バイト数(有効prefix長)を返す |
| - | `build_memory` | `snapshot: &[u8], log: &[u8]` | `(BTreeMap<u32, Vec<u8>>, usize)` | snapshot→logの順で重ね合わせてmemoryを構築し、logの有効prefix長を併せて返す |
| - | `options_at` | `shift: u32` | `FileSystemReadWriteOptions` | 指定オフセットのread / write optionsを構築する(OPFS実装のみ) |
| - | `read_all` | `store: &impl FileStore, file: File` | `Result<Vec<u8>, FileStoreError>` | ファイルの内容を全読み込みする(short readのループ) |
| - | `append` | `store: &impl FileStore, file: File, base: u32, data: &[u8]` | `Result<(), FileStoreError>` | 呼び出し側が検証した末尾`base`にデータを書きflushする(short writeのループ) |
| - | `open` | `root: &FileSystemDirectoryHandle, path: &FilePath` | `Result<FileSystemSyncAccessHandle, FileStoreError>` | 無ければ作ってファイルを開き、SyncAccessHandleを取得する(OPFS実装のみ) |
| - | `classify` | `context: &str, error: JsValue` | `FileStoreError` | JsValue(DOMException / TypeError想定)をFileStoreErrorに決め打ち分類する(OPFS実装のみ) |
| - | `classify_get_file_handle` | `context: &str, error: JsValue` | `FileStoreError` | `getFileHandle`専用の分類。`DomException`にキャストできなければ(TypeError)`classify()`のUnsupportedではなく`InvalidName`に分類する |
| - | `classify_io` | `context: &str, error: io::Error` | `FileStoreError` | `io::ErrorKind`をFileStoreErrorに分類する(Fs実装のみ) |
| - | `list` | `root: &FileSystemDirectoryHandle, path: &FilePath` | `Result<Vec<Version>, FileStoreError>` | OPFSのルートの`keys()`から、`path`と名前と`File`が同じファイルの版を返す(OPFS実装のみ) |
| - | `locate` | `path: &FilePath` | `Result<(&'static Path, PathBuf), FileStoreError>` | `ROOT`と、その下のファイルのパスを返す。`ROOT`が未設定なら`InvalidState`(Fs実装のみ) |
| - | `open` | `path: &FilePath` | `Result<std::fs::File, FileStoreError>` | 親ディレクトリを作り、無ければ作って読み書き用に開く(Fs実装のみ) |
| - | `list` | `path: &FilePath` | `Result<Vec<Version>, FileStoreError>` | そのファイルのあるディレクトリから、`path`と名前と`File`が同じファイルの版を返す。ディレクトリが無ければ空(Fs実装のみ) |
| | `ensure_open` | `&self, file: File` | `Result<(), FileStoreError>` | `close`済みなら`InvalidState` |

# Test

テストは、入力と出力の範囲の広いものを上位に置き、その上位で足りる個別の例示テストは持たない。乱数はseed固定の疑似乱数(`Rng`)で、同じseedは常に同じ入力列になる。

- DocTest(`cargo test --doc`): `issue_id` / `get` / `set` / `delete` / `save` / `discard`の使用例と契約(saveの冪等リトライ、discardのロールバック、setの未確定可視性等)をMemoryStoreで実行する。`open` / `new` / `close` / `compact`は単体例が無意味なため個別DocTestを持たず、`OpfsStore` structのライフサイクル例(handles→new→issue_id→set→save→get→compact→close)で示す。`OpfsStore::handles`は非公開なので、この例は`ignore`でコンパイルしない。
- MemoryStore: `FileStore`の実装の1つで、テスト専用ではない(`app::Store`は、feature `file_store`が無いか、`wasm32`でないか、テストのとき`MemoryStore`)。ディスクの代わりに`Vec<u8>`のsnapshot / logを持ち、traitのデフォルト実装をそのまま使う。テストでは`open(identifier)`が`Identifier`ごとのディスクを共有するので、reopenも再現できる。calendarとcoc7thの`Handler`テスト、サーバーのテストでも使う。故障注入は`FaultInjector`がtraitの層で行うので、MemoryStoreに専用のスイッチは持たない。
- Host unit test(`cargo test`): MemoryStoreと純関数。OPFSには触れない。
- Opfs integration test([CONTRIBUTING.md](../CONTRIBUTING.md)のBrowser test):実OPFS + dedicated worker agent上で、hostと同じシナリオテスト本体を`OpfsStore`で実行する(シナリオはhostが300 seed×80操作、OPFSとFsが6 seed×40操作)。torn断片は、storeをcloseした上でテストがraw SyncAccessHandleを開いてlog末尾に注入し再現する。
- Fs integration test(`cargo test --features server --lib`、unix):一時ディレクトリを`ROOT`にした実ファイル上で、hostと同じシナリオテスト本体を`FsStore`で実行する。torn断片は、storeをcloseした上でテストがlogファイルの末尾に直接追記して再現する。

## テストマップ

メソッドごとに同じ種類の検査を並べ、空欄を見える形にする。`src/file_store.rs`の`cases`モジュール(バックエンド非依存の本体)と`memory_tests`(host / MemoryStore)、`src/host.rs`の`opfs_tests`(実OPFS)、`src/server/host.rs`の`fs_tests`(実ファイル/FsStore)の並びはこの表の順。

列(検査の種類)が何を確かめるかは次のとおり。

| 種類 | 確かめること |
|-|-|
| 事後条件(RAM / disk) | 呼び出しが成功したあとにRAMとdiskに残るもの |
| 全探索 | I/Oの1回ごとの失敗・クラッシュのどれが起きても、確定済みの状態が保たれること |
| シナリオ | 呼び出しどうしの相互作用(ランダムな操作列を独立したモデルと照合する) |
| 記録 | 現状の挙動の記録(要件ではない) |

| メソッド | 事後条件(RAM / disk) | 全探索 | シナリオ | 記録 |
|-|-|-|-|-|
| `open` | version違いのstoreを分ける(host)。入れ子の名前を受け付けて不正な名前を拒む(Fs) | 対象外(排他ロックの失敗のみ) | | |
| `new`(replay) | logレコード・replayの純関数テスト。tornな尾を持つlogのreplayと、次のsaveによる切除(Fs) | 空欄(読むだけでdiskを変えない。`read_all`を`discard`と共有) | ○(torn注入) | |
| `pending` / `replay` | 未保存の差分を、reopenしたstoreに積み直す(host。closeしたstoreからの引き継ぎはOPFS) | 対象外(I/Oなし) | | |
| I/Oヘルパー(`read_all` / `append`) | 1回を3バイトに制限したread / write(trickle)、進捗0のread / write(stall) | 全探索の中で通る | | |
| 単一writer前提の破れ(logが`log_end`より縮む) | logを縮める(shrink)。`save` / `discard` / `compact`が対象 | | | |
| `issue_id` / `range` / `set` / `delete` | 空欄(RAMのみ。個別テストは持たない) | 対象外(I/Oなし) | ○ | |
| `get` / `decode` / `encode` | 空欄(RAMのみ。個別テストは持たない) | 対象外(I/Oなし) | | |
| `save` | 空欄(全探索とシナリオで足りる) | ○(`save`へのsweep) | ○(logのwrite / flush失敗) | |
| `discard` | 空欄(全探索とシナリオで足りる) | ○(`discard`へのsweep) | ○ | |
| `compact` | 空欄 | ○(`compact`へのsweep) | ○(snapshotのwrite失敗を含む) | compactが触れていないsnapshotを書き直すこと(pin) |
| `close` | 閉じたhandleの操作と、再オープンしたstoreへの差分の引き継ぎ(OPFS) | 空欄(use-after-closeを全メソッドで確認していない) | ○(close→reopen) | |
| `list` / `FilePath::{split, versions}` / `Version::find` / `handles` | 開いたままのstoreを含む版の列挙(host、OPFS、Fs)、ファイル名から版を読む条件(host)、開く版の選択(host、OPFS、Fs) | 対象外(diskを変えない) | | |

空欄は未検査であることを意味する。埋めるかどうかは、そのメソッドがdiskを変えるかで決める。

テスト関数名は[CONTRIBUTING.md](../CONTRIBUTING.md)の規則に従う平叙文とする。`cases`の補助関数は`{動詞}_{形容詞}_{対象}`で、namespace(`file_store`、`cases`)と引数に現れる語は含めない。構成語彙は次のとおり。

| 語 | 意味 | 種類 |
|-|-|-|
| `sweep` | 呼び出し1回のI/Oごとに故障を差し込み、続きを確認する。対象のメソッドは`Method`引数 | 全探索 |
| `walk` | ランダムな操作列を独立したモデルと1操作ごとに照合する。故障・reopen・torn注入を含む | シナリオ |
| `pin` | 現状の挙動を固定する。`_compact_rewrite`はcompactの全件書き直し | 記録 |
| `trickle` | read / writeを3バイトずつの細切れで返させる | 事後条件 |
| `stall` | read / writeが進捗0を返し続けるようにする | 事後条件 |
| `shrink` | logを`log_end`より縮める | 事後条件 |
| `list` | 同名で版の違うstoreを作り、`list`が返す版を確かめる | 事後条件 |

テスト用ヘルパーの動詞も同じ流儀で選ぶ。

| 語 | 意味 |
|-|-|
| `fuzz` | ランダムなレコード列を作る |
| `snapshot` | storeの現在値を取り出す |
| `sever` | レコードを途中で切る(tornな断片) |
| `handcraft` | 仕様どおりのバイト列を手で組む |
| `build` | storeを開いてindexを復元する |
| `arrange` | 全探索の出発状態を用意する |
| `invoke` | 対象のメソッドを呼ぶ |
| `enumerate` | 呼び出し列から壊す位置を挙げる |
| `verify` | 1つの故障と続きについて、期待を確認する |
| `admit` / `resolve` | クラッシュ後に許される状態の集合/再試行後に落ち着く状態 |
| `trace` | 呼び出しを記録して実行する(`FaultInjector`) |
| `forge` | 注入するエラーを作る |
| `derive` | 名前と番号からstoreの`Identifier`を作る |
| `separate` | snapshotとlogを重ねず別々に読む |
| `count` | 確定済み/未保存のレコード数を数える |
| `assert` | 呼び出し記録が順序の条件を満たすことを確かめる |
| `reopen` | 開き直した後のモデルを作る |
| `sync` | モデルの未保存の記録を消す |
| `tear` | 閉じたstoreのlog末尾にtornな断片を足す |
| `apply` / `replay` | レコード列をstoreに/モデルの状態に適用する |
| `encode` | レコード列をバイト列にする |
| `display` | `File`を呼び出し記録の名前(`"snapshot"` / `"log"`)にする |

### 全探索

`cases::sweep`は、`FaultInjector<S>`(`FileStore`を包み、`size` / `read_at` / `write_at` / `flush` / `truncate`の全呼び出しを記録する)で次を行う。

1. 状態を用意する: snapshot `{1, 2}`、log `{3, 4}`、その上に未保存の差分(snapshotにだけあるidの削除、logにだけあるidの上書き、新規id)。
2. 故障なしで1回実行し、呼び出し列(どのファイルへの何の呼び出しか)を得る。
3. 呼び出しごとに故障を注入する。全呼び出しに前(効果なしで失敗)、`write_at` / `flush` / `truncate`に後(効果ありで失敗)、`write_at`にはさらに先頭nバイトだけ書けて失敗(nは1から長さ-1まで)。
4. 注入のたびに、次の3通りの続きを確認する(`discard`への注入では「`discard`してから続行」を省く)。

| 続き | 確認すること |
|-|-|
| クラッシュ(何もしない) | reopenした状態が許容集合に入る。`save`は「確定済み+バッチの先頭kレコード」のどれか。`discard` / `compact`は確定済みと完全一致。未確認の尾(失敗したsaveが残したバッチ)がある場合は、その先頭kレコードが見えていてもよい |
| 同じ呼び出しを再試行 | 成功し、reopenした状態が期待値と一致する |
| `discard`してから続行 | RAMが確定済みに戻り、続行後のreopenも確定済みと一致する |

どの場合も、失敗した呼び出しの直後はRAMと未保存の差分が変わっていない。ステップはコードではなく呼び出し列から導くので、アルゴリズムにステップを足すとテストを書き足さなくても探索対象になる。

さらに`save`と`compact`は、未確認の尾(失敗したflushが残した、整形済みの6レコード)がある状態からも同じ探索を行う。尾の一部だけを上書きしても、残りが整列した有効レコードとして見えてしまう場合を検出する。全探索は、呼び出し列そのものについて「相手のファイルに未flushの書き込みがある間はtruncateしない」ことも検査する(Memoryの`flush`は挙動に現れないため)。

### 欠陥が見つかったときのテスト追加順

1. 読んで理解できる再現テストを書き、落ちることを確認する。直って全探索が同じ欠陥を捕まえられるようになったら、重複するので消す。
2. 全探索がなぜ見逃したかを考える。見逃した場合は、`FaultInjector`の故障種別、`enumerate_sites`、`Layout`の初期状態を広げて、全探索自体が落ちるようにする。これが再発防止の本体。
3. 呼び出しの順序が関係する欠陥なら、シナリオの操作と故障を足す。
4. コードを直す。
5. この文書の該当箇所を直す。

全探索が既に落としていた欠陥は1だけで足りる(2以降は不要)。

## Host unit tests

| Test | Target |
|-|-|
| `fletcher32_matches_known_checksums` | 空入力→0、偶数長(`abcdef`)→`0x56502D2A`、奇数長(`abcde`)→`0xF04FC729`。ディスク上のchecksumを固定する |
| `records_match_the_handcrafted_layout` | `to_bytes`が`[op][id][len][data][checksum]`の仕様どおりのバイト列になる(テストが独立に組み立てたバイト列と一致) |
| `records_with_unassigned_operations_are_rejected` | op 0と3以上は、checksumが正しくても`None`(op 0を欠番にする根拠:ゼロ埋め領域がレコードとして読めてしまう) |
| `records_with_oversized_lengths_are_rejected` | 長さ欄が`u32::MAX`付近や`1 << 31`のレコードは、op 1 / 2とも`None` |
| `replay_keeps_every_record_before_the_first_damage` | ランダムなset / delete列をsnapshotとlogとして組み、logのあらゆる切り詰め位置と、ランダムな1バイト破損で、`build_memory`の結果と消費バイト数が「完全なレコードの接頭辞」を適用したoracleと一致する |
| `versions_of_a_store_do_not_share_data` | 同名でversionが違うstoreは別ファイル |
| `the_versions_of_a_store_are_listed_while_one_is_open` | 同名で版の違うstoreを2つ作り、片方を開いたまま`list`が両方の版を返す。名前の違うstoreの版は返さない |
| `a_file_name_gives_the_version_only_for_its_own_store` | `FilePath::versions`は、別のstoreの名前、別の`File`、版の無い名前、16進6桁でない版、知らない拡張子のファイル名から版を返さない |
| `a_path_joins_and_splits_on_either_separator` | `FilePath`は`/`と`.`のどちらの区切りでも`join`と`split`が逆になり、不正な名前と`NAME_LENGTH_MAX`を超える名前は`InvalidName`。最長の名前の`join`は`PATH_LENGTH_MAX`バイトになる |
| `a_store_is_found_by_the_major_and_minor_of_its_version` | `handles`は、majorとminorが同じ版の最大のものを開き、無ければ渡した版で作る |
| `find_selects_the_greatest_version_of_the_same_major_and_minor` | `Version::find`は、majorとminorが同じ版の最大のものを選び、無ければ自分の版を保つ |
| `a_reopened_store_replays_the_pending_diff_exactly` | 再オープンしたstoreに未保存の差分を`replay`すると、元の現在値と未保存の差分が一致し、次の`issue_id`が差分のどのidよりも大きい |
| `short_reads_and_writes_are_looped_to_completion` | `read_all` / `append`のループ。1回のread / writeを3バイトまでに制限しても、`save` / `compact` / `discard`とreopenの結果が変わらない |
| `stalled_io_fails_as_unknown_instead_of_looping` | 進捗0を返し続けるread / writeで、`save` / `discard` / `compact`が`Unknown`で失敗し(ループしない)、RAMと未保存の差分が変わらない |
| `every_method_refuses_a_shrunken_log` | logを`log_end`より縮めると、`save` / `discard` / `compact`が`Unknown`("shrank")で失敗し、ファイルのサイズもRAMも変わらない |
| `save_survives_a_fault_at_every_step` | 上記「全探索」を`save`に対して実行 |
| `discard_survives_a_fault_at_every_step` | 同上を`discard`に対して実行 |
| `compact_survives_a_fault_at_every_step` | 同上を`compact`に対して実行(未確認の尾がある場合も) |
| `a_random_walk_with_faults_matches_the_model` | ランダムな操作列(set / delete / issue_id / save / discard / compact / close→reopen、torn注入、`FaultInjector`によるlogのwrite失敗・flush失敗、compact中のsnapshotのwrite失敗)を、独立したモデル(現在値、確定値、next_id、flush失敗が残す未確認バッチ)と1操作ごとに照合する |
| `compact_rewrites_an_untouched_snapshot_in_full` | 現状の挙動の記録(要件ではない): snapshotに1〜100、logに101、102だけの状態でcompactすると、誰も触れていないsnapshotも`truncate(0)`され全件(102件)書き直される。`truncate` / `write_at`を記録する`FaultInjector<S>`で観測し、truncateが`[snapshot 0, log 0]`で、snapshotへの書き込み量がsnapshotのサイズに等しいことを照合する |

モデルが採用している仕様(これに沿わない実装は上のテストで落ちる):

- 未確認バッチは次のopenで可視になりうる。ただし、その前に`save()`か`compact()`が成功すれば切除される。
- `discard`は`next_id`を巻き戻さない。`save`は、callerが直接`set`したidで`next_id`を押し上げる。`replay`は、差分のidで押し上げる。
- `compact`は未保存の差分に触れない。

実OPFS(Chromium 158、Firefox 162)で確かめた挙動:

- `FileSystemSyncAccessHandle`を開いたままのファイルも、ディレクトリの列挙(`keys()` / `entries()`)に現れ、`getFile()`で`size`を読める。開いているのが同じdedicated worker agentでも、別のページのdedicated worker agentでも同じで、window agentからもdedicated worker agentからも読める。
- ハンドルを持つページが閉じる、再読み込みする、ほかへ移ると、別のページで待っていた`navigator.locks.request`は約20 ms以内に取得でき、その直後の`createSyncAccessHandle`は1回目で成功する。

## Opfs integration tests

`cases`の本体を`OpfsStore`で実行する。`opfs_tests`の関数は`memory_tests`と同じ名前で、`cases`の同じ本体(`walk`、`sweep`、`pin_compact_rewrite`、`trickle_io`、`stall_io`、`shrink_log`、`list_versions`)を呼ぶ。故障注入は`FaultInjector`がtraitの層で行うので、全探索もシナリオも実OPFSで行える。torn断片は、storeをcloseした上でテストがraw SyncAccessHandleを開いてlog末尾に注入する。`cases`を通らないテストは次の2つ。

| Test | Target |
|-|-|
| `a_reopened_store_inherits_the_pending_diff_of_a_closed_one` | close済みのstoreは`InvalidState`で失敗し、再オープンしたstoreが未保存の差分を引き継いでsaveできる |
| `handles_take_the_root_once_and_keep_it` | `handles`は空のルートを`directory`で取って入れ、2度目は同じルートを使う |

## Fs integration tests

`cases`の本体を`FsStore`で実行する。`fs_tests`の関数は`memory_tests`と同じ名前で、`cases`の同じ本体を呼ぶ。全テストがプロセスごとの一時ディレクトリ1つを`ROOT`にして共有し、store名の先頭の区間で分ける。`cases`を通らないテストは次の4つ。

| Test | Target |
|-|-|
| `open_accepts_nested_names_and_rejects_invalid_ones` | `user/42/calendar`のような入れ子の名前は下位ディレクトリに保存して読み戻せる。空文字、絶対パス、`..`、`./`、空の区間、空白、`.`、非ASCIIを含む名前は`InvalidName` |
| `versions_list_the_files_beside_a_nested_name` | `list`は、入れ子の名前のあるディレクトリから、その名前の版だけを昇順で返す。ディレクトリが無ければ空で、不正な名前は`InvalidName` |
| `a_reopened_store_replays_the_log_and_cuts_a_torn_tail` | compactとsaveを経たstoreのlog末尾にtorn断片を足して開き直すと、確定済みのレコードが読め、次のsaveがtorn断片を切ってから追記する |
