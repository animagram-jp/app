---
lang: ja
translations: none
---

ブラウザクライアントを含めたP2P接続機能。

# シグナリング

接続情報の交換

1. サーバーは、各端末の接続に必要な情報(ICE candidate, SDP offer/answer)をインメモリーKVSに保持するリクエストパス(POST /signal)を認証済みクライアントへ開放する。リクエストでは、他クライアントを指定するフィールド(target)と、クライアント向けの通信種値(kind)を定義し、サーバーは、次回の対象端末のリクエスト時にレスポンスに含める。
2. サーバーは、各端末からのオンライン状態の申告を受けるリクエストパス(POST /poll)を開放し、保留中だった他端末のP2P通信希望申請をレスポンスで返却する。
3. クライアントはPOST /pollに定期リクエストを実行する。希望申請があれば1つを選び、STUNサーバーへリクエストして自身のICE candidate(Public IP:port)を取得する。取得できたtrickle ICEから順次POST /signalのパスへ送信する。自身のメディア形式(SDP offer/answer)、選んだ申請者情報も同様に送信する。
4. 3の後、次の申請者端末のサーバーアクセス時に、レスポンスで相手端末のSDP answerとICE candidateが得られるので、以降は各端末のwebRTC APIとTURNサーバーへのフォールバックアクセスに任せる。

# 用語

| 用語 | 説明 |
|-|-|
| Offerer | P2P接続を開始する側。SDP offerを生成する |
| Answerer | offerを受け取りSDP answerを返す側 |
| SDP | Session Description Protocol。メディア形式・コーデック・ネットワーク情報を記述 |
| ICE candidate | STUN/TURN経由で取得した通信可能なアドレス候補(IP:port + protocol) |
| Trickle ICE | candidateが揃う前から順次サーバーへ送信して接続を早める手法 |

# ワイヤ

サーバー側の経路と検査は[Server.md](./Server.md)のAPI表とMeet節に従う。

| 経路 | リクエスト | レスポンス |
|-|-|-|
| `POST /v1/meet/poll` | なし | `[count: u16]([from: u64][kind: u8][payload: bytes])*` |
| `POST /v1/meet/signal` | `[target: u64][kind: u8][payload: bytes]` | 204。409は相手の待ち行列が満杯 |
| `GET /v1/meet/ice` | なし | TURN提供元の`iceServers` JSON。前段が`auth_request`の後に提供元へproxyする |

`payload`はサーバーから見ると`PAYLOAD_MAX`(16KiB)以下のバイト列で、中身は端末同士の取り決めである。

| kind | payload |
|-|-|
| 1 offer | `[from_connection: u32][to_connection: u32][SDP: 残り全部のUTF-8]`。`to_connection`は0 |
| 2 answer | `[from_connection: u32][to_connection: u32][SDP: 残り全部のUTF-8]` |
| 3 candidate | `[from_connection: u32][to_connection: u32][media_line: u16][media_id: str][candidate: str]` |

- `from`はサーバーがセッションの`peer`から埋める。`peer`はログインごとに発行されるu64で、相手の`peer`を知る経路はこの設計の範囲外。
- `from_connection`は送信側の接続の世代id(下記`connection`)。`to_connection`は送信側が知っている相手の世代idで、知らないときは0。
- app側では、この順序と表現への整合を`Command::Fetch`の組み立て直前(`Outgoing::encode`)と`Event::Response`のデコード直後(`decode_polled`)でのみ取る。`Meet`の状態遷移は型付きの`Signal` / `Payload`だけを扱い、バイト列を見ない。
- `decode_polled`は、外側の枠が読める限り、中身が壊れたsignal(`kind`が0や未知、UTF-8でないSDP、余りのあるcandidate)を1件ずつ読み飛ばす。

# Client

`RTCPeerConnection`はWindowにしか公開されておらずWorkerからは生成できない。appの`Fetch`と同じく、wasmは`Command`を出すだけにして、ホストがWebRTC APIを実行し、結果を`Event`でwasmへ返す。

