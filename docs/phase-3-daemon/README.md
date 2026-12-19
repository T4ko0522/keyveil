# Phase 3　常駐処理とタッチ通知

Unix ソケット、表示権管理、クライアント、systemd user service と Home Manager モジュールを実装。限定テスト 10 件が成功。試験ファイルと模擬 loginctl でタッチ待機とロックを検証した。実機のタッチ検出と logind のイベント順序は未検証。

- [実装と制約](daemon.md)

実機の logind と待機ファイルの接続条件を調査し、隔離したソケットで通知の表示と終了を確認する。
