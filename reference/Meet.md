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
- `from_connection`は送信側の`connection`(下記)。`to_connection`は送信側が知っている相手の`connection`で、知らないときは0。
- `meet::Signal { peer, from_connection, to_connection, payload }`が、POSTの本体とpollの1件の両方を表す。`peer`はPOSTでは`target`、pollでは`from`の位置に入る。`kind`は`Payload::kind`が`payload`から決める。
- app側では、この順序と表現への整合を`Command::Fetch`の組み立て直前(`Output for Signal`)と`Event::Response`のデコード直後(`meet::decode`)でのみ取る。`Meet`の状態遷移は`Signal`だけを扱い、バイト列を見ない。
- `meet::decode`は`server::meet::encode`の対で、外側の枠が読める限り、中身が壊れたsignal(`kind`が0や未知、UTF-8でないSDP、余りのあるcandidate)を1件ずつ読み飛ばす。

# Client

`RTCPeerConnection`はWorkerからは生成できない。
`Fetch`と同じく、Wasmは`Command`を出し、ホストがWebRTC APIを実行し、結果を`Event`でwasmへ返す。

```
host.js (Window)
  ├── Command.execute             CONNECTION_*を復号してConnectionの同名のメソッドへ渡す
  ├── Host.queue                  イベントを順に、リングが空くのを待って書く
  └── Connection
        ├── create(connection, configuration)   new RTCPeerConnection(JSON.parse(configuration))
        ├── negotiate(connection)               setLocalDescription() → CONNECTION_DESCRIPTION
        ├── description(connection, sdp_type, sdp)                 setRemoteDescription
        ├── candidate(connection, media_line, media_id, candidate)  addIceCandidate
        ├── data(connection, data)              RTCDataChannel.send
        └── discard(connection)                 RTCPeerConnection.close

worker.js
  └─ Wasm meet.rs (core + alloc)  Meet
       ├── start / offer / discard / send / is_open
       ├── process_timeout(request, now)                期限切れの接続を捨て、iceとpollを出す
       ├── process_response(response, now)              iceの応答を設定へ、pollの応答をsignalへ
       └── process_connection(connection, event, now)   description / candidateをsignalへ、data / stateをNoticeへ
```

`Meet`は`event::Handler`の実装からこの3つの`process_*`を呼ばれる前提の部品で、calendarとcoc7thのhandlerにはまだ組み込まれていない。3つとも、自分の`request`や`connection`でないときは`None`を返す。

## host.rs

`Command::Connection { connection, command }`と`Event::Connection { connection, event }`が対になる。`Description`、`Candidate`、`Data`は両方にあり、中身の型も同じである。`Command`側は相手から届いたものをホストへ渡し、`Event`側は自分のホストが作ったものを受け取る。向きは`Command`か`Event`かで決まり、名前には入れない。

| `ConnectionCommand` | host.js | 中身 | ホストの操作 |
|-|-|-|-|
| `Create` | `CONNECTION_CREATE` | `configuration: String` | `RTCPeerConnection`とデータチャネルを作る |
| `Negotiate` | `CONNECTION_NEGOTIATE` | なし | `setLocalDescription()`を呼び、結果を`Description`で返す |
| `Description` | `CONNECTION_DESCRIPTION` | `Description` | `setRemoteDescription` |
| `Candidate` | `CONNECTION_CANDIDATE` | `Candidate` | `addIceCandidate` |
| `Data` | `CONNECTION_DATA` | `Vec<u8>` | `RTCDataChannel.send` |
| `Discard` | `CONNECTION_DISCARD` | なし | `RTCPeerConnection.close()`。以後その`connection`のイベントを出さない |

| `ConnectionEvent` | host.js | 中身 |
|-|-|-|
| `Description` | `CONNECTION_DESCRIPTION` | `Description` |
| `Candidate` | `CONNECTION_CANDIDATE` | `Candidate` |
| `Data` | `CONNECTION_DATA` | `Vec<u8>` |
| `State` | `CONNECTION_STATE` | `ConnectionState` |

フレームは`[識別子: u8][connection: u32][中身]`。識別子の値はhost.jsの`Command.IDENTIFIER` / `Event.IDENTIFIER`を参照する。

| 型 | レイアウト |
|-|-|
| `Description` | `[sdp_type: u8][sdp: str]` |
| `Candidate` | `[media_line: u16][media_id: str][candidate: str]` |
| `SdpType` | 1 Offer、2 Answer |
| `ConnectionState` | 1 Open、2 Closed、3 Failed |