```
init.js (Window)
  ├── Command.execute             OPEN_CONNECTION〜CLOSE_CONNECTIONを復号してConnectionsへ渡す
  ├── emit_connection             Connectionsの出力を待ち行列に積み、リングへ順に書く
  └── js/meet.js  Connections
        ├── open(connection, role)        GET /api/v1/meet/ice → new RTCPeerConnection
        │     Offererなら createOffer → setLocalDescription → description(offer)
        ├── set_remote_description(connection, type, sdp)
        │     offerなら createAnswer → setLocalDescription → description(answer)
        ├── add_candidate(connection, media_line, media_id, candidate)
        ├── send(connection, data)        RTCDataChannel.send
        └── close(connection)

worker.js
  └─ Wasm meet.rs (core + alloc)  Meet
       ├── start / connect / close / send
       ├── process_timeout(request, now)     期限切れの接続を閉じ、pollを出す
       ├── process_response(response, now)   pollの応答をsignalへ、signalの失敗を接続へ反映する
       └── process_connection(event)         description / candidateをsignalへ、data / stateをNoticeへ
```

`Meet`は`event::Handler`の実装からこの3つの`process_*`を呼ばれる前提の部品で、calendarとcoc7thのhandlerにはまだ組み込まれていない。

## host.rs

| Command | 識別子 | フィールド |
|-|-|-|
| `OpenConnection` | 20 | `connection: u32`, `role: Role` |
| `SetRemoteDescription` | 21 | `connection: u32`, `kind: SdpType`, `sdp: String` |
| `AddCandidate` | 22 | `connection: u32`, `media_line: u16`, `media_id: String`, `candidate: String` |
| `SendData` | 23 | `connection: u32`, `data: Vec<u8>` |
| `CloseConnection` | 24 | `connection: u32` |

| Event(`ConnectionEvent`) | 識別子 | フィールド |
|-|-|-|
| `Description` | 12 | `connection: u32`, `kind: SdpType`, `sdp: String` |
| `Candidate` | 13 | `connection: u32`, `media_line: u16`, `media_id: String`, `candidate: String` |
| `Data` | 14 | `connection: u32`, `data: Vec<u8>` |
| `State` | 15 | `connection: u32`, `state: ConnectionState` |

| 型 | 値 |
|-|-|
| `Role` | 1 Offerer、2 Answerer |
| `SdpType` | 1 Offer、2 Answer |
| `ConnectionState` | 1 Connecting、2 Open、3 Closed、4 Failed |

いずれも0は`Other`で、init.jsの`ROLE` / `SDP_TYPE` / `CONNECTION_STATE`とdocテストで突き合わせる。

`connection`は`Meet`が`OpenConnection`のたびに振る世代idで、ホストは`peer`を知らない。`peer`から`connection`への対応は`Meet`だけが持つ。同じ相手と接続を作り直したあとに、閉じた側の`RTCPeerConnection`から遅れて届くイベントは、`connection`が一致しないので捨てられる。初期値は`Meet::new`に渡した時刻から作り、ページを読み込み直した前後で同じidが並ばないようにする。0は使わない。

## 状態

`Meet`は`peer`ごとに1本だけ接続を持つ。

| Phase | 意味 |
|-|-|
| なし | 接続を持たない |
| `Opening` | Offererとして`OpenConnection`を出し、answerを待っている |
| `Described` | 相手のdescriptionを`SetRemoteDescription`で渡した |
| `Connected` | `ConnectionState::Open`を受けた |

| 入力 | 条件 | 動作 |
|-|-|-|
| `connect(peer)` | - | 既存の接続を閉じ、Offererとして開く(`Opening`) |
| offer | 接続なし | Answererとして開き、`SetRemoteDescription`を出す(`Described`) |
| offer | 自分がOffererで未接続、かつ自分の`peer`が相手より小さい | 無視する |
| offer | 同じ`from_connection`のofferを処理済み | 無視する |
| offer | 上記以外で接続あり | 閉じてAnswererとして開き直す。`Connected`だったなら`Notice::Closed`を出す |
| answer | Offererで`Opening`、かつ`to_connection`が自分の`connection` | `SetRemoteDescription`を出す(`Described`) |
| answer | 上記以外 | 無視する |
| candidate | `from_connection`が相手の世代idと一致 | `AddCandidate`を出す |
| candidate | `Opening`で、`to_connection`が自分の`connection` | answerが来るまで保留する(`CANDIDATE_MAX`件まで) |
| candidate | 上記以外 | `strays`に保留する(全体で`STRAY_MAX`件、古い順に捨てる) |
| `State::Open` | - | `Connected`にして`Notice::Opened`を出す |
| `State::Closed` / `State::Failed` | - | 接続を閉じて`Notice::Closed`を出す |
| `process_timeout` | 未接続のまま`OPENING_LIMIT_IN_MS`を経過 | 接続を閉じて`Notice::Closed`を出す |

