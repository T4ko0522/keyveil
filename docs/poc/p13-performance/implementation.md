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