`SdpType`と`ConnectionState`の0は`Other`で、host.jsの`SDP_TYPE` / `CONNECTION_STATE`とdocテストで突き合わせる。

- `configuration`は`RTCPeerConnection`の引数のJSONで、`GET /v1/meet/ice`の応答の本体をそのまま渡す。空文字列は引数なしと同じ。
- `Negotiate`は、相手のdescriptionを渡す前ならofferを、offerを渡した後ならanswerを作る。どちらになるかは`RTCPeerConnection`の状態で決まり、コマンドには書かない。
- `ConnectionState::Open`はデータチャネルが開いたこと、`Closed`は相手側から閉じられたこと、`Failed`はそれ以外の理由でホストが接続を捨てたことを表す。`Closed`と`Failed`のあと、ホストはその`connection`を持たない。

`connection`は`Meet`が`Create`のたびに振るidで、ホストは`peer`を知らない。`peer`から`connection`への対応は`Meet`だけが持つ。同じ相手と接続を作り直したあとに、捨てた側の`RTCPeerConnection`から遅れて届くイベントは、`connection`が一致しないので捨てられる。初期値は`Meet::new`に渡した時刻から作り、ページを読み込み直した前後で同じidが並ばないようにする。0は使わない。

### 名前の照合

host.jsの識別子は、Rustのvariantのパスから決まる。`host::js::address`が、パターンの`::`に続く名前をSCREAMING_SNAKEにして`_`で繋ぐ。

| Rust | host.js |
|-|-|
| `Command::SetText { .. }` | `Command.IDENTIFIER.SET_TEXT` |
| `Command::Connection { command: ConnectionCommand::Create { .. }, .. }` | `Command.IDENTIFIER.CONNECTION_CREATE` |
| `Event::Window(WindowEvent::Resize { .. })` | `Event.IDENTIFIER.WINDOW_RESIZE` |
| `Event::Connection { event: ConnectionEvent::State(_), .. }` | `Event.IDENTIFIER.CONNECTION_STATE` |

`host`のdocテストが次を検査する。

- `Command.IDENTIFIER` / `Event.IDENTIFIER`の並びが、Rustのパターンから作った名前の並びと一致する
- arena.js、host.jsのどこかで参照された`Command.IDENTIFIER.*` / `Event.IDENTIFIER.*`の集合が、定義の集合と一致する
- `CONNECTION_*`の小文字が、host.jsの`Connection.*`の参照の集合と一致し、`class Connection`の`static`メソッドに含まれる
- `Connection`が`CONNECTION_STATE`に続けて書く文字列の集合が、`CONNECTION_STATE`の表と一致する

## 状態

`Meet`は`peer`ごとに1本だけ接続を持つ。接続ごとに持つのは、自分の`connection`、相手の`connection`(`remote_connection`、相手のdescriptionを渡すまで0)、自分のdescriptionの`sdp_type`、`open`である。

| 入力 | 条件 | 動作 |
|-|-|-|
| `offer(peer)` | 設定(下記)がまだ無い | `peer`を覚え、設定が届いたときに実行する |
| `offer(peer)` | - | 既存の接続を捨て、`Create`と`Negotiate`を出す(`sdp_type`はOffer) |
| offer | 接続なし | `Create`、`Description`、`Negotiate`を出す(`sdp_type`はAnswer) |
| offer | 自分の`sdp_type`がOfferで`open`でなく、かつ自分の`peer`が相手より小さい | 無視する |
| offer | `from_connection`が`remote_connection`と一致 | 無視する |
| offer | 上記以外で接続あり | 捨てて、接続なしの場合と同じ。`open`だったなら`Notice::State(peer, Closed)`を出す |
| answer | 自分の`sdp_type`がOfferで`remote_connection`が0、かつ`to_connection`が自分の`connection` | `Description`を出す |
| answer | 上記以外 | 無視する |
| candidate | `from_connection`が`remote_connection`と一致 | `Candidate`を出す |
| candidate | 上記以外 | 保留する(全体で`CANDIDATE_MAX`件、古い順に捨てる) |
| `State(Open)` | - | `open`にして`Notice::State(peer, Open)`を出す |
| `State(Closed)` / `State(Failed)` | - | 接続を捨てて`Notice::State(peer, 同じ値)`を出す |
| `process_timeout` | `open`でないまま`OPEN_LIMIT_IN_MS`を経過 | 接続を捨てて`Notice::State(peer, Failed)`を出す |