保留したcandidateは、answerまたはofferを処理した直後に、`from_connection`が一致するものだけを`AddCandidate`にする。`strays`のうち同じ相手の残りは、そのofferの時点で捨てる。

これらの規則は、下の「ブラウザで確認した制約」に対応する。

- candidateの保留: `setRemoteDescription`の前の`addIceCandidate`は失敗する。`fetch`は並行に走るので、candidateのPOSTがofferやanswerのPOSTより先にサーバーへ届くことがある。
- 作り直し:確立済みの`RTCPeerConnection`に、相手が新しく作った`RTCPeerConnection`のofferを渡しても、Chromiumでは繋がらない。
- 双方offerの決着:両側が同時に`connect`すると、どちらも相手のofferを受け取る。`peer`の小さい側がOffererを続け、大きい側がAnswererに回る。
- 世代idの照合:接続を作り直すと、前の世代に宛てたanswerやcandidateが遅れて届く。照合せずに渡すと、新しい接続に別の接続のanswerが入り、繋がらないまま期限切れを待つことになる。

## 失敗の扱い

| 事象 | 動作 |
|-|-|
| pollの応答が200以外(0を含む) | signalを処理しない。次の`process_timeout`で出し直す |
| pollの応答が`POLL_LIMIT_IN_MS`経っても来ない | 次の`process_timeout`で新しいpollを出す |
| offer / answerのPOSTが204以外(0、409を含む) | その接続が未接続のままなら閉じて`Notice::Closed`を出す |
| candidateのPOSTが204以外 | 何もしない |
| 401 | `Notice::Unauthorized`を出す。上の動作は変わらない |
| `Data`の枠が不正(空、未知の継続フラグ、`MESSAGE_SIZE_MAX`超過) | 接続を閉じて`Notice::Closed`を出す |

`Meet`は自分から再接続しない。`Notice::Closed(peer)`を受けた側が、間を置いて`phase(peer)`が`None`であることを確かめてから`connect(peer)`を呼ぶ。相手のofferでAnswererとして開き直している最中に`connect`すると、その接続を自分で閉じることになる。

## データ

`send(peer, message)`は`message`を`[flag: u8][chunk]`の枠に分け、枠ごとに`SendData`を出す。`flag`は最後の枠が1、それ以外が0。1枠は`DATA_SIZE_MAX`(16KiB)以下。受信側は`Assembly`で連結し、最後の枠で`Notice::Data(peer, message)`を出す。データチャネルは`ordered`かつ再送ありなので、枠の順序と欠落は扱わない。

| 定数 | 値 | 意味 |
|-|-|-|
| `DATA_SIZE_MAX` | 16384 | 1枠の最大バイト数(フラグを含む) |
| `MESSAGE_SIZE_MAX` | 262144 | 1メッセージの最大バイト数。超えると`SendError::Oversized` |

- `DATA_SIZE_MAX`はブラウザの上限ではなくリングの都合で決めている。`Data`イベントと`SendData`コマンドは1枠ずつリングのフレームになり、フレームは`frame_max`(64KiB)以下、bytesの長さはu16である。`EVENT_RING`(256KiB)に十数枠が入る。
- `Connected`でない相手への`send`は`SendError::Closed`。
- ホストは接続ごとに送信待ち行列を持つ。`RTCDataChannel.bufferedAmount`が`BUFFERED_AMOUNT_HIGH`(1MiB)を超えている間は`send`を呼ばず、`bufferedamountlow`(閾値`BUFFERED_AMOUNT_LOW`、256KiB)で再開する。待ち行列が`SEND_QUEUE_SIZE_MAX`(4MiB)を超えると、その接続を閉じて`State::Failed`を返す。
- 受信側のホストは、リングが満杯の間`Data`などのイベントを順序を保って待たせる。待たせている`Data`の合計が`CONNECTION_EVENT_SIZE_MAX`(16MiB)を超えると、その接続を閉じて`State::Failed`を返す。

