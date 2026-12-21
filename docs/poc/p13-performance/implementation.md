# P13　起動速度と常駐負荷の検証

2026-12-19、Nix 開発環境、Rune 指定 revision、debug preview の CPU ヘッドレス描画を計測。

| 条件 | 初回フレーム ms |
| --- | --- |
| 日本語欠字あり | 37.511、40.305 |
| Noto Sans CJK JP を直接供給 | 172.989 |

Rune のフレーム診断値であり、プロセス起動から表示までの時間ではない。各プロセスは描画後に終了した。この実行では GPU を利用できなかった。

[P09](../p09-animation/implementation.md) の check を CPU で 61 フレーム描画した。Rune のフレーム CPU 時間は中央値 0.038 ms、95 パーセンタイル 6.779 ms。強制描画の静止フレームを含み、実機の表示遅延とは異なる。

## 隔離プロセス

`nix develop -c cargo run --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin measure -- /絶対パス/keyveild /絶対パス/keyveil-preview` で debug 版を各 3 回測定。環境を空にして一時 HOME と XDG を使い、実 logind と追加フォントは使わない。

- daemon のソケット準備は 2.432、1.295、1.372 ms。各 2 秒間の待機で CPU 使用量は 0 tick、RSS は 3332 KiB。
- agent の CPU 画像出力までのプロセス時間は 84.880、100.227、100.547 ms。1 ms 間隔で観測した最大 RSS は 80344、80412、80332 KiB。
- daemon は試験用の子を停止・回収し、preview は正常終了後に回収した。全回で /proc からの消滅を確認した。

## Nix パッケージ

CJK フォントを含む preview の agent scene を開発シェル外でヘッドレス描画した。別プロセス 3 回の Rune 報告値は GPU 初期化が 3641.3、135.2、97.7 ms、初回フレームが 34.24、17.03、13.05 ms。デバイス種別と初回差の原因は未特定。

## 常駐監視

2026-12-20、debug 版で `nix develop -c cargo run --offline --manifest-path poc/Cargo.toml -p keyveil-daemon-poc --bin session -- target/debug/keyveild target/debug/keyveil --measure` を実行。隔離した D-Bus で[失効までの時間](../p12-session-lock/implementation.md)を確認した後、実 logind につないだ別の daemon が Idle になってから 5 秒ずつ 3 回測定した。

実 logind の監視中は各回 RSS 8904 KiB。CPU 時間は daemon が 0、0、0 tick、回収した子プロセスが 0、1、1 tick。100 tick/秒換算で合計 20 ms、15 秒間の 1 コアの約 0.13% に相当する。logind 自体の負荷は含まない。

直接照会へ変更後、同じ条件で再計測。実 logind 監視中の RSS は 9324〜9336 KiB、daemon の CPU 時間は 2、2、1 tick、回収した子プロセスは 3 回とも 0 tick。別のビルドと同時に測定しており、変更による負荷の増減は判断できない。

## ネイティブ表示

Niri 上で `nix develop -c cargo run --offline -p keyveil-overlay --features rune-ui --example presentation` を実行。親が子を起動する直前から、子で模擬 Agent 画面の時刻付き提示通知を受け取り、親に伝わるまでを測った。実行許可の待ち時間や daemon との通信は含まない。

debug 版でビルドと重なった 3 回は 2063.876、383.371、204.925 ms。リンク処理後の再測定では 223.923、231.692、220.319 ms。初回差の原因は切り分けていない。

## フレーム処理時間

[P09 の連続測定](../p09-animation/implementation.md#入力領域の連続測定)で debug 版の Rune `Runtime::frame` 呼び出しを計測した。表は 3 回の測定結果の範囲で、単位は µs。

| 時間刻み | 中央値 | 95 パーセンタイル | 最大値 |
| --- | --- | --- | --- |
| 1/60 秒 | 428〜441 | 649〜689 | 1882〜2162 |
| 1/120 秒 | 423〜428 | 632〜649 | 1844〜2259 |

全 2160 回で処理時間は設定した時間刻みを下回った。静止後の呼び出しも含む。イベント投入、GPU 描画、実画面への提示は含まず、実機のフレーム落ちを判定する値ではない。