保留したcandidateは、その相手のanswerまたはofferを処理した直後に、`from_connection`が一致するものだけを`Candidate`にする。同じ相手の残りは、その時点で捨てる。

これらの規則は、下の「ブラウザで確認した制約」に対応する。

- candidateの保留: `setRemoteDescription`の前の`addIceCandidate`は失敗する。`fetch`は並行に走るので、candidateのPOSTがofferやanswerのPOSTより先にサーバーへ届くことがある。
- 作り直し:確立済みの`RTCPeerConnection`に、相手が新しく作った`RTCPeerConnection`のofferを渡しても、Chromiumでは繋がらない。
- 双方offerの決着:両側が同時に`offer`すると、どちらも相手のofferを受け取る。`peer`の小さい側がOfferのまま続け、大きい側がAnswerに回る。
- `connection`の照合:接続を作り直すと、前の`connection`に宛てたanswerやcandidateが遅れて届く。照合せずに渡すと、新しい接続に別の接続のanswerが入り、繋がらないまま期限切れを待つことになる。

## 失敗の扱い

| 事象 | 動作 |
|-|-|
| iceの応答が200以外(0を含む)、またはUTF-8でない | 設定が無ければ空文字列を設定にする。あれば前の設定を使い続ける |
| pollの応答が200以外(0を含む) | signalを処理しない。次の`process_timeout`で出し直す |
| iceやpollの応答が`RESPONSE_LIMIT_IN_MS`経っても来ない | 次の`process_timeout`で出し直す |
| offer / answerのPOSTが204以外(0、409を含む) | その接続が`open`でなければ捨てて`Notice::State(peer, Failed)`を出す |
| candidateのPOSTが204以外 | 何もしない |
| `Data`が不正(空、`last`が0と1以外、`MESSAGE_SIZE_MAX`超過) | 接続を捨てて`Notice::State(peer, Failed)`を出す |

- 401は`Meet`では扱わない。`process_response`が`Some`を返した`Response`の`status`を、呼び出し側が見る。
- `Meet`は自分から接続し直さない。`Notice::State`の`Closed`か`Failed`を受けた側が、間を置いて`is_open(peer)`が`None`であることを確かめてから`offer(peer)`を呼ぶ。相手のofferに応じている最中に`offer`すると、その接続を自分で捨てることになる。

## データ

`send(peer, message)`は`message`を`[last: u8][chunk]`に分け、1つずつ`Data`を出す。`last`は最後が1、それ以外が0で、`RESPONSE_CHUNK`の`last`と同じ意味である。1つの`Data`は`DATA_SIZE_MAX`(16KiB)以下。受信側は`Assembly`で連結し、`last`が1のときに`Notice::Message(peer, message)`を出す。データチャネルは`ordered`かつ再送ありなので、順序と欠落は扱わない。

| 定数 | 値 | 意味 |
|-|-|-|
| `DATA_SIZE_MAX` | 16384 | 1つの`Data`の最大バイト数(`last`を含む) |
| `MESSAGE_SIZE_MAX` | 262144 | 1メッセージの最大バイト数。超えると`SendError::Oversized` |

- `DATA_SIZE_MAX`はブラウザの上限ではなくリングの都合で決めている。`Data`は1つずつリングのフレームになり、フレームは`frame_max`(64KiB)以下、bytesの長さはu16である。`Ring::EVENT`(256KiB)に十数個が入る。
- `open`でない相手への`send`は`SendError::NotOpen`。
- ホストは`connection`ごとに、`Command`の`Data`の待ち行列を持つ。`RTCDataChannel.bufferedAmount`が`Connection.BUFFERED_AMOUNT.HIGH`(1MiB)を超えている間は`send`を呼ばず、`bufferedamountlow`(閾値`Connection.BUFFERED_AMOUNT.LOW`、256KiB)で再開する。待ち行列が`Connection.BACKLOG_COMMAND_SIZE_MAX`(4MiB)を超えると、その接続を捨てて`Failed`を返す。
- ホストは`connection`ごとに、リングへ書けていない`Event`の`Data`の量を数える。`Connection.BACKLOG_EVENT_SIZE_MAX`(16MiB)を超えると、その接続を捨てて`Failed`を返す。

## 設定とポーリング

`start`は`GET /api/v1/meet/ice`と`SetTimeout { request: TIMEOUT_REQUEST, delay_in_ms: POLL_INTERVAL_IN_MS }`を出す。iceの応答が届くと、その本体を`Create`の`configuration`に使う設定として持ち、最初のpollを出す。設定が無い間はpollを出さないので、signalは届かない。