## ポーリング

`start`が最初のpollと`SetTimeout { request: POLL_TIMER, delay_in_ms: POLL_INTERVAL_IN_MS }`を出す。`process_timeout`は、応答待ちのpollが無ければ次のpollを出し、タイマーを掛け直す。

| 定数 | 値 |
|-|-|
| `POLL_INTERVAL_IN_MS` | 2000 |
| `POLL_LIMIT_IN_MS` | 30000 |
| `OPENING_LIMIT_IN_MS` | 30000 |
| `REQUEST_FIRST` | `1 << 30`。`Meet`が出す`Fetch`の`request`は`REQUEST_FIRST + 1`から`REQUEST_FIRST + REQUEST_COUNT - 1`まで |
| `POLL_TIMER` | `REQUEST_FIRST`。`SetTimeout`の`request` |

接続の確立には、offerとanswerがそれぞれ相手のpollを1回待つので、`POLL_INTERVAL_IN_MS`の2周期ぶん掛かる。

`SetTimeout`の時間源はビルドで変わる。

| ビルド | `SetTimeout`の実行 |
|-|-|
| shared memory(worker) | `App::take_commands`が`SetTimeout`をコマンド列から抜いて`Timers`に入れる。`arena::serve_event`が`memory.atomic.wait32`の待ち時間を最も近い期限に合わせ、期限が来たら`Event::Timeout`をworker内で処理する |
| それ以外(main thread) | init.jsが`setTimeout`を呼び、`Event.IDENTIFIER.TIMEOUT`を書く |

main threadのタイマーは、タブが非表示の間ブラウザに間引かれる。workerのタイマーと`Atomics.wait`は間引かれない(下の表)。サーバーはsignalを`SERVER_MEET_LIFETIME_SECONDS`(既定60秒)で捨てるので、pollが1分間隔になるとofferを取りこぼす。

## js/meet.js

- `connection`ごとの操作(`open`、`set_remote_description`、`add_candidate`)はPromiseの鎖で直列に実行する。`AddCandidate`は、先に出された`SetRemoteDescription`が終わってから実行される。
- `open`は`RTCPeerConnection`を作る前に`GET /api/v1/meet/ice`を取得する。取得できないときは`iceServers`を空にして続ける。
- データチャネルは`createDataChannel("meet", { negotiated: true, id: 0 })`で両側が同じものを作る。`binaryType`は`arraybuffer`。文字列のメッセージを受けたら接続を閉じて`failed`を返す。
- `addIceCandidate`の失敗は記録するだけで、接続は続ける。それ以外の操作の失敗は接続を閉じて`failed`を返す。
- `open`、`closed`、`failed`を返したあとは、その`connection`のイベントを出さない。`closed`と`failed`では、返す前に`RTCPeerConnection.close()`を呼んで登録を消す。`Meet`が続けて出す`CloseConnection`は何もしない。
- `RTCPeerConnection.connectionState`の`disconnected`は通知しない。`failed`と、データチャネルの`close`だけを終了として扱う。

## ブラウザで確認した制約

Chromium 158(Linux)とFirefox 162(Linux)の組み合わせで確かめた値。Safariは確かめていない。

| 項目 | Chromium 158 | Firefox 162 |
|-|-|-|
| `sctp.maxMessageSize`(同種同士) | 262144 | 1073741823 |
| `sctp.maxMessageSize`(Chromium⇔Firefox) | 262144 | 262144 |
| 1回の`send`で届く最大(同種同士) | 262144。262145以上は`send`がTypeErrorで、チャネルは開いたまま | 1048576まで確認 |
| 送信待ちの上限 | `bufferedAmount`が16MiBに達すると`send`がOperationError | 128MiBを積んでも例外なし |
| `setRemoteDescription`前の`addIceCandidate` | InvalidStateError | InvalidStateError |
| have-remote-offer中の2本目のoffer | 受理(置き換え) | 受理(置き換え) |
| 確立済みの接続へ、相手の新しい`RTCPeerConnection`のoffer | `connecting`のまま繋がらない | 繋がる |
| 双方offer | 暗黙のrollbackで受理 | 暗黙のrollbackで受理 |
| 相手の`RTCPeerConnection.close()` | 数十msでデータチャネルの`close` | 同左 |