`process_timeout`は、応答待ちのpollが無ければ次のpollを出し、設定が`ICE_INTERVAL_IN_MS`より古ければiceを出し直し、`SetTimeout`を掛け直す。

| 定数 | 値 |
|-|-|
| `POLL_INTERVAL_IN_MS` | 2000 |
| `ICE_INTERVAL_IN_MS` | 600000 |
| `RESPONSE_LIMIT_IN_MS` | 30000 |
| `OPEN_LIMIT_IN_MS` | 30000 |
| `FETCH_REQUESTS` | `1 << 30`から`(1 << 30) + (1 << 16)`の手前まで。`Meet`が出す`Fetch`の`request` |
| `TIMEOUT_REQUEST` | `1 << 30`。`SetTimeout`の`request` |

接続の確立には、offerとanswerがそれぞれ相手のpollを1回待つので、`POLL_INTERVAL_IN_MS`の2周期ぶん掛かる。

`SetTimeout`の時間源はビルドで変わる。

| ビルド | `SetTimeout`の実行 |
|-|-|
| shared memory(dedicated worker agent) | `Queue::take_commands`が`SetTimeout`をコマンド列から抜いて`Timeouts`に入れる。`queue::serve_event`が`memory.atomic.wait32`の待ち時間を最も近い期限に合わせ、期限が来たら`Event::Timeout`をdedicated worker agent内で処理する |
| それ以外(window agent) | host.jsが`setTimeout`を呼び、`Event.IDENTIFIER.TIMEOUT`を書く |

window agentの`setTimeout`は、タブが非表示の間ブラウザに間引かれる。dedicated worker agentの`setTimeout`と`Atomics.wait`は間引かれない(下の表)。サーバーはsignalを`SERVER_MEET_LIFETIME_SECONDS`(既定60秒)で捨てるので、pollが1分間隔になるとofferを取りこぼす。

## Connection

- host.jsの`class Connection`である。`Command.execute`が呼ぶ`static`メソッドは、`ConnectionCommand`のvariantと同名の6つである。
- `connection`ごとの操作(`create`、`negotiate`、`description`、`candidate`)はPromiseの鎖で直列に実行する。`candidate`は、先に出された`description`が終わってから実行される。
- データチャネルは`createDataChannel("", { negotiated: true, id: 0 })`で両側が同じものを作る。`binaryType`は`arraybuffer`。文字列のメッセージを受けたら接続を捨てて`failed`を返す。
- `addIceCandidate`の失敗は記録するだけで、接続は続ける。それ以外の操作の失敗は接続を捨てて`failed`を返す。`description`に`RTCPeerConnection`の状態と合わない`sdp_type`を渡した場合もこれに当たる。
- `closed`と`failed`では、返す前に`RTCPeerConnection.close()`を呼んで登録を消す。`Meet`が続けて出す`Discard`は何もしない。
- `RTCPeerConnection.connectionState`の`disconnected`は通知しない。`failed`と、データチャネルの`close`だけを終了として扱う。

`Host.queue(identifier, ...fields)`は、イベントを1本の待ち行列に積み、先頭から`Host.emit`で書く。リングが満杯なら`setTimeout(0)`のあとに同じイベントを書き直す。書けたときに解決し、符号化に失敗したときに拒否するPromiseを返す。`RESPONSE_CHUNK`、`PERSISTENT`、`BEST_EFFORT`、`CONNECTION_*`がこれを通る。

## ブラウザで確認した制約

Chromium 158(Linux)とFirefox 162(Linux)の組み合わせで確かめた値。Safariは確かめていない。

| 項目 | Chromium 158 | Firefox 162 |
|-|-|-|
| `sctp.maxMessageSize`(同種同士) | 262144 | 1073741823 |
| `sctp.maxMessageSize`(Chromium⇔Firefox) | 262144 | 262144 |
| 1回の`send`で届く最大(同種同士) | 262144。262145以上は`send`がTypeErrorで、チャネルは開いたまま | 1048576まで確認 |
| 送信待ちの上限 | `bufferedAmount`が16MiBに達すると`send`がOperationError | 128MiBを積んでも例外なし |
| 引数なしの`setLocalDescription()` | offerもanswerも作る | 同左 |
| `setRemoteDescription`前の`addIceCandidate` | InvalidStateError | InvalidStateError |
| have-remote-offer中の2本目のoffer | 受理(置き換え) | 受理(置き換え) |
| 確立済みの接続へ、相手の新しい`RTCPeerConnection`のoffer | `connecting`のまま繋がらない | 繋がる |
| 双方offer | 暗黙のrollbackで受理 | 暗黙のrollbackで受理 |
| 相手の`RTCPeerConnection.close()` | 数十msでデータチャネルの`close` | 同左 |