非表示タブで200ms間隔のタイマーが発火する間隔。

| 条件 | main threadの`setTimeout` | workerの`setTimeout` | workerの`Atomics.wait`の時間切れ |
|-|-|-|-|
| 表示中 | 200ms | 200ms | 200ms |
| 非表示0〜380秒(Firefox 162) | 1000ms | 200ms | 200ms |
| 非表示0〜300秒(Chromium 158) | 1000ms | 200ms | 200ms |
| 非表示300秒以降、`RTCPeerConnection`なし(Chromium 158) | 60000ms | 200ms | 200ms |
| 非表示300秒以降、接続済みの`RTCPeerConnection`あり(Chromium 158、420秒まで) | 1000ms | 200ms | 200ms |

## Test

| テスト | 範囲 |
|-|-|
| `meet::tests::devices_mesh_after_losses_reloads_and_glare` | 2〜4台の`Meet`、`server::meet::Board`、偽ホストを仮想時刻で動かす。300 seed。feature `server`が要る |
| `meet`のdocテスト | `decode_polled`と`Outgoing`の往復、`split`と`Assembly`の往復 |
| `host`のdocテスト | `Command` / `Event`の識別子、`ROLE` / `SDP_TYPE` / `CONNECTION_STATE`とinit.jsの一致 |
| `host::event_frame_tests` | `ConnectionEvent`4種のフレームの復号と、途中で切れたフレームの拒否 |
| `arena::ring_tests::timers_*`、`app::tests::held_timers_*` | `Timers`の保持と発火順 |

シミュレーションは、最初の120秒に次を乱数で起こし、その後240秒は何も起こさずに、全ての組が`Connected`で、偽ホスト上でも相互に開いており、`Meet`の持つ接続と偽ホストの接続が一致することを確かめる。続けて0、1、`DATA_SIZE_MAX - 1`、`DATA_SIZE_MAX`、`MESSAGE_SIZE_MAX`バイトのメッセージを全方向に送り、届いた内容と順序を照合する。

- 全端末が互いに`connect`する(双方offer)
- `fetch`がサーバーに届く前、または応答が戻る前に失われる(status 0)
- `fetch`、ホストのイベント、タイマーの遅延と、`fetch`同士の追い越し
- ページの読み込み直し(`Meet`と接続を捨てて作り直す。飛行中の`fetch`はサーバーに届く)
- 確立の失敗(`State::Failed`)と、開いている接続の切断

偽ホストは、上の「ブラウザで確認した制約」に反するコマンドを表明で落とす。

| 表明 | 対応する制約 |
|-|-|
| 同じ`connection`を2回開かない | 世代idの一意性 |
| 1本の接続に`SetRemoteDescription`は1回だけ | 確立済みの接続への再offer |
| OffererにはAnswer、AnswererにはOfferだけを渡す | - |
| answerは、その接続のofferに対して作られたものである | 世代idの照合 |
| `AddCandidate`は`SetRemoteDescription`のあとで、その接続の相手が出したcandidateである | `setRemoteDescription`前の`addIceCandidate`、世代idの照合 |
| `SendData`は`DATA_SIZE_MAX`以下 | - |

偽ホストは、両側が互いのdescriptionを持ち、互いのcandidateを1件以上受け取った時点で開く。

init.jsのフレーム符号化、js/meet.js、worker内のタイマー発火(`serve_event`)を通す自動テストは無い。

## 未達成

- handlerへの組み込み。`Meet`を呼ぶhandlerが無く、相手の`peer`を知る経路も無い
- `GET /v1/meet/ice`。serverは実装せず、前段に置く前提
- 送信側への背圧。`SendData`を出す側は、ホストの送信待ち行列の空きを知る手段を持たない
- リングが満杯のときのホスト側の再試行は`setTimeout(0)`で、非表示タブでは間引かれる
- Safariでの確認
- 長時間ポーリング、WebSocketへの差し替え([Server.md](./Server.md)のMeet節)
- `Phase` / `Role`をワイヤに出す必要が生じたときの`bit::field!`化

# Cargo features

WebRTC APIはホストが呼ぶので、app側の`web-sys`に`Rtc*`のfeatureは追加しない。

```toml
[features]
meet = []
```