非表示タブで200ms間隔の`setTimeout`が発火する間隔。

| 条件 | window agentの`setTimeout` | dedicated worker agentの`setTimeout` | dedicated worker agentの`Atomics.wait`の時間切れ |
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
| `meet::tests`のほかのテスト | 設定が届くまでの`offer`の保留、設定の取得失敗と更新、重複したoffer、`open`でない相手への`send`、期限切れ |
| `meet`のdocテスト | `Signal`と`decode`の往復、`split`と`Assembly`の往復 |
| `host`のdocテスト | 上の「名前の照合」と、`SDP_TYPE` / `CONNECTION_STATE`とhost.jsの一致 |
| `host::event_frame_tests` | `ConnectionEvent`4種のフレームの復号と、途中で切れたフレームの拒否 |
| `host::wire_tests::commands_encode_to_their_documented_layouts` | `ConnectionCommand`6種のフレームのバイト列 |
| `app::tests::timeouts_*`、`app::tests::held_timeouts_*` | `Timeouts`の保持と発火順 |

シミュレーションは、最初の120秒に次を乱数で起こし、その後240秒は何も起こさずに、全ての組が`open`で、偽ホスト上でも相互に開いており、`Meet`の持つ接続と偽ホストの接続が一致することを確かめる。続けて0、1、`DATA_SIZE_MAX - 1`、`DATA_SIZE_MAX`、`MESSAGE_SIZE_MAX`バイトのメッセージを全方向に送り、届いた内容と順序を照合する。

- 全端末が互いに`offer`する(双方offer)
- `fetch`がサーバーに届く前、または応答が戻る前に失われる(status 0)。iceの取得も含む
- `fetch`、ホストのイベント、`SetTimeout`の遅延と、`fetch`同士の追い越し
- ページの読み込み直し(`Meet`と接続を捨てて作り直す。飛行中の`fetch`はサーバーに届く)
- 確立の失敗(`State(Failed)`)と、開いている接続の切断
- seedの4件に1件は、iceが404を返す

偽ホストは、上の「ブラウザで確認した制約」に反するコマンドを表明で落とす。

| 表明 | 対応する制約 |
|-|-|
| 同じ`connection`を2回`Create`しない | `connection`の一意性 |
| `configuration`は空か、iceの応答と同じ | - |
| 1本の接続に`Negotiate`は1回だけで、相手のanswerを渡した後には出さない | - |
| 1本の接続に`Description`は1回だけ | 確立済みの接続への再offer |
| offerは`Negotiate`の前の接続にだけ、answerはofferを作った接続にだけ渡す | 双方offer |
| answerは、その接続のofferに対して作られたものである | `connection`の照合 |
| `Candidate`は`Description`のあとで、その接続の相手が出したcandidateである | `setRemoteDescription`前の`addIceCandidate`、`connection`の照合 |
| `Data`は`DATA_SIZE_MAX`以下 | - |

偽ホストは、両側が自分のdescriptionを作り、互いのdescriptionを持ち、互いのcandidateを1件以上受け取った時点で開く。

リング、dedicated worker agent内の`Timeouts`の発火(`serve_event`)、`Connection`を通す自動テストは無い。

## 未達成

- handlerへの組み込み。`Meet`を呼ぶhandlerが無く、相手の`peer`を知る経路も無い
- `GET /v1/meet/ice`。serverは実装せず、前段に置く前提
- `Data`を出す側への背圧。`send`を呼ぶ側は、ホストの待ち行列の空きを知る手段を持たない
- `Host.queue`の再試行は`setTimeout(0)`で、非表示タブでは間引かれる
- host.jsの`find_name` / `find_number`が、フィールドの型に対応する表を引いていることの照合
- Safariでの確認
- 長時間ポーリング、WebSocketへの差し替え([Server.md](./Server.md)のMeet節)

# Cargo features

WebRTC APIはホストが呼ぶので、app側の`web-sys`に`Rtc*`のfeatureは追加しない。

```toml
[features]
meet = []
```
